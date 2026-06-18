//! Depth consumption over time: maker withdrawal and depletion slope.
//!
//! Two layers, unchanged in logic from the uploaded module:
//! - [`ReplenishmentLayer`] — maker withdrawal via non-replenishment
//! - [`DepletionRateLayer`] — rate-of-depth-consumption slope
//!
//! Neither layer touches `imbalance`, so no threshold rescaling was needed
//! porting these from the original `MarketSnapshot` to `SignalSnapshot` —
//! only the field/method names at the call sites changed (`snap.best_ask`
//! is now a flat f64 probability rather than `Option<Price>`, handled
//! below).

use std::collections::{HashMap, VecDeque};
use std::time::{Duration, Instant};

use crate::signals::btc_state::BtcState;
use crate::signals::layer_trait::{Layer, LayerResult};
use crate::signals::snapshot::SignalSnapshot;
use crate::signals::warnings::WarningSignal;

// ── Replenishment ─────────────────────────────────────────────────────────────

/// Tracks whether cleared ask levels are replenished by makers.
///
/// Non-replenishment is the most reliable early signal: it fires 5-15s
/// before full exhaustion and indicates makers have stopped quoting.
pub struct ReplenishmentLayer {
    pub replenish_window: Duration,
    pub failure_threshold: u32,
    pub failure_window: Duration,
    /// Cents precision for bucketing prices (avoids float noise).
    pub tick_precision: u32,

    cleared_at: HashMap<u32, Instant>,
    failure_times: VecDeque<Instant>,
}

impl Default for ReplenishmentLayer {
    fn default() -> Self {
        Self {
            replenish_window: Duration::from_secs(3),
            failure_threshold: 2,
            failure_window: Duration::from_secs(30),
            tick_precision: 100,
            cleared_at: HashMap::new(),
            failure_times: VecDeque::new(),
        }
    }
}

impl ReplenishmentLayer {
    /// Converts a probability-unit price (e.g. 0.44) into an integer cent
    /// tick for HashMap bucketing. `SignalSnapshot::best_ask` is a flat f64
    /// probability (the contract's chosen representation), unlike the
    /// original module's `Option<Price>` in integer cents directly — this
    /// conversion is the adapter boundary's inverse, needed only here.
    fn price_to_tick(&self, price: f64) -> u32 {
        (price * self.tick_precision as f64).round() as u32
    }

    fn prune_failures(&mut self, now: Instant) {
        while self
            .failure_times
            .front()
            .map(|t| now.duration_since(*t) > self.failure_window)
            .unwrap_or(false)
        {
            self.failure_times.pop_front();
        }
    }
}

impl Layer for ReplenishmentLayer {
    fn name(&self) -> &'static str {
        "replenishment"
    }

    fn reset(&mut self) {
        self.cleared_at.clear();
        self.failure_times.clear();
    }

    fn analyze(&mut self, snap: &SignalSnapshot, _btc: &BtcState) -> LayerResult {
        let now = Instant::now();
        let mut signals = Vec::new();

        // Current ask ticks from snapshot (best_ask as proxy — in production
        // you'd pass full ask-side ticks directly; this layer is best fed
        // from TokenBook diffs for multi-level replenishment tracking).
        let current_ticks: std::collections::HashSet<u32> = if snap.best_ask > 0.0 {
            std::iter::once(self.price_to_tick(snap.best_ask)).collect()
        } else {
            std::collections::HashSet::new()
        };

        let mut new_cleared: HashMap<u32, Instant> = HashMap::new();
        for (&tick, &cleared_time) in &self.cleared_at {
            let elapsed = now.duration_since(cleared_time);
            if current_ticks.contains(&tick) {
                new_cleared.insert(tick, cleared_time); // still there
            } else if elapsed > self.replenish_window {
                // Gone and not replenished in time
                signals.push(WarningSignal::ReplenishmentFailure {
                    level_price_cents: tick,
                    elapsed_secs: elapsed.as_secs_f64(),
                });
                self.failure_times.push_back(now);
                // Don't carry into new_cleared
            } else {
                new_cleared.insert(tick, cleared_time); // still within window
            }
        }

        // Register current ask ticks for next tick's check
        for tick in &current_ticks {
            new_cleared.entry(*tick).or_insert(now);
        }
        self.cleared_at = new_cleared;

        self.prune_failures(now);
        let recent_failures = self.failure_times.len() as u32;

        if recent_failures >= self.failure_threshold {
            signals.push(WarningSignal::HighReplenishFailureRate {
                failures: recent_failures,
                window_secs: self.failure_window.as_secs_f64(),
            });
        }

        if snap.ask_level_count == 0 {
            signals.push(WarningSignal::MakerWithdrawal);
        }

        let score = {
            let failure_score =
                (recent_failures as f64 / (self.failure_threshold as f64 * 2.0)).min(1.0);
            let withdrawal = if snap.ask_level_count == 0 { 1.0 } else { 0.0 };
            (failure_score * 0.6 + withdrawal * 0.4).min(1.0)
        };

        LayerResult { score, signals }
    }
}

// ── Depletion rate ───────────────────────────────────────────────────────────

/// Tracks the rate at which top-5 ask depth is consumed over time.
///
/// A rapidly negative slope is often the earliest signal that the losing
/// side is being abandoned, ahead of full extinction.
///
/// ```text
/// depth: 1200 -> 900 -> 650 -> 400 -> 180 -> 40 -> 0
/// rate  (per sec):  -300  -250  -250  -220  -140  -> accelerating exit
/// ```
pub struct DepletionRateLayer {
    /// Window over which to compute the slope.
    pub window: Duration,
    /// Rate (depth units / sec) below which to emit a signal (negative = depletion).
    pub rate_threshold: f64,

    history: VecDeque<(Instant, f64)>,
}

impl Default for DepletionRateLayer {
    fn default() -> Self {
        Self {
            window: Duration::from_secs(10),
            rate_threshold: -5.0,
            history: VecDeque::new(),
        }
    }
}

impl Layer for DepletionRateLayer {
    fn name(&self) -> &'static str {
        "depletion_rate"
    }

    fn reset(&mut self) {
        self.history.clear();
    }

    fn analyze(&mut self, snap: &SignalSnapshot, _btc: &BtcState) -> LayerResult {
        let now = Instant::now();
        self.history.push_back((now, snap.top5_ask_depth));
        self.history
            .retain(|(t, _)| now.duration_since(*t) <= self.window);

        let mut signals = Vec::new();
        let mut score = 0.0_f64;

        if self.history.len() >= 2 {
            let (t0, d0) = self.history.front().unwrap();
            let (t1, d1) = self.history.back().unwrap();
            let dt = t1.duration_since(*t0).as_secs_f64();
            if dt > 0.1 {
                let rate = (d1 - d0) / dt; // negative = depleting
                if rate < self.rate_threshold {
                    signals.push(WarningSignal::AskDepletionAccelerating { rate_per_sec: rate });
                    score = ((rate - self.rate_threshold) / (self.rate_threshold * 9.0))
                        .abs()
                        .min(1.0);
                }
            }
        }

        LayerResult { score, signals }
    }
}
