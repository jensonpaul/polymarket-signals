//! Mid-price and underlying-asset velocity tracking.
//!
//! Two layers, logic unchanged from the uploaded module:
//! - [`MidVelocityLayer`] — mid-price velocity vs BTC-implied velocity
//! - [`MomentumPlugin`]   — EWM BTC price momentum
//!
//! ENUM NOTE: the original `MomentumPlugin` matched on
//! `TokenSide::{Up, Down}`, which doesn't exist in this contract's
//! `TokenSide::{Yes, No}` (see `token_side.rs` for why Yes/No was chosen
//! and why it must be stored, never inferred). The mapping applied here
//! is `Up -> Yes` (BTC resolves above strike) and `Down -> No` (BTC
//! resolves at-or-below strike) — this is the only place that mapping is
//! encoded, and it mirrors `BtcState::losing_side`'s own `No`/`Yes` choice
//! one-for-one. The momentum-direction comparison logic itself (does EMA
//! direction push the losing side further away) is unchanged.

use std::collections::VecDeque;
use std::time::{Duration, Instant};

use crate::signals::btc_state::BtcState;
use crate::signals::layer_trait::{Layer, LayerResult};
use crate::signals::snapshot::SignalSnapshot;
use crate::signals::token_side::TokenSide;
use crate::signals::warnings::{SignalSeverity, WarningSignal};

// ── Mid velocity ──────────────────────────────────────────────────────────────

/// Tracks mid-price velocity and detects decoupling from BTC movement.
pub struct MidVelocityLayer {
    pub window: Duration,
    pub velocity_threshold: f64,
    pub decoupling_threshold: f64,

    mid_history: VecDeque<(Instant, f64)>,
    btc_history: VecDeque<(Instant, f64)>,
}

impl Default for MidVelocityLayer {
    fn default() -> Self {
        Self {
            window: Duration::from_secs(10),
            velocity_threshold: 0.005,
            decoupling_threshold: 0.003,
            mid_history: VecDeque::new(),
            btc_history: VecDeque::new(),
        }
    }
}

impl MidVelocityLayer {
    fn velocity(history: &VecDeque<(Instant, f64)>) -> Option<f64> {
        if history.len() < 2 {
            return None;
        }
        let (t0, v0) = history.front()?;
        let (t1, v1) = history.back()?;
        let dt = t1.duration_since(*t0).as_secs_f64();
        if dt < 0.01 {
            return None;
        }
        Some((v1 - v0) / dt)
    }
}

impl Layer for MidVelocityLayer {
    fn name(&self) -> &'static str {
        "mid_velocity"
    }

    fn reset(&mut self) {
        self.mid_history.clear();
        self.btc_history.clear();
    }

    fn analyze(&mut self, snap: &SignalSnapshot, btc: &BtcState) -> LayerResult {
        let now = Instant::now();
        let mut signals = Vec::new();
        let mut score = 0.0_f64;

        // snap.mid_prob is a plain field on SignalSnapshot (always present,
        // with sane fallbacks computed by the adapter), unlike the original
        // module's `Option<f64>`-returning `mid_prob()` method.
        self.mid_history.push_back((now, snap.mid_prob));
        self.btc_history.push_back((now, btc.current_price));

        self.mid_history
            .retain(|(t, _)| now.duration_since(*t) <= self.window);
        self.btc_history
            .retain(|(t, _)| now.duration_since(*t) <= self.window);

        if let Some(mid_vel) = Self::velocity(&self.mid_history) {
            let abs_vel = mid_vel.abs();
            if abs_vel > self.velocity_threshold {
                signals.push(WarningSignal::MidAccelerating {
                    velocity_per_sec: mid_vel,
                });
                score += 0.5 * (abs_vel / (self.velocity_threshold * 5.0)).min(1.0);
            }

            if let Some(btc_vel) = Self::velocity(&self.btc_history) {
                let expected_move = btc.expected_remaining_move().max(1.0);
                let btc_implied = (btc_vel.abs() / expected_move) * 0.5;
                let excess = abs_vel - btc_implied;
                if excess > self.decoupling_threshold {
                    signals.push(WarningSignal::MidDecoupledFromUnderlying {
                        excess_velocity: excess,
                    });
                    score += 0.5 * (excess / (self.decoupling_threshold * 3.0)).min(1.0);
                }
            }
        }

        LayerResult {
            score: score.min(1.0),
            signals,
        }
    }
}

// ── Momentum ──────────────────────────────────────────────────────────────────

/// BTC price momentum via exponential weighted moving average.
///
/// Strong momentum away from strike = losing side being pushed further out.
pub struct MomentumPlugin {
    pub alpha: f64,
    pub momentum_threshold: f64,
    ema: Option<f64>,
    prev_price: Option<f64>,
    prev_time: Option<Instant>,
}

impl Default for MomentumPlugin {
    fn default() -> Self {
        Self {
            alpha: 0.3,
            momentum_threshold: 10.0,
            ema: None,
            prev_price: None,
            prev_time: None,
        }
    }
}

impl Layer for MomentumPlugin {
    fn name(&self) -> &'static str {
        "momentum"
    }

    fn reset(&mut self) {
        self.ema = None;
        self.prev_price = None;
        self.prev_time = None;
    }

    fn analyze(&mut self, _snap: &SignalSnapshot, btc: &BtcState) -> LayerResult {
        let now = Instant::now();
        let price = btc.current_price;
        let mut signals = Vec::new();
        let mut score = 0.0_f64;

        if let (Some(prev_p), Some(prev_t)) = (self.prev_price, self.prev_time) {
            let dt = now.duration_since(prev_t).as_secs_f64();
            if dt > 0.001 {
                let raw_vel = (price - prev_p) / dt;
                let ema = self.alpha * raw_vel + (1.0 - self.alpha) * self.ema.unwrap_or(raw_vel);
                self.ema = Some(ema);

                let losing = btc.losing_side();
                // Up -> Yes, Down -> No (see module doc comment for why).
                let momentum_against_losing = matches!(
                    (losing, ema > 0.0),
                    (TokenSide::No, true) | (TokenSide::Yes, false)
                );

                if momentum_against_losing && ema.abs() > self.momentum_threshold {
                    signals.push(WarningSignal::Custom {
                        name: "momentum".into(),
                        severity: SignalSeverity::Medium,
                        detail: format!(
                            "BTC EWM momentum {:.2} pts/sec against {} side",
                            ema.abs(),
                            losing
                        ),
                    });
                    score = (ema.abs() / (self.momentum_threshold * 3.0)).min(1.0);
                }
            }
        }

        self.prev_price = Some(price);
        self.prev_time = Some(now);

        LayerResult { score, signals }
    }
}
