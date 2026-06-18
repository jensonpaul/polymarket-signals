//! Layer 2: market state estimation.
//!
//! Turns raw books (layer 1) into derived, decision-relevant quantities:
//! depth/imbalance snapshots, depletion rates over time, and underlying-
//! asset survival scoring. Nothing in this layer emits a "signal" or
//! recommendation — that's layer 3's job. This layer only describes
//! "what is true about the market right now and how is it trending".

mod depletion;
mod snapshot;
mod underlying;

pub use depletion::DepletionTracker;
pub use snapshot::{
    snapshot, snapshot_with_depth, ExtinctionParams, MarketSnapshot, DEFAULT_DEPTH_TICKS,
};
pub use underlying::{
    recovery_probability, recovery_probability_with_params, survival_score, BtcState,
    UnderlyingState,
};
