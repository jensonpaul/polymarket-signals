//! Rolling bid/ask depth imbalance tracking.

use std::collections::VecDeque;
use std::time::{Duration, Instant};

use crate::signals::btc_state::BtcState;
use crate::signals::layer_trait::{Layer, LayerResult};
use crate::signals::snapshot::SignalSnapshot;
use crate::signals::warnings::{SignalSeverity, WarningSignal};

/// Rolling bid/ask depth imbalance tracker.
///
/// Heavy bid-side dominance on the losing token confirms directional
/// conviction — bids are defensive, not aggressive.
///
/// UNIT NOTE: same rescaling as `AskExtinctionLayer` — the original
/// threshold of 0.90 was tuned against `imbalance` on a [0, 1] scale.
/// `SignalSnapshot::imbalance` is [-1, 1] per the adapter contract, so the
/// threshold here is rescaled to ~0.80 (`2 * 0.90 - 1`). The averaging,
/// scoring, and control flow are otherwise identical to the original.
pub struct OrderFlowImbalancePlugin {
    pub imbalance_threshold: f64,
    pub window: Duration,
    history: VecDeque<(Instant, f64)>,
}

impl Default for OrderFlowImbalancePlugin {
    fn default() -> Self {
        Self {
            imbalance_threshold: 0.80,
            window: Duration::from_secs(15),
            history: VecDeque::new(),
        }
    }
}

impl Layer for OrderFlowImbalancePlugin {
    fn name(&self) -> &'static str {
        "order_flow_imbalance"
    }

    fn reset(&mut self) {
        self.history.clear();
    }

    fn analyze(&mut self, snap: &SignalSnapshot, _btc: &BtcState) -> LayerResult {
        let now = Instant::now();
        self.history.push_back((now, snap.imbalance));
        self.history
            .retain(|(t, _)| now.duration_since(*t) <= self.window);

        let avg = if self.history.is_empty() {
            0.0
        } else {
            self.history.iter().map(|(_, v)| v).sum::<f64>() / self.history.len() as f64
        };

        let mut signals = Vec::new();
        let score = if avg >= self.imbalance_threshold {
            signals.push(WarningSignal::Custom {
                name: "order_flow_imbalance".into(),
                severity: SignalSeverity::High,
                detail: format!(
                    "rolling imbalance {:.3} >= threshold {:.2}",
                    avg, self.imbalance_threshold
                ),
            });
            ((avg - self.imbalance_threshold) / (1.0 - self.imbalance_threshold)).min(1.0)
        } else {
            0.0
        };

        LayerResult { score, signals }
    }
}
