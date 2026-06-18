use crate::book::TokenBook;

use super::snapshot::SignalSnapshot;
use super::token_side::TokenSide;

/// Bridges `book::TokenBook` (the integrated pipeline's own book state) to
/// `SignalSnapshot` (the pure contract the layer system expects).
///
/// This is the only place that shape mismatch is resolved. Per design: the
/// layers were not changed to consume `TokenBook` directly, and
/// `TokenBook`/`OrderBookTracker` were not changed to produce
/// `SignalSnapshot` directly — both sides keep their own natural shape,
/// and this adapter does the translation. If a layer ever needs a new
/// field, it gets added to `SignalSnapshot` and computed here, not bolted
/// onto `TokenBook`.
#[derive(Debug, Clone, Copy)]
pub struct SnapshotAdapter {
    /// Number of ask price levels considered "top of book" for
    /// `top5_ask_depth` / `top5_bid_depth`. Named for the common case (5)
    /// but configurable since some markets have wider or narrower ladders.
    pub depth_ticks: usize,
    /// Gap size (in price ticks/cents) above which two adjacent ask levels
    /// count as a "gap" for `ask_gap_ratio`.
    pub gap_tick_threshold: u8,
}

impl Default for SnapshotAdapter {
    fn default() -> Self {
        SnapshotAdapter {
            depth_ticks: 5,
            gap_tick_threshold: 2,
        }
    }
}

impl SnapshotAdapter {
    pub fn new(depth_ticks: usize, gap_tick_threshold: u8) -> Self {
        SnapshotAdapter {
            depth_ticks,
            gap_tick_threshold,
        }
    }

    /// Builds a `SignalSnapshot` from the current state of a `TokenBook`.
    ///
    /// `token_side` is required and must come from wherever the market was
    /// set up (see `TokenSide` doc comment) — this function does not, and
    /// must not, attempt to infer it from price or imbalance.
    pub fn build(&self, book: &TokenBook, token_side: TokenSide) -> SignalSnapshot {
        let bid_depth = book.bids.total_qty();
        let ask_depth = book.asks.total_qty();

        let imbalance = if bid_depth + ask_depth > 0.0 {
            (bid_depth - ask_depth) / (bid_depth + ask_depth)
        } else {
            0.0
        };

        let best_bid = book.best_bid().map(|p| p.as_f64()).unwrap_or(0.0);
        let best_ask = book.best_ask().map(|p| p.as_f64()).unwrap_or(0.0);

        let spread = match (book.best_bid(), book.best_ask()) {
            (Some(b), Some(a)) => (a.as_f64() - b.as_f64()).max(0.0),
            _ => 0.0,
        };

        let mid_prob = match (book.best_bid(), book.best_ask()) {
            (Some(b), Some(a)) => (b.as_f64() + a.as_f64()) / 2.0,
            (Some(b), None) => b.as_f64(),
            (None, Some(a)) => a.as_f64(),
            (None, None) => 0.5,
        };

        SignalSnapshot {
            bid_depth,
            ask_depth,
            best_bid,
            best_ask,
            spread,
            imbalance,
            ask_level_count: book.asks.depth_count(),
            ask_gap_ratio: self.gap_ratio(book),
            token_side,
            mid_prob,
            top5_ask_depth: book.asks.qty_within_ticks(self.depth_ticks),
            top5_bid_depth: book.bids.qty_within_ticks(self.depth_ticks),
        }
    }

    /// Fraction of adjacent ask-level price gaps (best-to-worst) that
    /// exceed `gap_tick_threshold` cents. 0.0 when fewer than two ask
    /// levels exist, since "gap ratio" is meaningless with 0 or 1 levels.
    fn gap_ratio(&self, book: &TokenBook) -> f64 {
        let prices: Vec<u8> = book
            .asks
            .iter_best_to_worst()
            .map(|(p, _)| p.cents())
            .collect();

        if prices.len() < 2 {
            return 0.0;
        }

        let gap_count = prices
            .windows(2)
            .filter(|w| {
                let diff = (w[1] as i16 - w[0] as i16).unsigned_abs();
                diff > self.gap_tick_threshold as u16
            })
            .count();

        gap_count as f64 / (prices.len() - 1) as f64
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::book::{Price, Size};

    fn book_with(bids: Vec<(u8, f64)>, asks: Vec<(u8, f64)>) -> TokenBook {
        let mut book = TokenBook::new("tok-1");
        book.apply_snapshot(
            bids.into_iter()
                .map(|(p, s)| (Price::new(p).unwrap(), Size::new(s).unwrap())),
            asks.into_iter()
                .map(|(p, s)| (Price::new(p).unwrap(), Size::new(s).unwrap())),
            1_000,
        );
        book
    }

    #[test]
    fn imbalance_uses_signed_minus_over_sum_formula() {
        let book = book_with(vec![(40, 100.0)], vec![(60, 100.0)]);
        let snap = SnapshotAdapter::default().build(&book, TokenSide::Yes);
        assert!((snap.imbalance - 0.0).abs() < 1e-9); // balanced -> 0, not 0.5
    }

    #[test]
    fn all_bids_no_asks_gives_imbalance_one() {
        let book = book_with(vec![(40, 100.0)], vec![]);
        let snap = SnapshotAdapter::default().build(&book, TokenSide::Yes);
        assert!((snap.imbalance - 1.0).abs() < 1e-9);
    }

    #[test]
    fn empty_book_has_zero_imbalance_and_half_mid_prob() {
        let book = TokenBook::new("tok-1");
        let snap = SnapshotAdapter::default().build(&book, TokenSide::No);
        assert_eq!(snap.imbalance, 0.0);
        assert_eq!(snap.mid_prob, 0.5);
        assert_eq!(snap.ask_level_count, 0);
    }

    #[test]
    fn gap_ratio_detects_sparse_ladder() {
        // asks at 50, 51, 60 cents (gap threshold 2): 50->51 fine, 51->60 is a gap
        let book = book_with(vec![], vec![(50, 10.0), (51, 10.0), (60, 10.0)]);
        let snap = SnapshotAdapter::default().build(&book, TokenSide::Yes);
        assert!((snap.ask_gap_ratio - 0.5).abs() < 1e-9); // 1 gap out of 2 adjacent pairs
    }

    #[test]
    fn gap_ratio_is_zero_with_fewer_than_two_levels() {
        let book = book_with(vec![], vec![(50, 10.0)]);
        let snap = SnapshotAdapter::default().build(&book, TokenSide::Yes);
        assert_eq!(snap.ask_gap_ratio, 0.0);
    }

    #[test]
    fn token_side_passes_through_unchanged_never_inferred() {
        let book = book_with(vec![(90, 100.0)], vec![(95, 1.0)]); // looks "Yes-winning" by price
        let snap = SnapshotAdapter::default().build(&book, TokenSide::No);
        assert_eq!(snap.token_side, TokenSide::No); // adapter respects the passed-in side
    }

    #[test]
    fn one_sided_book_mid_prob_falls_back_to_present_side() {
        let bid_only = book_with(vec![(40, 10.0)], vec![]);
        let snap = SnapshotAdapter::default().build(&bid_only, TokenSide::Yes);
        assert!((snap.mid_prob - 0.40).abs() < 1e-9);
    }
}
