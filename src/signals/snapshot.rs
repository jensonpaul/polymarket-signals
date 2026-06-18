use super::token_side::TokenSide;

/// The pure contract every analysis layer consumes.
///
/// This is intentionally a different shape from `state::MarketSnapshot`
/// (which describes the integrated pipeline's own book-derived view, in
/// cents-as-integers with `Option<Price>` for missing sides). Layers were
/// written against this exact shape — flat f64 prices, always-present
/// fields with sane defaults, an explicit `token_side` — and the layers
/// are not being rewritten to match the integrated pipeline's types.
/// `SnapshotAdapter` is the only thing that bridges the two.
#[derive(Debug, Clone)]
pub struct SignalSnapshot {
    pub bid_depth: f64,
    pub ask_depth: f64,

    /// Best bid as a probability in [0, 1], e.g. 0.42. Zero if no bids exist.
    pub best_bid: f64,
    /// Best ask as a probability in [0, 1], e.g. 0.44. Zero if no asks exist.
    pub best_ask: f64,

    /// best_ask - best_bid, in probability units. Zero if either side is
    /// missing (rather than a meaningless negative spread from a 0.0 default).
    pub spread: f64,

    /// (bid_depth - ask_depth) / (bid_depth + ask_depth), in [-1, 1].
    /// Positive = bid-heavy (asks being abandoned), negative = ask-heavy.
    /// 0.0 when both sides are empty.
    pub imbalance: f64,

    pub ask_level_count: usize,

    /// Fraction of adjacent ask levels with a gap exceeding the adapter's
    /// configured tick threshold. 0.0 when fewer than two ask levels exist.
    pub ask_gap_ratio: f64,

    /// Explicit, stored side — never inferred from price. See `TokenSide`.
    pub token_side: TokenSide,

    /// (best_bid + best_ask) / 2. Falls back to whichever single side is
    /// present if the book is one-sided, and 0.5 if the book is empty
    /// (an untraded market isn't evidence of either outcome).
    pub mid_prob: f64,

    /// Top-N ask depth, included alongside `ask_depth` because several
    /// layers (extinction, depletion rate) specifically care about depth
    /// *near the touch*, not total depth across the whole ladder.
    pub top5_ask_depth: f64,
    pub top5_bid_depth: f64,
}
