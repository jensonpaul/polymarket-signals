//! Survival score, recovery probability, and volatility regime.
//!
//! Two layers, unchanged in logic from the uploaded module:
//! - [`BtcRatioLayer`] — survival score / recovery probability, the
//!   closest thing to a formal Black-Scholes d-term available from live
//!   data, and the primary mathematical anchor of the signal engine.
//! - [`VolatilityRegimePlugin`] — detects sudden volatility compression.
//!
//! Neither layer reads `imbalance` or `token_side`, so nothing here needed
//! adapting beyond the import path.

use std::collections::VecDeque;
use std::time::{Duration, Instant};

use crate::signals::btc_state::BtcState;
use crate::signals::layer_trait::{Layer, LayerResult};
use crate::signals::snapshot::SignalSnapshot;
use crate::signals::warnings::{SignalSeverity, WarningSignal};

// ── BTC ratio ─────────────────────────────────────────────────────────────────

/// Survival score + recovery probability layer.
pub struct BtcRatioLayer {
    pub elevated_threshold: f64,
    pub critical_threshold: f64,
    pub time_collapse_secs: f64,
    pub vol_regime_calm_threshold: f64,
}

impl Default for BtcRatioLayer {
    fn default() -> Self {
        Self {
            elevated_threshold: 2.0,
            critical_threshold: 3.0,
            time_collapse_secs: 30.0,
            vol_regime_calm_threshold: 0.5,
        }
    }
}

impl Layer for BtcRatioLayer {
    fn name(&self) -> &'static str {
        "btc_ratio"
    }

    fn analyze(&mut self, _snap: &SignalSnapshot, btc: &BtcState) -> LayerResult {
        let mut signals = Vec::new();
        let mut score = 0.0_f64;

        let survival = btc.survival_score();
        let recovery = btc.recovery_probability();
        let regime = btc.vol_regime_ratio();

        if survival.is_infinite() {
            signals.push(WarningSignal::SurvivalScoreInfinite);
            return LayerResult {
                score: 1.0,
                signals,
            };
        }

        if survival >= self.critical_threshold {
            signals.push(WarningSignal::SurvivalScoreCritical { score: survival });
            score = 1.0;
        } else if survival >= self.elevated_threshold {
            signals.push(WarningSignal::SurvivalScoreElevated { score: survival });
            score = (survival - self.elevated_threshold)
                / (self.critical_threshold - self.elevated_threshold);
        }

        if recovery < 0.05 {
            signals.push(WarningSignal::RecoveryProbabilityLow { prob: recovery });
            score = score.max(0.8);
        }

        if btc.seconds_remaining < self.time_collapse_secs {
            signals.push(WarningSignal::TimeCollapsing {
                secs_remaining: btc.seconds_remaining,
            });
            let time_factor = 1.0 - btc.seconds_remaining / self.time_collapse_secs;
            score = (score + time_factor * 0.3).min(1.0);
        }

        if regime < self.vol_regime_calm_threshold {
            signals.push(WarningSignal::VolRegimeCalm { ratio: regime });
            score = (score * 1.2).min(1.0);
        }

        LayerResult {
            score: score.min(1.0),
            signals,
        }
    }
}

// ── Volatility regime ─────────────────────────────────────────────────────────

/// Detects sudden volatility compression (calm-regime drop).
///
/// A rapid vol drop while BTC is away from strike accelerates exhaustion:
/// the market concludes the remaining time won't produce enough movement
/// to threaten the leader.
///
/// Note: this plugin uses the raw BTC price series for its own vol
/// computation rather than `btc.vol_15s`/`btc.vol_30s` — it can serve as
/// an independent verification or be wired to the same source depending
/// on your architecture.
pub struct VolatilityRegimePlugin {
    pub short_window: Duration,
    pub long_window: Duration,
    pub calm_ratio_threshold: f64,
    price_history: VecDeque<(Instant, f64)>,
}

impl Default for VolatilityRegimePlugin {
    fn default() -> Self {
        Self {
            short_window: Duration::from_secs(10),
            long_window: Duration::from_secs(60),
            calm_ratio_threshold: 0.4,
            price_history: VecDeque::new(),
        }
    }
}

impl VolatilityRegimePlugin {
    fn realized_vol(prices: impl Iterator<Item = f64>) -> f64 {
        let v: Vec<f64> = prices.collect();
        if v.len() < 2 {
            return 0.0;
        }
        let returns: Vec<f64> = v.windows(2).map(|w| w[1] - w[0]).collect();
        let mean = returns.iter().sum::<f64>() / returns.len() as f64;
        let var = returns.iter().map(|r| (r - mean).powi(2)).sum::<f64>() / returns.len() as f64;
        var.sqrt()
    }
}

impl Layer for VolatilityRegimePlugin {
    fn name(&self) -> &'static str {
        "volatility_regime"
    }

    fn reset(&mut self) {
        self.price_history.clear();
    }

    fn analyze(&mut self, _snap: &SignalSnapshot, btc: &BtcState) -> LayerResult {
        let now = Instant::now();
        self.price_history.push_back((now, btc.current_price));
        self.price_history
            .retain(|(t, _)| now.duration_since(*t) <= self.long_window);

        let short_cutoff = now.checked_sub(self.short_window).unwrap_or(now);
        let short_vol = Self::realized_vol(
            self.price_history
                .iter()
                .filter(|(t, _)| *t >= short_cutoff)
                .map(|(_, p)| *p),
        );
        let long_vol = Self::realized_vol(self.price_history.iter().map(|(_, p)| *p));

        let mut signals = Vec::new();
        let mut score = 0.0_f64;

        if long_vol > 1e-9 {
            let ratio = short_vol / long_vol;
            if ratio < self.calm_ratio_threshold {
                signals.push(WarningSignal::Custom {
                    name: "volatility_regime".into(),
                    severity: SignalSeverity::Medium,
                    detail: format!(
                        "vol regime compressed: short/long={:.2} (threshold {:.2})",
                        ratio, self.calm_ratio_threshold
                    ),
                });
                score = (1.0 - ratio / self.calm_ratio_threshold).min(1.0) * 0.7;
            }
        }

        LayerResult {
            score: score.min(1.0),
            signals,
        }
    }
}
