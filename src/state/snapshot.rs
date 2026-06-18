use crate::book::TokenBook;

/// Number of price levels considered "near touch" for top-N depth metrics.
/// Exposed as a constant rather than hardcoded so callers can override via
/// `snapshot_with_depth` if a market needs a different resolution (e.g. a
/// market with very wide ticks might want top-3 instead of top-5).
pub const DEFAULT_DEPTH_TICKS: usize = 5;

/// A point-in-time, derived view of a book — this is what every layer
/// above orderbook maintenance should consume. It deliberately throws away
/// individual price levels; the signal layer should never need to know
/// "what's the size at exactly 43 cents", only aggregate shape.
#[derive(Debug, Clone, PartialEq)]
pub struct MarketSnapshot {
    pub token_id: String,
    pub timestamp_ms: i64,

    pub best_bid_cents: Option<u8>,
    pub best_ask_cents: Option<u8>,
    pub mid_price: Option<f64>,
    pub spread_cents: Option<i32>,

    pub bid_depth: f64,
    pub ask_depth: f64,

    pub top_bid_depth: f64,
    pub top_ask_depth: f64,
    pub depth_ticks: usize,

    /// bid_depth / (bid_depth + ask_depth). 0.5 = balanced, 1.0 = all bids
    /// (no ask liquidity at all), 0.0 = all asks. Defaults to 0.5 when both
    /// sides are empty so an untraded market doesn't read as infinitely
    /// imbalanced.
    pub imbalance: f64,

    /// True when the ask side has collapsed to near-nothing while bids
    /// dominate — i.e. the "losing" side of a binary market is being
    /// abandoned. See `ExtinctionParams` for the thresholds.
    pub ask_extinction: bool,
    /// Mirror of `ask_extinction` for the opposite side, included for
    /// symmetry — a market can resolve NO just as easily as YES.
    pub bid_extinction: bool,
}

/// Thresholds for extinction detection, factored out of the function body
/// so they're tunable per-market instead of hardcoded magic numbers buried
/// in logic.
#[derive(Debug, Clone, Copy)]
pub struct ExtinctionParams {
    pub min_depth_threshold: f64,
    pub min_imbalance: f64,
}

impl Default for ExtinctionParams {
    fn default() -> Self {
        ExtinctionParams {
            min_depth_threshold: 25.0,
            min_imbalance: 0.95,
        }
    }
}

/// Builds a `MarketSnapshot` from the current state of a `TokenBook`.
///
/// This is a pure function — same book in, same snapshot out — which is
/// what makes the signal layer testable without a live feed: construct a
/// `TokenBook` by hand, snapshot it, assert on the result.
pub fn snapshot(book: &TokenBook, params: ExtinctionParams) -> MarketSnapshot {
    snapshot_with_depth(book, params, DEFAULT_DEPTH_TICKS)
}

pub fn snapshot_with_depth(
    book: &TokenBook,
    params: ExtinctionParams,
    depth_ticks: usize,
) -> MarketSnapshot {
    let bid_depth = book.bids.total_qty();
    let ask_depth = book.asks.total_qty();

    let imbalance = if bid_depth + ask_depth > 0.0 {
        bid_depth / (bid_depth + ask_depth)
    } else {
        0.5
    };

    let top_bid_depth = book.bids.qty_within_ticks(depth_ticks);
    let top_ask_depth = book.asks.qty_within_ticks(depth_ticks);

    let ask_extinction =
        top_ask_depth < params.min_depth_threshold && imbalance > params.min_imbalance;
    let bid_extinction =
        top_bid_depth < params.min_depth_threshold && (1.0 - imbalance) > params.min_imbalance;

    MarketSnapshot {
        token_id: book.token_id.clone(),
        timestamp_ms: book.last_update_ms.unwrap_or(0),

        best_bid_cents: book.best_bid().map(|p| p.cents()),
        best_ask_cents: book.best_ask().map(|p| p.cents()),
        mid_price: book.mid_price(),
        spread_cents: book.spread_cents(),

        bid_depth,
        ask_depth,

        top_bid_depth,
        top_ask_depth,
        depth_ticks,

        imbalance,

        ask_extinction,
        bid_extinction,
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
    fn balanced_book_has_imbalance_near_half() {
        let book = book_with(vec![(40, 100.0)], vec![(60, 100.0)]);
        let snap = snapshot(&book, ExtinctionParams::default());
        assert!((snap.imbalance - 0.5).abs() < 1e-9);
        assert!(!snap.ask_extinction);
        assert!(!snap.bid_extinction);
    }

    #[test]
    fn thin_ask_with_dominant_bid_triggers_ask_extinction() {
        let book = book_with(vec![(48, 5_000.0)], vec![(52, 10.0)]);
        let snap = snapshot(&book, ExtinctionParams::default());
        assert!(snap.imbalance > 0.95);
        assert!(snap.ask_extinction);
        assert!(!snap.bid_extinction);
    }

    #[test]
    fn empty_book_defaults_to_balanced_not_extinct() {
        let book = TokenBook::new("tok-1");
        let snap = snapshot(&book, ExtinctionParams::default());
        assert_eq!(snap.imbalance, 0.5);
        assert!(!snap.ask_extinction);
        assert_eq!(snap.best_bid_cents, None);
    }

    #[test]
    fn custom_extinction_params_change_sensitivity() {
        let book = book_with(vec![(48, 5_000.0)], vec![(52, 30.0)]);
        let strict = ExtinctionParams {
            min_depth_threshold: 25.0,
            min_imbalance: 0.95,
        };
        let lenient = ExtinctionParams {
            min_depth_threshold: 50.0,
            min_imbalance: 0.95,
        };
        assert!(!snapshot(&book, strict).ask_extinction); // 30 > 25 threshold
        assert!(snapshot(&book, lenient).ask_extinction); // 30 < 50 threshold
    }
}
