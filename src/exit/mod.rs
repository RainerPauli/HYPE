// src/exit/mod.rs
//! Exit-Engine: 3-Säulen-Strategie (structural, temporal, adaptive)

pub mod structural;
pub mod temporal;
pub mod adaptive;

pub use structural::StructuralExit;
pub use temporal::TemporalExit;
pub use adaptive::AdaptiveExit;

/// Exit-Entscheidungs-Resultat (aus exit.rs migriert)
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ExitReason {
    None,
    TakeProfit,
    StopLoss,
    InventoryDecay,
    GravityStop,
    CircuitBreaker,
}

#[derive(Debug, Clone, Copy)]
pub struct ExitDecision {
    pub should_exit: bool,
    pub exit_reason: ExitReason,
    pub adjusted_tp_bps: f64,
    pub adjusted_sl_bps: f64,
    pub decay_factor: f64,
}

impl Default for ExitDecision {
    fn default() -> Self {
        Self {
            should_exit: false,
            exit_reason: ExitReason::None,
            adjusted_tp_bps: 3.0,
            adjusted_sl_bps: 8.9,
            decay_factor: 1.0,
        }
    }
}

/// Exit-Engine kombiniert alle 3 Säulen mit Majority-Vote
pub struct ExitEngine {
    pub structural: StructuralExit,
    pub temporal: TemporalExit,
    pub adaptive: AdaptiveExit,
}

impl ExitEngine {
    pub fn new(
        structural: StructuralExit,
        temporal: TemporalExit,
        adaptive: AdaptiveExit,
    ) -> Self {
        Self { structural, temporal, adaptive }
    }

    /// 2-von-3 Prinzip: Exit wenn ≥2 Säulen feuern
    pub fn should_exit(
        &self,
        position_age_ms: u64,
        direction: i8,
        regime: &str,
        elasticity: f64,
        z_collapse: bool,
        thresholds: &crate::config::live_params::AssetThresholds,
    ) -> bool {
        let votes = [
            self.temporal.should_exit(position_age_ms, direction, regime, thresholds),
            self.structural.should_exit(elasticity, thresholds),
            self.adaptive.should_exit(z_collapse, thresholds),
        ].iter().filter(|&&x| x).count();
        
        votes >= 2
    }
}