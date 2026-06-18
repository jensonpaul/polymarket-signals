use super::btc_state::BtcState;
use super::snapshot::SignalSnapshot;
use super::warnings::WarningSignal;

/// Core extension trait. Implement this for custom plugins.
///
/// Carried over unchanged from the uploaded layer module — layers consume
/// `SignalSnapshot` (the pure contract), not the integrated pipeline's own
/// book/state types, which is exactly what keeps a layer like
/// `BtcRatioLayer` reusable regardless of what orderbook implementation
/// sits underneath it.
pub trait Layer: Send + Sync {
    fn name(&self) -> &'static str;

    fn analyze(&mut self, snapshot: &SignalSnapshot, btc: &BtcState) -> LayerResult;

    /// Reset internal state (call when switching to a new market).
    fn reset(&mut self) {}
}

/// Output of a single layer's analysis pass.
#[derive(Debug, Default)]
pub struct LayerResult {
    /// Normalized exhaustion contribution [0.0, 1.0].
    pub score: f64,
    pub signals: Vec<WarningSignal>,
}
