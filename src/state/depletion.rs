use std::collections::VecDeque;

/// One historical (time, depth) observation.
#[derive(Debug, Clone, Copy)]
struct Observation {
    timestamp_ms: i64,
    depth: f64,
}

/// Tracks top-of-book depth over a rolling time window and derives the
/// rate of depletion (or growth).
///
/// This exists because a single snapshot can't distinguish "ask depth is
/// low but stable" from "ask depth is collapsing right now" — and the
/// collapse-in-progress case is the earlier, more actionable signal. We
/// key observations by timestamp rather than assuming one-per-second
/// polling, since real feeds deliver bursts and gaps, not a metronome.
#[derive(Debug, Clone)]
pub struct DepletionTracker {
    history: VecDeque<Observation>,
    window_ms: i64,
}

impl DepletionTracker {
    /// `window_ms` controls how far back the rate calculation looks.
    /// Shorter windows (e.g. 5_000) react faster but are noisier; longer
    /// windows (e.g. 30_000) smooth noise but lag real collapses. 10–15s
    /// is a reasonable starting point for the kind of fast Polymarket
    /// crypto-strike markets this module was built for.
    pub fn new(window_ms: i64) -> Self {
        DepletionTracker {
            history: VecDeque::new(),
            window_ms,
        }
    }

    /// Records a new depth observation and evicts anything older than the
    /// configured window.
    pub fn record(&mut self, timestamp_ms: i64, depth: f64) {
        self.history.push_back(Observation {
            timestamp_ms,
            depth,
        });
        let cutoff = timestamp_ms - self.window_ms;
        while let Some(front) = self.history.front() {
            if front.timestamp_ms < cutoff {
                self.history.pop_front();
            } else {
                break;
            }
        }
    }

    /// Depth change per second over the tracked window: negative means
    /// depth is being eaten away (depleting), positive means it's being
    /// rebuilt. Returns `None` until at least two observations spanning a
    /// non-zero time delta exist.
    pub fn depletion_rate_per_sec(&self) -> Option<f64> {
        let oldest = self.history.front()?;
        let newest = self.history.back()?;
        let dt_secs = (newest.timestamp_ms - oldest.timestamp_ms) as f64 / 1000.0;
        if dt_secs <= 0.0 {
            return None;
        }
        Some((oldest.depth - newest.depth) / dt_secs)
    }

    /// Convenience: true when depth is dropping fast enough that, at the
    /// current rate, it would hit zero within `within_secs`. This is the
    /// "early warning" signal — it fires before the book is actually empty.
    pub fn projected_to_exhaust_within(&self, within_secs: f64) -> bool {
        let Some(rate) = self.depletion_rate_per_sec() else {
            return false;
        };
        let Some(current) = self.history.back().map(|o| o.depth) else {
            return false;
        };
        if rate <= 0.0 {
            return false; // flat or growing, not depleting
        }
        current / rate <= within_secs
    }

    pub fn oldest_depth(&self) -> Option<f64> {
        self.history.front().map(|o| o.depth)
    }

    pub fn newest_depth(&self) -> Option<f64> {
        self.history.back().map(|o| o.depth)
    }

    pub fn sample_count(&self) -> usize {
        self.history.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn depletion_rate_is_positive_when_depth_shrinks() {
        let mut tracker = DepletionTracker::new(10_000);
        tracker.record(0, 1200.0);
        tracker.record(1_000, 900.0);
        tracker.record(2_000, 650.0);
        // (1200 - 650) / 2.0s = 275/s of depletion
        let rate = tracker.depletion_rate_per_sec().unwrap();
        assert!((rate - 275.0).abs() < 1e-9);
    }

    #[test]
    fn old_observations_outside_window_are_evicted() {
        let mut tracker = DepletionTracker::new(2_000);
        tracker.record(0, 1000.0);
        tracker.record(1_000, 800.0);
        tracker.record(5_000, 100.0); // evicts t=0 and t=1000 (cutoff = 3000)
        assert_eq!(tracker.sample_count(), 1);
        assert!(tracker.depletion_rate_per_sec().is_none()); // only one sample left
    }

    #[test]
    fn growing_depth_yields_negative_rate() {
        let mut tracker = DepletionTracker::new(10_000);
        tracker.record(0, 100.0);
        tracker.record(1_000, 300.0);
        let rate = tracker.depletion_rate_per_sec().unwrap();
        assert!(rate < 0.0);
    }

    #[test]
    fn projected_exhaustion_fires_before_depth_hits_zero() {
        let mut tracker = DepletionTracker::new(10_000);
        tracker.record(0, 1000.0);
        tracker.record(1_000, 500.0); // depleting at 500/s, current=500 -> 1s to zero
        assert!(tracker.projected_to_exhaust_within(2.0));
        assert!(!tracker.projected_to_exhaust_within(0.5));
    }

    #[test]
    fn flat_depth_never_projects_exhaustion() {
        let mut tracker = DepletionTracker::new(10_000);
        tracker.record(0, 500.0);
        tracker.record(1_000, 500.0);
        assert!(!tracker.projected_to_exhaust_within(9999.0));
    }
}
