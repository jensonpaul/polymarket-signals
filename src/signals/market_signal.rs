/// Discrete market state, from the signal engine's evaluation.
///
/// Interpretation (recovery_probability reference):
/// Healthy is above 0.25, Weakening is 0.10 to 0.25, Critical is 0.05 to
/// 0.10, ExtinctionLikely is 0.02 to 0.05, and Dead is below 0.02 with
/// asks gone.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MarketSignal {
    Healthy,
    Weakening,
    Critical,
    ExtinctionLikely,
    Dead,
}

impl MarketSignal {
    pub fn is_actionable_stop(self) -> bool {
        matches!(self, MarketSignal::Dead | MarketSignal::ExtinctionLikely)
    }

    pub fn as_str(&self) -> &'static str {
        match self {
            MarketSignal::Healthy => "healthy",
            MarketSignal::Weakening => "weakening",
            MarketSignal::Critical => "critical",
            MarketSignal::ExtinctionLikely => "extinction_likely",
            MarketSignal::Dead => "dead",
        }
    }
}

/// Execution-layer decision derived from `MarketSignal`.
#[derive(Debug, Clone, PartialEq)]
pub enum BuyDecision {
    Continue,
    SlowDown { reason: String },
    Stop { reason: String },
}

impl BuyDecision {
    pub fn is_stop(&self) -> bool {
        matches!(self, BuyDecision::Stop { .. })
    }

    pub fn is_slow_down(&self) -> bool {
        matches!(self, BuyDecision::SlowDown { .. })
    }

    pub fn from_signal(signal: MarketSignal, recovery_prob: f64) -> Self {
        match signal {
            MarketSignal::Dead => BuyDecision::Stop {
                reason: format!(
                    "market dead - asks exhausted and recovery_prob={:.3}",
                    recovery_prob
                ),
            },
            MarketSignal::ExtinctionLikely => BuyDecision::Stop {
                reason: format!("extinction likely - recovery_prob={:.3}", recovery_prob),
            },
            MarketSignal::Critical => BuyDecision::SlowDown {
                reason: format!("critical - recovery_prob={:.3}, reduce size", recovery_prob),
            },
            MarketSignal::Weakening => BuyDecision::SlowDown {
                reason: format!("weakening - recovery_prob={:.3}", recovery_prob),
            },
            MarketSignal::Healthy => BuyDecision::Continue,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dead_and_extinction_likely_are_actionable_stops() {
        assert!(MarketSignal::Dead.is_actionable_stop());
        assert!(MarketSignal::ExtinctionLikely.is_actionable_stop());
        assert!(!MarketSignal::Critical.is_actionable_stop());
        assert!(!MarketSignal::Healthy.is_actionable_stop());
    }

    #[test]
    fn buy_decision_from_signal_matches_severity() {
        assert!(BuyDecision::from_signal(MarketSignal::Dead, 0.01).is_stop());
        assert!(BuyDecision::from_signal(MarketSignal::ExtinctionLikely, 0.03).is_stop());
        assert!(BuyDecision::from_signal(MarketSignal::Critical, 0.08).is_slow_down());
        assert!(BuyDecision::from_signal(MarketSignal::Weakening, 0.20).is_slow_down());
        assert_eq!(
            BuyDecision::from_signal(MarketSignal::Healthy, 0.50),
            BuyDecision::Continue
        );
    }
}
