use std::time::SystemTime;

use super::market_signal::{BuyDecision, MarketSignal};
use super::token_side::TokenSide;
use super::warnings::WarningSignal;

/// Every meaningful derived value, exposed for the terminal to display.
///
/// Philosophy carried over unchanged: don't collapse signals into one
/// score prematurely. The terminal (and the human) should see all of
/// these simultaneously, with `market_signal` as a convenience summary
/// rather than the only output.
#[derive(Debug, Clone)]
pub struct PolymarketSignals {
    // orderbook
    /// Bid/(bid+ask) ratio on the [-1, 1] SignalSnapshot scale (see
    /// `SignalSnapshot::imbalance` doc comment). > 0.80 with thin asks is
    /// extinction territory under the rescaled threshold used here.
    pub imbalance: f64,
    pub ask_depth: f64,
    /// Change in top-5 ask depth per second (negative = being consumed).
    /// `None` until `DepletionRateLayer` has at least two observations.
    pub ask_depletion_rate: Option<f64>,
    pub top5_ask_depth: f64,

    // btc
    pub distance_from_strike: f64,
    pub expected_remaining_move: f64,
    pub vol_regime_ratio: f64,

    // probabilities
    pub survival_score: f64,
    pub recovery_probability: f64,

    // discrete state
    pub market_signal: MarketSignal,
}

/// Full report returned by the signal engine on every tick.
#[derive(Debug, Clone)]
pub struct ExhaustionReport {
    pub token: TokenSide,
    pub timestamp: SystemTime,

    /// All raw, meaningful signals - emit all of these to the terminal.
    pub raw_signals: PolymarketSignals,

    /// All typed warning signals fired this tick.
    pub warnings: Vec<WarningSignal>,

    /// Discrete 5-state market condition.
    pub market_signal: MarketSignal,

    /// Execution-layer decision derived from `market_signal`.
    pub decision: BuyDecision,

    /// Per-layer score breakdown for diagnostics.
    pub layer_scores: LayerScores,
}

/// Per-layer score breakdown, each in [0.0, 1.0].
#[derive(Debug, Clone, Default)]
pub struct LayerScores {
    pub book_structure: f64,
    pub ask_extinction: f64,
    pub replenishment: f64,
    pub depletion_rate: f64,
    pub mid_velocity: f64,
    pub btc_ratio: f64,
    pub plugin_scores: Vec<(String, f64)>,
}

impl LayerScores {
    /// Weighted aggregate across built-in layers.
    ///
    /// Weights reflect signal reliability in practice: replenishment is
    /// weighted highest (35%) as the most reliable early signal, btc_ratio
    /// next (25%) as the core mathematical grounding, depletion_rate at
    /// 15% as strong but lagging versus replenishment, book_structure and
    /// ask_extinction at 10% each (structural/confirming), and
    /// mid_velocity lowest (5%) since it's largely derived from the
    /// signals above it.
    pub fn aggregate(&self) -> f64 {
        let base: f64 = [
            (self.book_structure, 0.10_f64),
            (self.ask_extinction, 0.10),
            (self.replenishment, 0.35),
            (self.depletion_rate, 0.15),
            (self.mid_velocity, 0.05),
            (self.btc_ratio, 0.25),
        ]
        .iter()
        .map(|(s, w)| s * w)
        .sum();

        if self.plugin_scores.is_empty() {
            return base;
        }
        let plugin_avg = self.plugin_scores.iter().map(|(_, s)| s).sum::<f64>()
            / self.plugin_scores.len() as f64;

        // Plugins blend in at 15%; shrink base proportionally.
        base * 0.85 + plugin_avg * 0.15
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn aggregate_with_no_plugins_uses_base_weights_only() {
        let scores = LayerScores {
            replenishment: 1.0,
            ..Default::default()
        };
        // replenishment alone at weight 0.35
        assert!((scores.aggregate() - 0.35).abs() < 1e-9);
    }

    #[test]
    fn aggregate_blends_plugin_scores_at_fifteen_percent() {
        let base_only = LayerScores {
            btc_ratio: 1.0,
            ..Default::default()
        };
        let base_val = base_only.aggregate(); // 0.25

        let with_plugin = LayerScores {
            btc_ratio: 1.0,
            plugin_scores: vec![("test_plugin".into(), 1.0)],
            ..Default::default()
        };
        let blended = with_plugin.aggregate();
        // base*0.85 + 1.0*0.15
        let expected = base_val * 0.85 + 0.15;
        assert!((blended - expected).abs() < 1e-9);
    }

    #[test]
    fn all_zero_scores_aggregate_to_zero() {
        let scores = LayerScores::default();
        assert_eq!(scores.aggregate(), 0.0);
    }
}
