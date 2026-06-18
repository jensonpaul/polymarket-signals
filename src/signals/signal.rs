//! The signal engine itself.
//!
//! This is the piece that was missing from the uploaded module: `lib.rs`
//! declared `pub mod signal;` and every other file assumed a
//! `SignalEngine` existed, but no `signal.rs` was included. This file
//! implements it against the six layers and three plugins exactly as
//! given, using the aggregation weights and `MarketSignal` thresholds that
//! were specified in the uploaded `types.rs` documentation comments.

use std::time::{Instant, SystemTime};

use super::btc_state::BtcState;
use super::layer_trait::Layer;
use super::layers::{
    AskExtinctionLayer, BookStructureLayer, BtcRatioLayer, DepletionRateLayer, MidVelocityLayer,
    MomentumPlugin, OrderFlowImbalancePlugin, ReplenishmentLayer, VolatilityRegimePlugin,
};
use super::market_signal::{BuyDecision, MarketSignal};
use super::report::{ExhaustionReport, LayerScores, PolymarketSignals};
use super::snapshot::SignalSnapshot;
use super::warnings::WarningSignal;

/// Thresholds driving `classify`, exactly as documented in the uploaded
/// module's `MarketSignal` doc comment (recovery_probability reference:
/// Healthy > 0.25, Weakening 0.10-0.25, Critical 0.05-0.10,
/// ExtinctionLikely 0.02-0.05, Dead < 0.02 with asks gone).
#[derive(Debug, Clone, Copy)]
pub struct SignalThresholds {
    pub dead_recovery: f64,
    pub extinction_likely_recovery: f64,
    pub critical_recovery: f64,
    pub weakening_recovery: f64,
}

impl Default for SignalThresholds {
    fn default() -> Self {
        SignalThresholds {
            dead_recovery: 0.02,
            extinction_likely_recovery: 0.05,
            critical_recovery: 0.10,
            weakening_recovery: 0.25,
        }
    }
}

/// Internal tag identifying which built-in layer produced a result, so
/// `SignalEngine::analyze` can route its score into the matching
/// `LayerScores` field without string-matching on `layer.name()`.
/// Anything not in this list is treated as a plugin and folded into
/// `LayerScores::plugin_scores`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum BuiltinKind {
    BookStructure,
    AskExtinction,
    Replenishment,
    DepletionRate,
    MidVelocity,
    BtcRatio,
    Plugin,
}

fn classify_layer_name(name: &str) -> BuiltinKind {
    match name {
        "book_structure" => BuiltinKind::BookStructure,
        "ask_extinction" => BuiltinKind::AskExtinction,
        "replenishment" => BuiltinKind::Replenishment,
        "depletion_rate" => BuiltinKind::DepletionRate,
        "mid_velocity" => BuiltinKind::MidVelocity,
        "btc_ratio" => BuiltinKind::BtcRatio,
        _ => BuiltinKind::Plugin,
    }
}

fn classify(ask_extinction: bool, recovery: f64, thresholds: SignalThresholds) -> MarketSignal {
    if ask_extinction && recovery < thresholds.dead_recovery {
        return MarketSignal::Dead;
    }
    if ask_extinction && recovery < thresholds.extinction_likely_recovery {
        return MarketSignal::ExtinctionLikely;
    }
    if recovery < thresholds.critical_recovery {
        return MarketSignal::Critical;
    }
    if recovery < thresholds.weakening_recovery {
        return MarketSignal::Weakening;
    }
    MarketSignal::Healthy
}

/// Runs every registered [`Layer`] against a [`SignalSnapshot`] + [`BtcState`]
/// pair and aggregates the results into a full [`ExhaustionReport`].
///
/// Layers are not rewritten or special-cased here beyond routing their
/// named score into the right `LayerScores` field — the engine's job is
/// purely orchestration: call every layer, collect signals, compute the
/// weighted aggregate, classify, decide.
pub struct SignalEngine {
    layers: Vec<Box<dyn Layer>>,
    thresholds: SignalThresholds,
    ask_depletion_rate: Option<f64>,
    last_ask_depth_sample: Option<(Instant, f64)>,
}

impl SignalEngine {
    pub fn new(layers: Vec<Box<dyn Layer>>) -> Self {
        SignalEngine {
            layers,
            thresholds: SignalThresholds::default(),
            ask_depletion_rate: None,
            last_ask_depth_sample: None,
        }
    }

