/// Typed signals emitted by individual analysis layers.
///
/// Carried over from the uploaded module's `types.rs` essentially
/// unchanged — this is the vocabulary the six built-in layers and three
/// plugins already speak, and changing it would mean rewriting every
/// layer's `analyze` body instead of just bridging the snapshot shape.
#[derive(Debug, Clone, PartialEq)]
pub enum WarningSignal {
    // Book structure (Layer: extinction.rs / BookStructureLayer)
    AskLevelsLow {
        count: usize,
    },
    LadderGapsDetected {
        gap_ratio: f64,
    },
    SpreadWidening {
        spread_cents: i32,
    },
    TotalDepthLow {
        depth: f64,
    },

    // Ask extinction (Layer: extinction.rs / AskExtinctionLayer)
    AskExtinctionFlagged {
        top5_depth: f64,
        imbalance: f64,
    },

    // Replenishment (Layer: depletion.rs / ReplenishmentLayer)
    ReplenishmentFailure {
        level_price_cents: u32,
        elapsed_secs: f64,
    },
    HighReplenishFailureRate {
        failures: u32,
        window_secs: f64,
    },
    MakerWithdrawal,

    // Depletion rate (Layer: depletion.rs / DepletionRateLayer)
    AskDepletionAccelerating {
        rate_per_sec: f64,
    },

    // Mid velocity (Layer: velocity.rs / MidVelocityLayer + MomentumPlugin)
    MidAccelerating {
        velocity_per_sec: f64,
    },
    MidDecoupledFromUnderlying {
        excess_velocity: f64,
    },

    // BTC / ratio (Layer: btc.rs / BtcRatioLayer + VolatilityRegimePlugin)
    SurvivalScoreElevated {
        score: f64,
    },
    SurvivalScoreCritical {
        score: f64,
    },
    RecoveryProbabilityLow {
        prob: f64,
    },
    TimeCollapsing {
        secs_remaining: f64,
    },
    VolRegimeCalm {
        ratio: f64,
    },

    // Hard stops
    AsksFullyExhausted,
    SurvivalScoreInfinite,

    // Plugin / custom
    Custom {
        name: String,
        severity: SignalSeverity,
        detail: String,
    },
}

impl WarningSignal {
    pub fn severity(&self) -> SignalSeverity {
        match self {
            WarningSignal::AsksFullyExhausted => SignalSeverity::Critical,
            WarningSignal::SurvivalScoreInfinite => SignalSeverity::Critical,
            WarningSignal::SurvivalScoreCritical { .. } => SignalSeverity::Critical,
            WarningSignal::AskExtinctionFlagged { .. } => SignalSeverity::High,
            WarningSignal::MakerWithdrawal => SignalSeverity::High,
            WarningSignal::HighReplenishFailureRate { .. } => SignalSeverity::High,
            WarningSignal::MidAccelerating { .. } => SignalSeverity::High,
            WarningSignal::MidDecoupledFromUnderlying { .. } => SignalSeverity::High,
            WarningSignal::AskDepletionAccelerating { .. } => SignalSeverity::High,
            WarningSignal::RecoveryProbabilityLow { .. } => SignalSeverity::High,
            WarningSignal::SurvivalScoreElevated { .. } => SignalSeverity::Medium,
            WarningSignal::ReplenishmentFailure { .. } => SignalSeverity::Medium,
            WarningSignal::LadderGapsDetected { .. } => SignalSeverity::Medium,
            WarningSignal::VolRegimeCalm { .. } => SignalSeverity::Medium,
            WarningSignal::TimeCollapsing { .. } => SignalSeverity::Medium,
            WarningSignal::SpreadWidening { .. } => SignalSeverity::Low,
            WarningSignal::AskLevelsLow { .. } => SignalSeverity::Low,
            WarningSignal::TotalDepthLow { .. } => SignalSeverity::Low,
            WarningSignal::Custom { severity, .. } => *severity,
        }
    }

    pub fn weight(&self) -> u32 {
        match self.severity() {
            SignalSeverity::Low => 1,
            SignalSeverity::Medium => 2,
            SignalSeverity::High => 3,
            SignalSeverity::Critical => 10,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum SignalSeverity {
    Low,
    Medium,
    High,
    Critical,
}
