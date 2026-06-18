//! Structural and direct extinction detection on the ask side.
//!
//! Two layers, unchanged in logic from the uploaded module:
//! - [`BookStructureLayer`] — structural degradation (levels, gaps, spread)
//! - [`AskExtinctionLayer`] — direct extinction detection (depth + imbalance)
//!
//! Both are ported to consume [`SignalSnapshot`] instead of the original
//! module's own `MarketSnapshot`. The only behavioral adaptation is unit
//! handling: `SignalSnapshot::spread` is a probability-unit f64 (e.g.
//! 0.04), not integer cents, so `spread_cents_threshold` is compared
//! against `spread * 100.0` rather than an `Option<i32>` in cents.

use crate::signals::btc_state::BtcState;
use crate::signals::layer_trait::{Layer, LayerResult};
use crate::signals::snapshot::SignalSnapshot;
use crate::signals::warnings::WarningSignal;

// ── Book structure ───────────────────────────────────────────────────────────

/// Detects structural degradation of the ask-side book.
///
/// Fires on: few ask levels, gaps in the price ladder, spread widening,
/// total depth dropping.
pub struct BookStructureLayer {
    pub min_levels_threshold: usize,
    pub gap_ratio_threshold: f64,
    pub spread_cents_threshold: i32,
    pub depth_threshold: f64,
}

impl Default for BookStructureLayer {
    fn default() -> Self {
        Self {
            min_levels_threshold: 3,
            gap_ratio_threshold: 0.40,
            spread_cents_threshold: 6,
            depth_threshold: 20.0,
        }
    }
}

impl Layer for BookStructureLayer {
    fn name(&self) -> &'static str {
        "book_structure"
    }

    fn analyze(&mut self, snap: &SignalSnapshot, _btc: &BtcState) -> LayerResult {
        let mut signals = Vec::new();
        let mut score = 0.0_f64;

        if snap.ask_level_count == 0 {
            signals.push(WarningSignal::AsksFullyExhausted);
            return LayerResult {
                score: 1.0,
                signals,
            };
        }

        if snap.ask_level_count < self.min_levels_threshold {
            signals.push(WarningSignal::AskLevelsLow {
                count: snap.ask_level_count,
            });
            score += 0.30 * (1.0 - snap.ask_level_count as f64 / self.min_levels_threshold as f64);
        }

        if snap.ask_gap_ratio > self.gap_ratio_threshold {
            signals.push(WarningSignal::LadderGapsDetected {
                gap_ratio: snap.ask_gap_ratio,
            });
            score += 0.30
                * ((snap.ask_gap_ratio - self.gap_ratio_threshold)
                    / (1.0 - self.gap_ratio_threshold))
                    .min(1.0);
        }

        // SignalSnapshot::spread is in probability units (e.g. 0.04), so we
        // convert to cents here to compare against the cents-based threshold
        // rather than changing the threshold's unit and surprising callers
        // who tuned it expecting cents.
        let spread_cents = (snap.spread * 100.0).round() as i32;
        if snap.best_bid > 0.0 && snap.best_ask > 0.0 && spread_cents > self.spread_cents_threshold
        {
            signals.push(WarningSignal::SpreadWidening { spread_cents });
            score += 0.20
                * ((spread_cents - self.spread_cents_threshold) as f64
                    / self.spread_cents_threshold as f64)
                    .min(1.0);
        }

        if snap.ask_depth < self.depth_threshold {
            signals.push(WarningSignal::TotalDepthLow {
                depth: snap.ask_depth,
            });
            score += 0.20 * (1.0 - snap.ask_depth / self.depth_threshold).max(0.0);
        }

        LayerResult {
            score: score.min(1.0),
            signals,
        }
    }
}

// ── Ask extinction ──────────────────────────────────────────────────────────

/// Direct extinction detector.
///
/// Fires when top-5 ask depth is critically low AND imbalance is extreme.
/// `SignalSnapshot` doesn't carry a pre-computed `ask_extinction` boolean
/// (unlike the integrated pipeline's own `state::MarketSnapshot`), so this
/// layer recomputes the same condition from `top5_ask_depth` and
/// `imbalance` directly — keeping the contract self-contained rather than
/// requiring the adapter to pre-decide a threshold the layer itself owns.
///
/// IMPORTANT UNIT NOTE: the uploaded layer code was written against an
/// `imbalance` defined as `bid_depth / (bid_depth + ask_depth)`, range
/// [0, 1], with a 0.95 threshold. `SignalSnapshot::imbalance` is defined
/// per the adapter contract as `(bid_depth - ask_depth) / (bid_depth +
/// ask_depth)`, range [-1, 1] — a deliberate, specified part of the
/// contract, not a change made here. Only the *threshold constant* below
/// is rescaled to match ([0,1] 0.95 -> [-1,1] ~0.90); the layer's control
/// flow and scoring formula are unchanged from the original.
pub struct AskExtinctionLayer {
    pub recovery_prob_threshold: f64,
    pub depth_threshold: f64,
    pub imbalance_threshold: f64,
}

impl Default for AskExtinctionLayer {
    fn default() -> Self {
        Self {
            recovery_prob_threshold: 0.10,
            depth_threshold: 25.0,
            // SignalSnapshot::imbalance ranges [-1, 1] (bid-heavy positive),
            // unlike the integrated pipeline's [0, 1] imbalance — 0.90 here
            // is the equivalent of "0.95 on a [0,1] scale" rescaled to [-1,1].
            imbalance_threshold: 0.90,
        }
    }
}

impl AskExtinctionLayer {
    fn ask_extinction(&self, snap: &SignalSnapshot) -> bool {
        snap.top5_ask_depth < self.depth_threshold && snap.imbalance > self.imbalance_threshold
    }
}

impl Layer for AskExtinctionLayer {
    fn name(&self) -> &'static str {
        "ask_extinction"
    }

    fn analyze(&mut self, snap: &SignalSnapshot, btc: &BtcState) -> LayerResult {
        let mut signals = Vec::new();
        let recovery = btc.recovery_probability();
        let extinct = self.ask_extinction(snap);

        if extinct {
            signals.push(WarningSignal::AskExtinctionFlagged {
                top5_depth: snap.top5_ask_depth,
                imbalance: snap.imbalance,
            });

            if recovery < self.recovery_prob_threshold {
                signals.push(WarningSignal::RecoveryProbabilityLow { prob: recovery });
            }
        }

        // Score: combine extinction flag with recovery probability
        let extinction_base = if extinct { 0.7 } else { 0.0 };
        let recovery_penalty = (1.0 - recovery).max(0.0) * 0.3;
        let score = (extinction_base + recovery_penalty * snap.imbalance.max(0.0)).min(1.0);

        LayerResult { score, signals }
    }
}
