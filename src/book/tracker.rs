use super::core::{Side, TokenBook};
use crate::error::{PolyError, Result};
use crate::ws::messages::{PolyMarketEvent, PriceChange};
use std::collections::HashMap;

/// Owns the live orderbook state for every token_id currently being
/// watched. This is the only layer that mutates book state; everything
/// downstream (MarketStateEstimator, SignalEngine) only ever reads through
/// `get()`.
///
/// Deliberately knows nothing about websockets or signals — it just applies
/// already-parsed events to books. That keeps it trivially testable without
/// a network connection, and reusable if you ever replay from a recorded
/// log file instead of a live socket.
#[derive(Debug, Default)]
pub struct OrderBookTracker {
    books: HashMap<String, TokenBook>,
}

impl OrderBookTracker {
    pub fn new() -> Self {
        OrderBookTracker {
            books: HashMap::new(),
        }
    }

    /// Starts tracking a token. Safe to call multiple times; idempotent.
    pub fn watch(&mut self, token_id: impl Into<String>) {
        let token_id = token_id.into();
        self.books
            .entry(token_id.clone())
            .or_insert_with(|| TokenBook::new(token_id));
    }

    pub fn stop_watching(&mut self, token_id: &str) {
        self.books.remove(token_id);
    }

    pub fn get(&self, token_id: &str) -> Option<&TokenBook> {
        self.books.get(token_id)
    }

    pub fn is_initialized(&self, token_id: &str) -> bool {
        self.books
            .get(token_id)
            .map(|b| b.is_initialized())
            .unwrap_or(false)
    }

    pub fn tokens(&self) -> impl Iterator<Item = &str> {
        self.books.keys().map(|s| s.as_str())
    }

    /// Applies a single parsed feed event. This is the main entry point
    /// called by the WS layer's read loop.
    ///
    /// Returns the token_id that was affected so callers can immediately
    /// re-derive a MarketSnapshot for just that token rather than rescanning
    /// everything on every message.
    pub fn apply_event(&mut self, event: PolyMarketEvent) -> Result<String> {
        match event {
            PolyMarketEvent::Book {
                asset_id,
                bids,
                asks,
                timestamp_ms,
            } => {
                self.watch(asset_id.clone());
                let book = self
                    .books
                    .get_mut(&asset_id)
                    .expect("just inserted via watch()");
                book.apply_snapshot(
                    bids.into_iter().map(|l| (l.price, l.size)),
                    asks.into_iter().map(|l| (l.price, l.size)),
                    timestamp_ms,
                );
                Ok(asset_id)
            }
            PolyMarketEvent::PriceChange {
                asset_id,
                changes,
                timestamp_ms,
            } => {
                let book = self
                    .books
                    .get_mut(&asset_id)
                    .ok_or_else(|| PolyError::UnknownToken(asset_id.clone()))?;
                for PriceChange { side, price, size } in changes {
                    let side = match side {
                        crate::ws::messages::BookSideTag::Bid => Side::Bid,
                        crate::ws::messages::BookSideTag::Ask => Side::Ask,
                    };
                    book.apply_change(side, price, size, timestamp_ms);
                }
                Ok(asset_id)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::book::types::{Price, Size};
    use crate::ws::messages::{BookLevel, BookSideTag};

    #[test]
    fn unknown_token_price_change_errors_instead_of_panicking() {
        let mut tracker = OrderBookTracker::new();
        let event = PolyMarketEvent::PriceChange {
            asset_id: "ghost-token".into(),
            changes: vec![PriceChange {
                side: BookSideTag::Bid,
                price: Price::new(50).unwrap(),
                size: Size::new(1.0).unwrap(),
            }],
            timestamp_ms: 1,
        };
        let result = tracker.apply_event(event);
        assert!(matches!(result, Err(PolyError::UnknownToken(_))));
    }

    #[test]
    fn snapshot_then_delta_updates_correctly() {
        let mut tracker = OrderBookTracker::new();
        tracker
            .apply_event(PolyMarketEvent::Book {
                asset_id: "tok-1".into(),
                bids: vec![BookLevel {
                    price: Price::new(40).unwrap(),
                    size: Size::new(10.0).unwrap(),
                }],
                asks: vec![BookLevel {
                    price: Price::new(60).unwrap(),
                    size: Size::new(10.0).unwrap(),
                }],
                timestamp_ms: 1_000,
            })
            .unwrap();

        tracker
            .apply_event(PolyMarketEvent::PriceChange {
                asset_id: "tok-1".into(),
                changes: vec![PriceChange {
                    side: BookSideTag::Ask,
                    price: Price::new(60).unwrap(),
                    size: Size::new(0.0).unwrap(), // removes the level
                }],
                timestamp_ms: 2_000,
            })
            .unwrap();

        let book = tracker.get("tok-1").unwrap();
        assert_eq!(book.best_ask(), None);
        assert_eq!(book.best_bid(), Some(Price::new(40).unwrap()));
    }
}
