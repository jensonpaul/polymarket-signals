use std::collections::HashMap;

use crate::book::OrderBookTracker;
use crate::error::Result;
use crate::signals::{BtcState, ExhaustionReport, SignalEngine, SnapshotAdapter, TokenSide};
use crate::ws::PolyMarketEvent;

/// Top-level orchestrator wiring `OrderBookTracker` -> `SnapshotAdapter` ->
/// `SignalEngine` for an arbitrary number of tokens.
///
/// This is the type most applications should hold onto: feed it parsed
/// websocket events (or replayed log events — it doesn't care about the
/// source), give it the latest BTC state when you have it, and pull a
/// full `ExhaustionReport` per token whenever you want one.
///
/// Each token gets its own `SignalEngine` instance rather than sharing
/// one, because several layers (`ReplenishmentLayer`, `MidVelocityLayer`,
/// `MomentumPlugin`, `VolatilityRegimePlugin`) carry per-market mutable
/// history — replenishment clocks, velocity windows, EMA state — that
/// must not leak between tokens. `watch` is also where `TokenSide` is
/// fixed for a token: it is never inferred later from price or imbalance.
pub struct Pipeline {
    tracker: OrderBookTracker,
    engines: HashMap<String, SignalEngine>,
    sides: HashMap<String, TokenSide>,
    adapter: SnapshotAdapter,
}

impl Pipeline {
    pub fn new() -> Self {
        Pipeline {
            tracker: OrderBookTracker::new(),
            engines: HashMap::new(),
            sides: HashMap::new(),
            adapter: SnapshotAdapter::default(),
        }
    }

    pub fn with_adapter(adapter: SnapshotAdapter) -> Self {
        Pipeline {
            tracker: OrderBookTracker::new(),
            engines: HashMap::new(),
            sides: HashMap::new(),
            adapter,
        }
    }

    /// Starts tracking a token. `token_side` must be supplied by the
    /// caller (from however the market was set up) and is stored as-is —
    /// see `signals::TokenSide` for why this must never be inferred.
    ///
    /// Safe to call again for a token already being watched; this resets
    /// that token's `SignalEngine` history rather than creating a second
    /// engine, so re-watching with a corrected `token_side` is supported.
    pub fn watch(&mut self, token_id: impl Into<String>, token_side: TokenSide) {
        let token_id = token_id.into();
        self.tracker.watch(token_id.clone());
        self.sides.insert(token_id.clone(), token_side);
        self.engines
            .entry(token_id)
            .or_insert_with(SignalEngine::standard)
            .reset();
    }

    pub fn stop_watching(&mut self, token_id: &str) {
        self.tracker.stop_watching(token_id);
        self.engines.remove(token_id);
        self.sides.remove(token_id);
    }

    /// Applies one parsed feed event to the underlying tracker. Returns
    /// the affected token_id so the caller can immediately call
    /// `analyze` if they want a fresh read after every message rather
    /// than polling on a timer.
    pub fn on_event(&mut self, event: PolyMarketEvent) -> Result<String> {
        self.tracker.apply_event(event)
    }

    /// Runs the full `SignalEngine` for `token_id` against its current
    /// book state and the given BTC state, producing an `ExhaustionReport`.
    ///
    /// Returns `None` if the token isn't being watched, hasn't received a
    /// book snapshot yet, or wasn't given a `TokenSide` via `watch` (the
    /// last case should be unreachable in practice since `watch` always
    /// sets one, but is checked explicitly rather than defaulted).
    pub fn analyze(&mut self, token_id: &str, btc: &BtcState) -> Option<ExhaustionReport> {
        let book = self.tracker.get(token_id)?;
        if !book.is_initialized() {
            return None;
        }
        let token_side = *self.sides.get(token_id)?;
        let snapshot = self.adapter.build(book, token_side);
        let engine = self.engines.get_mut(token_id)?;
        Some(engine.analyze(&snapshot, btc))
    }

    pub fn tokens(&self) -> impl Iterator<Item = &str> {
        self.tracker.tokens()
    }

    pub fn token_side(&self, token_id: &str) -> Option<TokenSide> {
        self.sides.get(token_id).copied()
    }
}

impl Default for Pipeline {
    fn default() -> Self {
        Pipeline::new()
    }
}