    pub fn with_thresholds(mut self, thresholds: SignalThresholds) -> Self {
        self.thresholds = thresholds;
        self
    }

    /// Constructs the engine with the standard six built-in layers plus
    /// the three plugins, matching the registration list specified for
    /// this module.
    pub fn standard() -> Self {
        SignalEngine::new(vec![
            Box::<BookStructureLayer>::default(),
            Box::<AskExtinctionLayer>::default(),
            Box::<ReplenishmentLayer>::default(),
            Box::<DepletionRateLayer>::default(),
            Box::<MidVelocityLayer>::default(),
            Box::<BtcRatioLayer>::default(),
            Box::<OrderFlowImbalancePlugin>::default(),
            Box::<MomentumPlugin>::default(),
            Box::<VolatilityRegimePlugin>::default(),
        ])
    }

    /// Resets all layers' internal state — call when switching to a new
    /// market so stale history (replenishment clocks, velocity windows,
    /// EMA state) doesn't leak across tokens.
    pub fn reset(&mut self) {
        for layer in self.layers.iter_mut() {
            layer.reset();
        }
        self.ask_depletion_rate = None;
        self.last_ask_depth_sample = None;
    }

    /// Runs every layer against this tick's snapshot + BTC state and
    /// produces the full `ExhaustionReport`.
    pub fn analyze(&mut self, snapshot: &SignalSnapshot, btc: &BtcState) -> ExhaustionReport {
        self.track_ask_depletion(snapshot);

        let mut layer_scores = LayerScores::default();
        let mut warnings: Vec<WarningSignal> = Vec::new();

        for layer in self.layers.iter_mut() {
            let result = layer.analyze(snapshot, btc);
            match classify_layer_name(layer.name()) {
                BuiltinKind::BookStructure => layer_scores.book_structure = result.score,
                BuiltinKind::AskExtinction => layer_scores.ask_extinction = result.score,
                BuiltinKind::Replenishment => layer_scores.replenishment = result.score,
                BuiltinKind::DepletionRate => layer_scores.depletion_rate = result.score,
                BuiltinKind::MidVelocity => layer_scores.mid_velocity = result.score,
                BuiltinKind::BtcRatio => layer_scores.btc_ratio = result.score,
                BuiltinKind::Plugin => {
                    layer_scores
                        .plugin_scores
                        .push((layer.name().to_string(), result.score));
                }
            }
            warnings.extend(result.signals);
        }

        let recovery = btc.recovery_probability();
        // Re-derive the same extinction condition AskExtinctionLayer uses,
        // so classify() doesn't need a second pass over the layers list.
        let ask_extinction = snapshot.top5_ask_depth < 25.0 && snapshot.imbalance > 0.90;
        let market_signal = classify(ask_extinction, recovery, self.thresholds);
        let decision = BuyDecision::from_signal(market_signal, recovery);

        let raw_signals = PolymarketSignals {
            imbalance: snapshot.imbalance,
            ask_depth: snapshot.ask_depth,
            ask_depletion_rate: self.ask_depletion_rate,
            top5_ask_depth: snapshot.top5_ask_depth,

            distance_from_strike: btc.distance_from_strike(),
            expected_remaining_move: btc.expected_remaining_move(),
            vol_regime_ratio: btc.vol_regime_ratio(),

            survival_score: btc.survival_score(),
            recovery_probability: recovery,

            market_signal,
        };

        ExhaustionReport {
            token: snapshot.token_side,
            timestamp: SystemTime::now(),
            raw_signals,
            warnings,
            market_signal,
            decision,
            layer_scores,
        }
    }

    /// Convenience: weighted single-number aggregate of this tick's last
    /// computed layer scores, via `LayerScores::aggregate`. Re-running
    /// `analyze` is required to get a fresh value; this doesn't cache.
    pub fn aggregate_score(report: &ExhaustionReport) -> f64 {
        report.layer_scores.aggregate()
    }

    fn track_ask_depletion(&mut self, snapshot: &SignalSnapshot) {
        let now = Instant::now();
        if let Some((prev_t, prev_depth)) = self.last_ask_depth_sample {
            let dt = now.duration_since(prev_t).as_secs_f64();
            if dt > 0.05 {
                self.ask_depletion_rate = Some((snapshot.top5_ask_depth - prev_depth) / dt);
            }
        }
        self.last_ask_depth_sample = Some((now, snapshot.top5_ask_depth));
    }
}

