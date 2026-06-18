use super::types::{Price, Size};
use std::collections::BTreeMap;

/// One side of a book (all bids, or all asks) for a single token.
///
/// `BTreeMap<Price, Size>` keeps levels sorted by price automatically, which
/// is what every consumer downstream needs (best price, top-N depth, full
/// depth) — we get that for free from the map's ordering rather than
/// re-sorting on every read.
#[derive(Debug, Clone, Default)]
pub struct BookSide {
    pub levels: BTreeMap<Price, Size>,
    side: Side,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Side {
    #[default]
    Bid,
    Ask,
}

impl BookSide {
    pub fn new(side: Side) -> Self {
        BookSide {
            levels: BTreeMap::new(),
            side,
        }
    }

    /// Polymarket's `book` (snapshot) and `price_change` (delta) messages
    /// both give an *absolute* size at a price level, not an incremental
    /// delta. A size of 0 means "remove this level". This single method
    /// is the only place that mutates levels, so it's the one place that
    /// needs to encode that rule.
    pub fn set_level(&mut self, price: Price, size: Size) {
        if size.is_zero() {
            self.levels.remove(&price);
        } else {
            self.levels.insert(price, size);
        }
    }

    pub fn clear(&mut self) {
        self.levels.clear();
    }

    pub fn total_qty(&self) -> f64 {
        self.levels.values().map(|s| s.value()).sum()
    }

    /// Sum of size across the best `ticks` price levels (not cents — price
    /// *levels*, since levels can be sparse).
    ///
    /// Bids are best-to-worst from the highest price down; asks are
    /// best-to-worst from the lowest price up. `iter_best_to_worst` below
    /// hides that direction so callers don't need to know which side they
    /// have.
    pub fn qty_within_ticks(&self, ticks: usize) -> f64 {
        self.iter_best_to_worst()
            .take(ticks)
            .map(|(_, s)| s.value())
            .sum()
    }

    pub fn best_price(&self) -> Option<Price> {
        match self.side {
            Side::Bid => self.levels.keys().next_back().copied(),
            Side::Ask => self.levels.keys().next().copied(),
        }
    }

    pub fn best_size(&self) -> Option<Size> {
        let p = self.best_price()?;
        self.levels.get(&p).copied()
    }

    pub fn depth_count(&self) -> usize {
        self.levels.len()
    }

    /// Iterates levels from best price to worst, regardless of side.
    pub fn iter_best_to_worst(&self) -> Box<dyn Iterator<Item = (&Price, &Size)> + '_> {
        match self.side {
            Side::Bid => Box::new(self.levels.iter().rev()),
            Side::Ask => Box::new(self.levels.iter()),
        }
    }
}

/// Full two-sided book for a single token (one outcome of one market).
#[derive(Debug, Clone)]
pub struct TokenBook {
    pub token_id: String,
    pub bids: BookSide,
    pub asks: BookSide,
    /// Sequence number / timestamp of the last applied message, for
    /// detecting gaps or out-of-order delivery upstream.
    pub last_update_ms: Option<i64>,
    initialized: bool,
}

impl TokenBook {
    pub fn new(token_id: impl Into<String>) -> Self {
        TokenBook {
            token_id: token_id.into(),
            bids: BookSide::new(Side::Bid),
            asks: BookSide::new(Side::Ask),
            last_update_ms: None,
            initialized: false,
        }
    }

    pub fn is_initialized(&self) -> bool {
        self.initialized
    }

    /// Replaces the entire book — used when handling a `book` snapshot
    /// message. Any prior state is discarded, which is correct: a snapshot
    /// is authoritative.
    pub fn apply_snapshot(
        &mut self,
        bids: impl IntoIterator<Item = (Price, Size)>,
        asks: impl IntoIterator<Item = (Price, Size)>,
        timestamp_ms: i64,
    ) {
        self.bids.clear();
        self.asks.clear();
        for (p, s) in bids {
            self.bids.set_level(p, s);
        }
        for (p, s) in asks {
            self.asks.set_level(p, s);
        }
        self.last_update_ms = Some(timestamp_ms);
        self.initialized = true;
    }

