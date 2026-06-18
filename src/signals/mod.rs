//! Layer 3 replacement: the uploaded module's layer/plugin system, bridged
//! onto the integrated pipeline's own `book::TokenBook` via an explicit
//! adapter rather than by rewriting either side.
//!
//! ```text
//! OrderBookTracker
//!         |
//!         v
//! Integrated Snapshot   (state::MarketSnapshot - unchanged, still used
//!         |              by anything that wants the original lightweight
//!         |              view, e.g. simple terminals)
//!         v
//! SnapshotAdapter        (this module's adapter.rs - bridges TokenBook
//!         |               directly to SignalSnapshot)
//!         v
//! SignalSnapshot          (this module's snapshot.rs - the pure contract
//!         |                every layer was written against)
//!         v
//! SignalEngine            (this module's signal.rs - the piece missing
//!         |                from the uploaded module; runs all layers)
//!         v
//! ExhaustionReport
//! ```
//!
//! Design rule enforced by this module boundary: layers never see
//! websocket state or `TokenBook` directly. Only `SnapshotAdapter` knows
//! both shapes; everything past it speaks `SignalSnapshot` exclusively.

pub mod adapter;
pub mod btc_state;
pub mod layer_trait;
pub mod layers;
pub mod market_signal;
pub mod report;
pub mod signal;
pub mod snapshot;
pub mod token_side;
pub mod warnings;

pub use adapter::SnapshotAdapter;
pub use btc_state::BtcState;
pub use layer_trait::{Layer, LayerResult};
pub use market_signal::{BuyDecision, MarketSignal};
pub use report::{ExhaustionReport, LayerScores, PolymarketSignals};
pub use signal::{SignalEngine, SignalThresholds};
pub use snapshot::SignalSnapshot;
pub use token_side::TokenSide;
pub use warnings::{SignalSeverity, WarningSignal};