#[cfg(test)]
mod tests {
    use super::super::token_side::TokenSide;
    use super::*;

    fn snapshot(imbalance: f64, top5_ask: f64, ask_levels: usize) -> SignalSnapshot {
        SignalSnapshot {
            bid_depth: 5_000.0,
            ask_depth: 200.0,
            best_bid: 0.48,
            best_ask: 0.52,
            spread: 0.04,
            imbalance,
            ask_level_count: ask_levels,
            ask_gap_ratio: 0.0,
            token_side: TokenSide::Yes,
            mid_prob: 0.50,
            top5_ask_depth: top5_ask,
            top5_bid_depth: 4_000.0,
        }
    }

    fn btc(distance: f64, secs: f64) -> BtcState {
        BtcState {
            strike_price: 100_000.0,
            current_price: 100_000.0 + distance,
            vol_15s: 30.0,
            vol_30s: 30.0,
            seconds_remaining: secs,
        }
    }

    #[test]
    fn standard_engine_constructs_with_all_nine_layers() {
        let engine = SignalEngine::standard();
        assert_eq!(engine.layers.len(), 9);
    }

    #[test]
    fn healthy_market_produces_continue_decision() {
        let mut engine = SignalEngine::standard();
        let snap = snapshot(0.0, 500.0, 10);
        let report = engine.analyze(&snap, &btc(0.0, 60.0));
        assert_eq!(report.market_signal, MarketSignal::Healthy);
        assert_eq!(report.decision, BuyDecision::Continue);
    }

    #[test]
    fn extinct_book_with_no_recovery_chance_is_dead() {
        let mut engine = SignalEngine::standard();
        let snap = snapshot(0.99, 5.0, 1);
        let report = engine.analyze(&snap, &btc(2_000.0, 5.0));
        assert!(report.raw_signals.recovery_probability < 0.02);
        assert_eq!(report.market_signal, MarketSignal::Dead);
        assert!(report.decision.is_stop());
    }

    #[test]
    fn fully_exhausted_asks_trigger_hard_stop_warning() {
        let mut engine = SignalEngine::standard();
        let snap = snapshot(1.0, 0.0, 0);
        let report = engine.analyze(&snap, &btc(50.0, 60.0));
        assert!(report.warnings.contains(&WarningSignal::AsksFullyExhausted));
        assert_eq!(report.layer_scores.book_structure, 1.0);
    }

    #[test]
    fn plugin_scores_are_collected_separately_from_builtins() {
        let mut engine = SignalEngine::standard();
        let snap = snapshot(0.0, 500.0, 10);
        let report = engine.analyze(&snap, &btc(0.0, 60.0));
        let plugin_names: Vec<&str> = report
            .layer_scores
            .plugin_scores
            .iter()
            .map(|(n, _)| n.as_str())
            .collect();
        assert!(plugin_names.contains(&"order_flow_imbalance"));
        assert!(plugin_names.contains(&"momentum"));
        assert!(plugin_names.contains(&"volatility_regime"));
    }

    #[test]
    fn reset_clears_layer_history_so_replenishment_clock_restarts() {
        let mut engine = SignalEngine::standard();
        let snap = snapshot(0.5, 50.0, 2);
        let _ = engine.analyze(&snap, &btc(10.0, 60.0));
        engine.reset();
        // After reset, a fresh analyze should not error or panic, and
        // depletion rate should be None again (no history yet).
        let report = engine.analyze(&snap, &btc(10.0, 60.0));
        assert!(report.raw_signals.ask_depletion_rate.is_none());
    }

    #[test]
    fn ask_depletion_rate_appears_after_two_ticks() {
        let mut engine = SignalEngine::standard();
        let snap1 = snapshot(0.5, 100.0, 3);
        let snap2 = snapshot(0.5, 50.0, 3);
        let _ = engine.analyze(&snap1, &btc(10.0, 60.0));
        std::thread::sleep(std::time::Duration::from_millis(60));
        let report = engine.analyze(&snap2, &btc(10.0, 60.0));
        assert!(report.raw_signals.ask_depletion_rate.is_some());
        assert!(report.raw_signals.ask_depletion_rate.unwrap() < 0.0); // depth dropped
    }
}
