/// State of the underlying reference asset (e.g. BTC) that a strike market
/// resolves against.
///
/// Named generically (`UnderlyingState` not `BtcState`) because the same
/// math applies to any "will X be above/below strike at expiry" market —
/// ETH strike markets, election-odds-by-deadline markets with a polling
/// average as the "price", etc. A `pub type BtcState = UnderlyingState;`
/// alias is provided below for drop-in compatibility with the original
/// naming if you're wiring this into existing BTC-specific code.
#[derive(Debug, Clone, Copy)]
pub struct UnderlyingState {
    pub strike_price: f64,
    pub current_price: f64,

    /// Realized volatility (in price units, not %) over the trailing 15s.
    pub vol_15s: f64,
    /// Realized volatility over the trailing 30s.
    pub vol_30s: f64,

    pub seconds_remaining: f64,
}

pub type BtcState = UnderlyingState;

impl UnderlyingState {
    pub fn distance_from_strike(&self) -> f64 {
        (self.current_price - self.strike_price).abs()
    }
}

/// A dimensionless "survival score": how many standard deviations of
/// expected remaining movement separate the current price from the
/// strike, given the time left.
///
/// Higher = safer for the side currently winning (price needs to move
/// further, relative to its own volatility and the time left, to flip the
/// outcome). This is essentially an ad-hoc z-score using a square-root
/// time scaling, the same scaling random-walk diffusion gives you (std
/// dev grows with sqrt(t)) — not a rigorous options-pricing model, but a
/// fast, defensible heuristic for a live terminal.
///
/// `vol_30s` is used over `vol_15s` as the default sigma estimate because
/// it's less noisy; `vol_15s` is exposed on `UnderlyingState` for callers
/// who want to blend both or detect a vol regime change (15s vol spiking
/// above 30s vol is itself informative).
pub fn survival_score(state: &UnderlyingState) -> f64 {
    let distance = state.distance_from_strike();
    let sigma = state.vol_30s.max(1.0);
    let time = state.seconds_remaining.max(0.0);
    distance / (sigma * time.sqrt().max(1e-9))
}

/// Maps a survival score to a recovery probability in (0, 1) via a
/// logistic curve centered at score=2.0.
///
/// The center and steepness here are fit to "feel right" against the
/// interpretation table below, not derived from a fitted historical
/// dataset — treat this as a starting calibration. If you have resolved
/// markets to backtest against, refit `center`/`steepness` in
/// `recovery_probability_with_params` against realized outcomes before
/// trusting this for sizing.
///
/// ```text
/// score   recovery
/// ~0.0    0.88   (price right at strike — very live)
/// 2.0     0.50   (center)
/// 4.0     0.12
/// 6.0     0.02
/// 8.0     0.003
/// ```
pub fn recovery_probability(score: f64) -> f64 {
    recovery_probability_with_params(score, 2.0, 1.0)
}

/// Same as `recovery_probability` but with explicit logistic parameters,
/// for backtesting/calibration: `center` is the score at which recovery =
/// 0.5, `steepness` controls how sharply probability falls off as score
/// increases past center (higher = sharper cutoff).
pub fn recovery_probability_with_params(score: f64, center: f64, steepness: f64) -> f64 {
    1.0 / (1.0 + (steepness * (score - center)).exp())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn state(current: f64, strike: f64, vol30: f64, secs: f64) -> UnderlyingState {
        UnderlyingState {
            strike_price: strike,
            current_price: current,
            vol_15s: vol30,
            vol_30s: vol30,
            seconds_remaining: secs,
        }
    }

    #[test]
    fn price_at_strike_gives_zero_score_and_high_recovery() {
        let s = state(100_000.0, 100_000.0, 50.0, 60.0);
        let score = survival_score(&s);
        assert_eq!(score, 0.0);
        let recovery = recovery_probability(score);
        assert!(recovery > 0.85);
    }

    #[test]
    fn large_distance_with_little_time_gives_near_zero_recovery() {
        let s = state(101_000.0, 100_000.0, 20.0, 5.0);
        let score = survival_score(&s);
        let recovery = recovery_probability(score);
        assert!(recovery < 0.01);
    }

    #[test]
    fn score_is_monotonic_in_distance() {
        let near = state(100_100.0, 100_000.0, 50.0, 60.0);
        let far = state(101_000.0, 100_000.0, 50.0, 60.0);
        assert!(survival_score(&far) > survival_score(&near));
    }

    #[test]
    fn zero_seconds_remaining_does_not_divide_by_zero() {
        let s = state(101_000.0, 100_000.0, 50.0, 0.0);
        let score = survival_score(&s);
        assert!(score.is_finite());
        assert!(score > 0.0);
    }

    #[test]
    fn recovery_probability_is_monotonically_decreasing_in_score() {
        let r1 = recovery_probability(0.0);
        let r2 = recovery_probability(2.0);
        let r3 = recovery_probability(4.0);
        assert!(r1 > r2);
        assert!(r2 > r3);
        assert!((recovery_probability(2.0) - 0.5).abs() < 1e-9); // center
    }
}