    /// Applies a single incremental level update from a `price_change`
    /// message.
    pub fn apply_change(&mut self, side: Side, price: Price, size: Size, timestamp_ms: i64) {
        match side {
            Side::Bid => self.bids.set_level(price, size),
            Side::Ask => self.asks.set_level(price, size),
        }
        self.last_update_ms = Some(timestamp_ms);
    }

    pub fn best_bid(&self) -> Option<Price> {
        self.bids.best_price()
    }

    pub fn best_ask(&self) -> Option<Price> {
        self.asks.best_price()
    }

    /// Mid price in cents-as-f64, if both sides are present.
    pub fn mid_price(&self) -> Option<f64> {
        match (self.best_bid(), self.best_ask()) {
            (Some(b), Some(a)) => Some((b.as_f64() + a.as_f64()) / 2.0),
            _ => None,
        }
    }

    /// Best bid minus best ask, in cents. Negative/zero implies a crossed
    /// or locked book, which can legitimately happen for a few ms during
    /// fast updates; downstream layers should not panic on it.
    pub fn spread_cents(&self) -> Option<i32> {
        match (self.best_ask(), self.best_bid()) {
            (Some(a), Some(b)) => Some(a.cents() as i32 - b.cents() as i32),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(cents: u8) -> Price {
        Price::new(cents).unwrap()
    }
    fn s(qty: f64) -> Size {
        Size::new(qty).unwrap()
    }

    #[test]
    fn bid_best_price_is_highest() {
        let mut side = BookSide::new(Side::Bid);
        side.set_level(p(40), s(10.0));
        side.set_level(p(55), s(5.0));
        side.set_level(p(50), s(20.0));
        assert_eq!(side.best_price(), Some(p(55)));
    }

    #[test]
    fn ask_best_price_is_lowest() {
        let mut side = BookSide::new(Side::Ask);
        side.set_level(p(60), s(10.0));
        side.set_level(p(58), s(5.0));
        side.set_level(p(65), s(20.0));
        assert_eq!(side.best_price(), Some(p(58)));
    }

    #[test]
    fn zero_size_removes_level() {
        let mut side = BookSide::new(Side::Ask);
        side.set_level(p(58), s(5.0));
        assert_eq!(side.depth_count(), 1);
        side.set_level(p(58), s(0.0));
        assert_eq!(side.depth_count(), 0);
        assert_eq!(side.best_price(), None);
    }

    #[test]
    fn qty_within_ticks_respects_best_to_worst_order() {
        let mut side = BookSide::new(Side::Ask);
        side.set_level(p(50), s(100.0)); // best
        side.set_level(p(51), s(50.0));
        side.set_level(p(52), s(25.0)); // should be excluded at ticks=2
        assert_eq!(side.qty_within_ticks(2), 150.0);
        assert_eq!(side.qty_within_ticks(3), 175.0);
    }

    #[test]
    fn snapshot_replaces_prior_state() {
        let mut book = TokenBook::new("tok-1");
        book.apply_snapshot(vec![(p(40), s(10.0))], vec![(p(60), s(10.0))], 1_000);
        assert_eq!(book.best_bid(), Some(p(40)));

        book.apply_snapshot(vec![(p(45), s(5.0))], vec![(p(55), s(5.0))], 2_000);
        assert_eq!(book.best_bid(), Some(p(45)));
        assert_eq!(book.bids.depth_count(), 1);
    }

    #[test]
    fn spread_handles_crossed_book_without_panicking() {
        let mut book = TokenBook::new("tok-1");
        book.apply_snapshot(vec![(p(60), s(1.0))], vec![(p(55), s(1.0))], 1_000);
        // bid 60 > ask 55: crossed, spread should be negative, not panic
        assert_eq!(book.spread_cents(), Some(-5));
    }
}