/// Connects to the live orderbook stream for the given asset ids and
/// drives a `Pipeline` from it.
///
/// Per the requirement that a missing or failed orderbook stream degrade
/// gracefully rather than abort the process: if the websocket connection
/// cannot be established, this logs a warning via `tracing::warn!` and
/// returns immediately rather than propagating the connection error — the
/// rest of the application (UI, other markets, BTC feed) can keep running
/// with this pipeline simply reporting no signals for the affected tokens
/// until reconnection is attempted by the caller.
///
/// This is deliberately a free function rather than a `Pipeline` method:
/// `Pipeline` itself has no idea what a websocket is (see the crate's
/// layering philosophy), this is just a convenience driver for the common
/// "run it against the live feed" case, analogous to `examples/live_feed.rs`.
pub async fn run_with_orderbook_stream(
    pipeline: &mut Pipeline,
    asset_ids: &[String],
    mut on_report: impl FnMut(&str, ExhaustionReport),
    fetch_btc_state: impl Fn() -> BtcState,
) {
    use crate::ws::PolymarketFeed;

    let mut feed = match PolymarketFeed::connect(asset_ids).await {
        Ok(feed) => feed,
        Err(e) => {
            tracing::warn!(
                error = %e,
                "orderbook stream unavailable; continuing without live book updates"
            );
            return;
        }
    };

    loop {
        match feed.next_event().await {
            Ok(Some(event)) => {
                let token_id = match pipeline.on_event(event) {
                    Ok(id) => id,
                    Err(e) => {
                        tracing::warn!(error = %e, "failed to apply orderbook event");
                        continue;
                    }
                };
                let btc = fetch_btc_state();
                if let Some(report) = pipeline.analyze(&token_id, &btc) {
                    on_report(&token_id, report);
                }
            }
            Ok(None) => continue,
            Err(e) => {
                tracing::warn!(error = %e, "orderbook stream error; stopping stream loop");
                return;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::book::{Price, Size};
    use crate::ws::messages::{BookLevel, BookSideTag, PriceChange};

    fn btc_at_strike() -> BtcState {
        BtcState {
            strike_price: 100_000.0,
            current_price: 100_000.0,
            vol_15s: 30.0,
            vol_30s: 30.0,
            seconds_remaining: 60.0,
        }
    }

    #[test]
    fn analyze_unknown_token_returns_none() {
        let mut pipeline = Pipeline::new();
        assert!(pipeline.analyze("nonexistent", &btc_at_strike()).is_none());
    }

    #[test]
    fn analyze_uninitialized_watched_token_returns_none() {
        let mut pipeline = Pipeline::new();
        pipeline.watch("tok-1", TokenSide::Yes);
        assert!(pipeline.analyze("tok-1", &btc_at_strike()).is_none());
    }

    #[test]
    fn watch_stores_token_side_without_inference() {
        let mut pipeline = Pipeline::new();
        pipeline.watch("tok-1", TokenSide::No);
        assert_eq!(pipeline.token_side("tok-1"), Some(TokenSide::No));
    }

    #[test]
    fn full_pipeline_produces_report_after_book_event() {
        let mut pipeline = Pipeline::new();
        pipeline.watch("tok-1", TokenSide::Yes);

        pipeline
            .on_event(PolyMarketEvent::Book {
                asset_id: "tok-1".into(),
                bids: vec![BookLevel {
                    price: Price::new(48).unwrap(),
                    size: Size::new(5_000.0).unwrap(),
                }],
                asks: vec![BookLevel {
                    price: Price::new(52).unwrap(),
                    size: Size::new(500.0).unwrap(),
                }],
                timestamp_ms: 1_000,
            })
            .unwrap();

        let report = pipeline
            .analyze("tok-1", &btc_at_strike())
            .expect("should have a report after a book snapshot");

        assert_eq!(report.token, TokenSide::Yes);
        assert!(report.raw_signals.imbalance > 0.0);
        assert!(!report.raw_signals.recovery_probability.is_nan());
    }

    #[test]
    fn analyze_without_watch_returns_none_even_with_book_data() {
        let mut pipeline = Pipeline::new();
        pipeline
            .on_event(PolyMarketEvent::Book {
                asset_id: "tok-1".into(),
                bids: vec![BookLevel {
                    price: Price::new(48).unwrap(),
                    size: Size::new(10.0).unwrap(),
                }],
                asks: vec![BookLevel {
                    price: Price::new(52).unwrap(),
                    size: Size::new(10.0).unwrap(),
                }],
                timestamp_ms: 1_000,
            })
            .unwrap();

        assert!(pipeline.analyze("tok-1", &btc_at_strike()).is_none());
    }

    #[test]
    fn depletion_rate_appears_after_multiple_ticks() {
        let mut pipeline = Pipeline::new();
        pipeline.watch("tok-1", TokenSide::Yes);

        pipeline
            .on_event(PolyMarketEvent::Book {
                asset_id: "tok-1".into(),
                bids: vec![BookLevel {
                    price: Price::new(48).unwrap(),
                    size: Size::new(5_000.0).unwrap(),
                }],
                asks: vec![BookLevel {
                    price: Price::new(52).unwrap(),
                    size: Size::new(1_000.0).unwrap(),
                }],
                timestamp_ms: 0,
            })
            .unwrap();
        let _ = pipeline.analyze("tok-1", &btc_at_strike());

        std::thread::sleep(std::time::Duration::from_millis(60));

        pipeline
            .on_event(PolyMarketEvent::PriceChange {
                asset_id: "tok-1".into(),
                changes: vec![PriceChange {
                    side: BookSideTag::Ask,
                    price: Price::new(52).unwrap(),
                    size: Size::new(200.0).unwrap(),
                }],
                timestamp_ms: 1_000,
            })
            .unwrap();

        let report = pipeline.analyze("tok-1", &btc_at_strike()).unwrap();
        assert!(report.raw_signals.ask_depletion_rate.is_some());
        assert!(report.raw_signals.ask_depletion_rate.unwrap() < 0.0);
    }

    #[test]
    fn re_watching_resets_engine_history() {
        let mut pipeline = Pipeline::new();
        pipeline.watch("tok-1", TokenSide::Yes);

        pipeline
            .on_event(PolyMarketEvent::Book {
                asset_id: "tok-1".into(),
                bids: vec![BookLevel {
                    price: Price::new(48).unwrap(),
                    size: Size::new(100.0).unwrap(),
                }],
                asks: vec![BookLevel {
                    price: Price::new(52).unwrap(),
                    size: Size::new(100.0).unwrap(),
                }],
                timestamp_ms: 0,
            })
            .unwrap();
        let _ = pipeline.analyze("tok-1", &btc_at_strike());

        pipeline.watch("tok-1", TokenSide::Yes);
        let report = pipeline.analyze("tok-1", &btc_at_strike()).unwrap();
        assert!(report.raw_signals.ask_depletion_rate.is_none());
    }
}

impl Pipeline {
    /// Bridge method: accepts pre-computed orderbook scalars (already in
    /// float form) and runs the full `SignalEngine` without going through
    /// the raw WS event path or `TokenBook`.
    ///
    /// This is the integration seam for the terminal's `PolymarketFeed`,
    /// which maintains its own `OrderbookState` and never exposes raw WS
    /// frames.  The caller computes the gap ratio themselves (or passes 0.0
    /// when the ask ladder is not available in sorted form).
    ///
    /// Returns `None` when the token has not been registered via `watch`.
    pub fn analyze_from_direct_snapshot(
        &mut self,
        token_id:       &str,
        bid_depth:      f64,
        ask_depth:      f64,
        best_bid:       f64,
        best_ask:       f64,
        ask_levels:     &[(f64, f64)], // (price, size) sorted best→worst
        btc:            &BtcState,
    ) -> Option<ExhaustionReport> {
        use crate::signals::snapshot::SignalSnapshot;

        let token_side = *self.sides.get(token_id)?;
        let engine     = self.engines.get_mut(token_id)?;

        let total = bid_depth + ask_depth;
        let imbalance = if total > 0.0 {
            (bid_depth - ask_depth) / total
        } else {
            0.0
        };

        let spread = if best_bid > 0.0 && best_ask > 0.0 {
            (best_ask - best_bid).max(0.0)
        } else {
            0.0
        };

        let mid_prob = match (best_bid > 0.0, best_ask > 0.0) {
            (true, true)   => (best_bid + best_ask) / 2.0,
            (true, false)  => best_bid,
            (false, true)  => best_ask,
            (false, false) => 0.5,
        };

        // Top-5 ask depth.
        let top5_ask_depth: f64 = ask_levels.iter().take(5).map(|(_, s)| s).sum();

        // Gap ratio across adjacent ask price levels.
        let ask_gap_ratio = if ask_levels.len() < 2 {
            0.0
        } else {
            let gaps = ask_levels
                .windows(2)
                .filter(|w| {
                    // Prices are in [0, 1] probability units; 0.02 ≈ 2 cents.
                    (w[1].0 - w[0].0).abs() > 0.02
                })
                .count();
            gaps as f64 / (ask_levels.len() - 1) as f64
        };

        let snapshot = SignalSnapshot {
            bid_depth,
            ask_depth,
            best_bid,
            best_ask,
            spread,
            imbalance,
            ask_level_count: ask_levels.len(),
            ask_gap_ratio,
            token_side,
            mid_prob,
            top5_ask_depth,
            top5_bid_depth: 0.0, // bids not carried in sorted ask vec
        };

        Some(engine.analyze(&snapshot, btc))
    }
}
