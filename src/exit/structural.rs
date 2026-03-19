// HYPE/src/exit/structural.rs
//! Strukturelle Exit-Logik: Orderbook-Elasticity + Gravity Stop
//!
//! Migrierte Funktionen aus src/exit.rs:
//! - Elasticity-Monitoring (Spannung abgebaut → Exit)
//! - Gravity Stop Check (Mean-Reversion gegen Position → Exit)

use crate::config::live_params::AssetThresholds;
use tracing::debug;

// ── ExitReason — Grund für Exit-Entscheidung (aus exit.rs migriert) ─────────
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ExitReason {
    None,
    TakeProfit,
    StopLoss,
    InventoryDecay,
    GravityStop,
    CircuitBreaker,
}

impl Default for ExitReason {
    fn default() -> Self {
        ExitReason::None
    }
}

// ── ExitDecision — Ergebnis einer Exit-Entscheidung (aus exit.rs migriert) ───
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

// ── StructuralExit — Elasticity + Gravity Engine ─────────────────────────────
pub struct StructuralExit {
    /// Elasticity-Threshold: Unter diesem Wert ist Spannung abgebaut
    pub elasticity_threshold: f64,
    /// Gravity Stop Threshold: MRP gegen Position unter diesem Wert → Exit
    pub gravity_mrp_threshold: f64,
}

impl StructuralExit {
    pub fn new() -> Self {
        Self {
            elasticity_threshold: 0.30,      // Aus config.toml [exit]
            gravity_mrp_threshold: -0.30,    // Aus exit.rs (mrp < -0.3)
        }
    }

    /// Elasticity-basierter Exit: Wenn Orderbook-Spannung abgebaut ist
    pub fn should_exit(&self, elasticity: f64, _thresholds: &AssetThresholds) -> bool {
        // Niedrige Elasticity = Orderbook "steif" = keine weitere Bewegung erwartet
        elasticity < self.elasticity_threshold
    }

    /// Gravity Stop: Wenn Markt gegen Position "zieht" (aus exit.rs migriert)
    /// 
    /// Mean-Reversion-Pressure (MRP) ist ein Signal aus HypeProfile, das anzeigt,
    /// ob der Markt zur Mitte zurückkehrt. Wenn MRP stark gegen die Position
    /// gerichtet ist UND wir im Verlust sind → früher Exit um größeren Verlust
    /// zu vermeiden.
    /// 
    /// # Arguments
    /// * `mean_reversion_pressure` - MRP-Score aus HypeProfile (-1.0 bis +1.0)
    /// * `direction` - Positionsrichtung (+1.0 = Long, -1.0 = Short)
    /// * `unrealized_pnl_bps` - Unrealisierter PnL in Basispunkten
    /// 
    /// # Returns
    /// `true` wenn Gravity Stop feuern sollte
    pub fn check_gravity_stop(
        &self,
        mean_reversion_pressure: f64,
        direction: f64,
        unrealized_pnl_bps: f64,
    ) -> bool {
        // MRP mit Positionsrichtung multiplizieren:
        // +1.0 = MRP unterstützt Position (mit dem Trend)
        // -1.0 = MRP gegen Position (Mean-Reversion zieht gegen uns)
        let mrp_aligned = mean_reversion_pressure * direction;
        
        // Gravity Stop feuert wenn:
        // 1. MRP stark gegen Position (< -0.3)
        // 2. Wir im Verlust sind (unrealized_pnl_bps < 0)
        let should_stop = mrp_aligned < self.gravity_mrp_threshold 
            && unrealized_pnl_bps < 0.0_f64;

        if should_stop {
            debug!(
                "🛑 GravityStop: mrp={:.3} dir={:.0} pnl={:.1}bps",
                mean_reversion_pressure,
                direction,
                unrealized_pnl_bps
            );
        }

        should_stop
    }

    /// Vollständige strukturelle Exit-Entscheidung kombiniert Elasticity + Gravity
    pub fn decide_structural_exit(
        &self,
        elasticity: f64,
        mean_reversion_pressure: f64,
        position: f64,
        unrealized_pnl_bps: f64,
        thresholds: &AssetThresholds,
    ) -> ExitDecision {
        let mut decision = ExitDecision::default();

        // Keine Position → kein Exit nötig
        if position.abs() < 0.01_f64 {
            return decision;
        }

        let direction = if position > 0.0 { 1.0_f64 } else { -1.0_f64 };

        // ── 1. ELASTICITY CHECK: Spannung abgebaut? ─────────────────────────
        if self.should_exit(elasticity, thresholds) {
            decision.should_exit = true;
            decision.exit_reason = ExitReason::None; // Strukturell, nicht Notfall
            debug!(
                "📉 StructuralExit: elasticity={:.3} < threshold={:.3}",
                elasticity,
                self.elasticity_threshold
            );
            return decision;
        }

        // ── 2. GRAVITY STOP: Markt zieht gegen Position? ───────────────────
        if self.check_gravity_stop(mean_reversion_pressure, direction, unrealized_pnl_bps) {
            decision.should_exit = true;
            decision.exit_reason = ExitReason::GravityStop;
            return decision;
        }

        decision
    }
}

