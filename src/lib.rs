//! polymarket_signals
//!
//! A layered pipeline for tracking Polymarket orderbooks and deriving
//! trading-relevant signals from them, without mixing concerns:
//!
//! ```text
//! Polymarket WS
//!       |
//!       v
//! OrderBookTracker      (book module)    - raw price/size levels per token
//!       |
//!       v
//! SnapshotAdapter       (signals::adapter) - bridges TokenBook -> SignalSnapshot
//!       |
//!       v
//! SignalSnapshot        (signals::snapshot) - pure contract for all layers
//!       |
//!       v
//! SignalEngine          (signals::signal) - runs the layer/plugin system
//! ```
//!
//! Each module is independently usable and independently testable: the
//! `book` module has no idea what a "signal" is, the `state` module has no
//! idea what a websocket is, the wire-format parser in `ws::messages` can
//! be fully unit tested with string literals and no network at all, and
//! every layer in `signals::layers` is written purely against
//! `signals::SignalSnapshot` with no knowledge of `book::TokenBook` or
//! websockets at all.
//!
//! `signals` is a ported, extended layer/plugin system (six analysis
//! layers plus three plugins: book structure, ask extinction,
//! replenishment, depletion rate, mid velocity, BTC ratio, order flow
//! imbalance, momentum, volatility regime) bridged onto this crate's own
//! `book::TokenBook` via `signals::SnapshotAdapter` rather than by
//! rewriting either side to match the other. See `signals` module docs
//! for the full data flow diagram.
//!
//! `state` (the original, simpler `MarketSnapshot`/`DepletionTracker`/
//! `UnderlyingState` trio) is retained as-is for callers who want a
//! lighter-weight view without the full layer system — `Pipeline` no
//! longer drives signal generation through it directly, but nothing
//! stops a caller from using `state::snapshot` standalone.
//!
//! `Pipeline` (in the crate root) is the convenience façade wiring
//! `OrderBookTracker` -> `SnapshotAdapter` -> `SignalEngine` together for
//! the common case of "consume a live feed, produce an `ExhaustionReport`
//! per tick." Reach for the individual modules directly if you need
//! something the façade doesn't expose.
//!
//! # Extending
//!
//! - New wire message types: add a variant to `ws::messages::RawMessage`
//!   and to `PolyMarketEvent`, then handle it in `OrderBookTracker::apply_event`.
//! - New layers: implement `signals::Layer` against `SignalSnapshot` and
//!   register it in `SignalEngine::standard` (or build a custom `Vec` via
//!   `SignalEngine::new`). Route its score into `LayerScores` in
//!   `signal.rs`'s `classify_layer_name` if it should count toward the
//!   weighted aggregate as a named built-in, or leave it unmatched to fall
//!   into `plugin_scores` automatically.
//! - New snapshot fields: add to `signals::SignalSnapshot` and compute the
//!   value in `signals::SnapshotAdapter::build` — never reach into
//!   `book::TokenBook` from inside a layer directly.
//! - A different underlying asset model: swap out the formulas inside
//!   `signals::BtcState` (survival_score, recovery_probability) for your
//!   own — every layer only calls its public methods, not its fields.

pub mod book;
pub mod error;
pub mod pipeline;
pub mod signals;
pub mod state;
pub mod ws;

pub use error::{PolyError, Result};
pub use pipeline::Pipeline;
