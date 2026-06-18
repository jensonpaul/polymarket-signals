//! Individual analysis layers, each implementing the [`Layer`](super::layer_trait::Layer) trait.
//!
//! Six built-in layers from the uploaded module, grouped into five files
//! per the requested final structure (extinction/depletion/imbalance/
//! velocity/btc):
//!
//! - `extinction.rs`: BookStructureLayer, AskExtinctionLayer
//! - `depletion.rs`:  ReplenishmentLayer, DepletionRateLayer
//! - `imbalance.rs`:  OrderFlowImbalancePlugin
//! - `velocity.rs`:   MidVelocityLayer, MomentumPlugin
//! - `btc.rs`:        BtcRatioLayer, VolatilityRegimePlugin
//!
//! None of these were rewritten to fit the integrated pipeline — only the
//! snapshot field access (method calls -> plain fields) and two threshold
//! constants (rescaled for the `imbalance` range change from [0,1] to
//! [-1,1], documented at each site) were touched.

pub mod btc;
pub mod depletion;
pub mod extinction;
pub mod imbalance;
pub mod velocity;

pub use btc::{BtcRatioLayer, VolatilityRegimePlugin};
pub use depletion::{DepletionRateLayer, ReplenishmentLayer};
pub use extinction::{AskExtinctionLayer, BookStructureLayer};
pub use imbalance::OrderFlowImbalancePlugin;
pub use velocity::{MidVelocityLayer, MomentumPlugin};