impl Default for StructuralExit {
    fn default() -> Self {
        Self::new()
    }
}

// ── Tests ────────────────────────────────────────────────────────────────────
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_elasticity_threshold() {
        let exit = StructuralExit::new();
        let thresholds = AssetThresholds::default();
        
        // Hohe Elasticity → Spannung vorhanden → kein Exit
        assert!(!exit.should_exit(0.45, &thresholds));
        
        // Niedrige Elasticity → Spannung abgebaut → Exit
        assert!(exit.should_exit(0.25, &thresholds));
        
        // Am Threshold → kein Exit (strikt kleiner)
        assert!(!exit.should_exit(0.30, &thresholds));
    }

    #[test]
    fn test_gravity_stop_long_position() {
        let exit = StructuralExit::new();
        
        // Long Position, MRP gegen Position (-0.5), im Verlust → Gravity Stop
        assert!(exit.check_gravity_stop(-0.5, 1.0, -5.0));
        
        // Long Position, MRP gegen Position (-0.5), im Gewinn → KEIN Gravity Stop
        assert!(!exit.check_gravity_stop(-0.5, 1.0, 5.0));
        
        // Long Position, MRP mit Position (+0.5), im Verlust → KEIN Gravity Stop
        assert!(!exit.check_gravity_stop(0.5, 1.0, -5.0));
        
        // Long Position, MRP schwach gegen Position (-0.2), im Verlust → KEIN Gravity Stop
        assert!(!exit.check_gravity_stop(-0.2, 1.0, -5.0));
    }

    #[test]
    fn test_gravity_stop_short_position() {
        let exit = StructuralExit::new();
        
        // Short Position, MRP gegen Position (+0.5 weil direction=-1), im Verlust → Gravity Stop
        assert!(exit.check_gravity_stop(0.5, -1.0, -5.0));
        
        // Short Position, MRP mit Position (-0.5), im Verlust → KEIN Gravity Stop
        assert!(!exit.check_gravity_stop(-0.5, -1.0, -5.0));
    }

    #[test]
    fn test_gravity_stop_threshold_boundary() {
        let exit = StructuralExit::new();
        
        // Genau am Threshold (-0.3) → KEIN Stop (strikt kleiner)
        assert!(!exit.check_gravity_stop(-0.3, 1.0, -5.0));
        
        // Knapp unter Threshold (-0.31) → Stop
        assert!(exit.check_gravity_stop(-0.31, 1.0, -5.0));
    }

    #[test]
    fn test_decide_structural_exit_no_position() {
        let exit = StructuralExit::new();
        let thresholds = AssetThresholds::default();
        
        let decision = exit.decide_structural_exit(
            0.5,   // elasticity
            0.0,   // mrp
            0.0,   // keine Position
            -5.0,  // pnl
            &thresholds,
        );
        
        assert!(!decision.should_exit);
        assert_eq!(decision.exit_reason, ExitReason::None);
    }

    #[test]
    fn test_decide_structural_exit_elasticity() {
        let exit = StructuralExit::new();
        let thresholds = AssetThresholds::default();
        
        let decision = exit.decide_structural_exit(
            0.2,   // niedrige elasticity → Exit
            0.0,   // mrp
            5.0,   // Long Position
            10.0,  // pnl
            &thresholds,
        );
        
        assert!(decision.should_exit);
        assert_eq!(decision.exit_reason, ExitReason::None); // Strukturell, nicht Gravity
    }

    #[test]
    fn test_decide_structural_exit_gravity() {
        let exit = StructuralExit::new();
        let thresholds = AssetThresholds::default();
        
        let decision = exit.decide_structural_exit(
            0.5,   // hohe elasticity → kein Elasticity-Exit
            -0.5,  // MRP gegen Position
            5.0,   // Long Position
            -5.0,  // im Verlust
            &thresholds,
        );
        
        assert!(decision.should_exit);
        assert_eq!(decision.exit_reason, ExitReason::GravityStop);
    }

    #[test]
    fn test_decide_structural_exit_no_trigger() {
        let exit = StructuralExit::new();
        let thresholds = AssetThresholds::default();
        
        let decision = exit.decide_structural_exit(
            0.5,   // hohe elasticity
            0.2,   // MRP mit Position
            5.0,   // Long Position
            5.0,   // im Gewinn
            &thresholds,
        );
        
        assert!(!decision.should_exit);
        assert_eq!(decision.exit_reason, ExitReason::None);
    }
}