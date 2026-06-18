use super::token_side::TokenSide;

/// External BTC market state fed into the signal engine each tick.
///
/// Carried over unchanged from the uploaded layer module: every built-in
/// layer and plugin calls these exact methods, so this type's surface is
/// fixed by that contract rather than by the integrated pipeline's own
/// `state::UnderlyingState`. If you need to feed the layers from the
/// integrated pipeline's underlying-asset state, convert at the call site
/// (it's a handful of fields, see `Pipeline::signals_for` in the bottom
/// layer of this crate) rather than changing this type.
#[derive(Debug, Clone)]
pub struct BtcState {
    /// Fixed strike price the market resolves against.
    pub strike_price: f64,
    /// Current BTC mid-price.
    pub current_price: f64,
    /// Realized volatility over the last 15 seconds (BTC points/sec).
    pub vol_15s: f64,
    /// Realized volatility over the last 30 seconds (BTC points/sec).
    pub vol_30s: f64,
    /// Seconds until market resolution.
    pub seconds_remaining: f64,
}

impl BtcState {
    pub fn distance_from_strike(&self) -> f64 {
        (self.current_price - self.strike_price).abs()
    }

    /// Expected BTC move over remaining time: sigma_30 * sqrt(t).
    /// Uses 30s vol as the primary sigma (more stable than 15s).
    pub fn expected_remaining_move(&self) -> f64 {
        self.vol_30s.max(1.0) * self.seconds_remaining.sqrt()
    }

    /// Core exhaustion ratio: distance / expected_remaining_move.
    ///
    /// An informal d-term from the Black-Scholes digital option formula.
    /// < 1.0 -> coin-flip territory; 2.0 -> leader has meaningful edge;
    /// > 3.0 -> near certainty, losing side collapses.
    pub fn survival_score(&self) -> f64 {
        let sigma = self.vol_30s.max(1.0);
        let expected = sigma * self.seconds_remaining.sqrt();
        if expected < 1e-9 {
            return f64::INFINITY;
        }
        self.distance_from_strike() / expected
    }

    /// Logistic approximation: probability the losing side recovers.
    pub fn recovery_probability(&self) -> f64 {
        let score = self.survival_score();
        if score.is_infinite() {
            return 0.0;
        }
        1.0 / (1.0 + (score - 2.0).exp())
    }

    /// Volatility regime ratio: short / long vol. < 1.0 means vol is
    /// compressing; approaching 0 = calm regime.
    pub fn vol_regime_ratio(&self) -> f64 {
        if self.vol_30s < 1e-9 {
            return 1.0;
        }
        self.vol_15s / self.vol_30s
    }

    /// Which side is currently losing.
    ///
    /// NOTE: this answers "which side is BTC price currently favoring",
    /// not "which TokenSide enum value to use for a given market" — those
    /// are different questions. A market's `TokenSide` is fixed at setup
    /// and must never be re-derived from this.
    pub fn losing_side(&self) -> TokenSide {
        if self.current_price > self.strike_price {
            TokenSide::No
        } else {
            TokenSide::Yes
        }
    }
}

impl BtcState {
    /// Constructs a `BtcState` from live terminal feed values.
    ///
    /// `strike_price` is set equal to `current_price` when zero (origin-VWAP
    /// lock not yet fired). This makes `distance_from_strike` zero and
    /// `recovery_probability` ≈ 0.50 — a conservative neutral during warm-up.
    ///
    /// `vol_15s` is approximated as `volatility_30s * 1.15`; a conservative
    /// short-window premium consistent with typical BTC vol term structure.
    pub fn from_snapshot(
        current_price:     f64,
        strike_price:      f64,
        volatility_30s:    f64,
        seconds_remaining: f64,
    ) -> Self {
        let effective_strike = if strike_price == 0.0 {
            current_price
        } else {
            strike_price
        };
        BtcState {
            strike_price:      effective_strike,
            current_price,
            vol_15s:           volatility_30s * 1.15,
            vol_30s:           volatility_30s.max(1.0),
            seconds_remaining,
        }
    }
}
