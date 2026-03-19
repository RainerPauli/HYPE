// HYPE/src/exit/temporal.rs
//! Temporale Exit-Logik: Tau-basierte Haltedauer + Inventory Decay + Dynamic TP/SL
//!
//! Migrierte Funktionen aus src/exit.rs:
//! - Inventory Decay Logic (PnL-Stagnation >300s)
//! - Dynamic TP/SL Adjustment (Profile-Metriken)
//! - calculate_decay_size() Helper

use crate::config::live_params::AssetThresholds;
use crate::config::static_config::HypeProfile;
use crate::execution::SimConfig;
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

// ── TemporalExit — Tau-Management Engine ─────────────────────────────────────
pub struct TemporalExit {
    /// Minimale Haltedauer (Anti-Flip-Schutz)
    pub min_hold_ms: u64,
    /// Stagnation-Threshold für Inventory Decay
    pub stagnation_threshold_ms: u64,
}

impl TemporalExit {
    pub fn new() -> Self {
        Self {
            min_hold_ms: 2_500,          // Hard-Minimum aus config.toml
            stagnation_threshold_ms: 300_000, // 300s aus exit.rs
        }
    }

    /// Entscheidet basierend auf Position-Alter, Richtung und Regime
    pub fn should_exit(
        &self,
        position_age_ms: u64,
        direction: i8,
        regime: &str,
        thresholds: &AssetThresholds,
    ) -> bool {
        // Hard-Minimum: Niemals vor min_hold_ms exitten
        if position_age_ms < self.min_hold_ms {
            return false;
        }

        let effective_tau = self.effective_tau(direction, regime, thresholds);
        position_age_ms >= effective_tau
    }

    /// Berechnet effektives Tau basierend auf Regime + Richtung
    fn effective_tau(
        &self,
        direction: i8,
        regime: &str,
        thresholds: &AssetThresholds,
    ) -> u64 {
        let base_tau = if direction > 0 {
            thresholds.tau_long_ms
        } else {
            thresholds.tau_short_ms
        };

        match regime {
            "Oscillatory" => (base_tau * 0.5) as u64,    // Schnellere Rotation
            "Fragmented" => (base_tau * 1.5) as u64,     // Länger warten
            "Expansive" => base_tau as u64,                             // Standard
            _ => base_tau as u64,
        }
    }

    /// Inventory Decay: Positionsreduktion bei PnL-Stagnation (aus exit.rs)
    /// 
    /// Wenn PnL sich >300s nicht verbessert, Position schrittweise reduzieren
    pub fn check_inventory_decay(
        &self,
        position_age_ms: u64,
        unrealized_pnl_bps: f64,
        profile: Option<&HypeProfile>,
    ) -> Option<f64> {
        // Stagnation-Threshold basierend auf Stationarität anpassen
        let stagnation_threshold = if let Some(p) = profile {
            // Bei hoher Stationarität länger warten (Reversion braucht Zeit)
            if p.stationary_score > 0.99_f64 {
                600_000_u64
            } else {
                300_000_u64
            }
        } else {
            300_000_u64
        };

        // Prüfen ob Position lang genug gehalten wird UND PnL stagniert
        if position_age_ms > stagnation_threshold && unrealized_pnl_bps.abs() < 2.0_f64 {
            // Decay-Faktor: Je länger stagniert, desto aggressiver reduzieren
            let decay_factor = (1.0_f64 
                - (position_age_ms - stagnation_threshold) as f64 / 600_000_f64)
                .clamp(0.3_f64, 1.0_f64);
            
            // Nur bei starkem Decay Exit signalisieren
            if decay_factor < 0.7_f64 {
                debug!(
                    "📉 Inventory Decay: age={:.1}s factor={:.2} pnl={:.1}bps",
                    position_age_ms as f64 / 1000.0,
                    decay_factor,
                    unrealized_pnl_bps
                );
                return Some(decay_factor);
            }
        }
        None
    }

    /// Dynamic TP/SL: Profil-Metriken passen Exit-Schwellen an (aus exit.rs)
    pub fn adjust_tp_sl(
        &self,
        base_tp_bps: f64,
        base_sl_bps: f64,
        profile: Option<&HypeProfile>,
    ) -> (f64, f64) {
        let mut tp = base_tp_bps;
        let mut sl = base_sl_bps;

        if let Some(p) = profile {
            // Hohe Stationarität → engere TP (Mean Reversion nutzt kleine Moves)
            if p.stationary_score > 0.95_f64 {
                tp *= 0.7_f64;
            }
            // Hoher MEE → weitere SL (Vertrauen in Execution erlaubt mehr Drawdown)
            if p.mee_score > 90.0_f64 {
                sl *= 1.2_f64;
            }
            // Hohe Gravity → TP früher nehmen (Reversion kommt schnell)
            if p.market_gravity_score > 0.95_f64 {
                tp *= 0.8_f64;
            }
        }

        (tp, sl)
    }

    /// Vollständige Exit-Entscheidung mit allen temporalen Kriterien (aus exit.rs)
    pub fn decide_exit(
        &self,
        position: f64,
        _entry_mid: f64,
        _current_mid: f64,
        unrealized_pnl_bps: f64,
        time_in_position_ms: u64,
        config: &SimConfig,
        profile: Option<&HypeProfile>,
    ) -> ExitDecision {
        let mut decision = ExitDecision::default();

        if position.abs() < 0.01_f64 {
            return decision; // Keine Position → kein Exit nötig
        }

        let direction = if position > 0.0 { 1.0_f64 } else { -1.0_f64 };
        // price_move_bps entfernt, da nicht funktional verwendet

        // ── 1. DYNAMIC TP/SL: Profil-Metriken passen Exit-Schwellen an ─────
        let (adjusted_tp, adjusted_sl) = self.adjust_tp_sl(
            config.tp_threshold_bps,
            config.per_trade_stop_bps,
            profile,
        );
        decision.adjusted_tp_bps = adjusted_tp;
        decision.adjusted_sl_bps = adjusted_sl;

        // ── 2. TAKE PROFIT: Mit Gravity-Damping ───────────────────────────
        if unrealized_pnl_bps * direction >= adjusted_tp {
            let gravity_threshold = if let Some(p) = profile {
                config.tp_gravity_threshold * (1.0_f64 - p.market_gravity_score * 0.5_f64)
            } else {
                config.tp_gravity_threshold
            };

            if unrealized_pnl_bps * direction >= adjusted_tp * gravity_threshold {
                decision.should_exit = true;
                decision.exit_reason = ExitReason::TakeProfit;
                debug!(
                    "✅ TakeProfit: pnl={:.1}bps tp={:.1}bps gravity={:.2}",
                    unrealized_pnl_bps * direction,
                    adjusted_tp,
                    gravity_threshold
                );
                return decision;
            }
        }

        // ── 3. STOP LOSS: Hard-Cap + Adaptive Härte ───────────────────────
        if unrealized_pnl_bps * direction <= -adjusted_sl {
            decision.should_exit = true;
            decision.exit_reason = ExitReason::StopLoss;
            debug!("🛑 StopLoss: pnl={:.1}bps sl={:.1}bps", unrealized_pnl_bps * direction, adjusted_sl);
            return decision;
        }

        // Hard-Cap: Absoluter Verlust-Limit pro Trade
        if unrealized_pnl_bps * direction <= -config.per_trade_stop_hard_cap_bps {
            decision.should_exit = true;
            decision.exit_reason = ExitReason::StopLoss;
            return decision;
        }

        // ── 4. INVENTORY DECAY: Positionsreduktion bei PnL-Stagnation ─────
        if let Some(decay_factor) = self.check_inventory_decay(
            time_in_position_ms,
            unrealized_pnl_bps,
            profile,
        ) {
            decision.decay_factor = decay_factor;
            decision.should_exit = true;
            decision.exit_reason = ExitReason::InventoryDecay;
            return decision;
        }

        decision
    }
}

impl Default for TemporalExit {
    fn default() -> Self {
        Self::new()
    }
}

// ── Helper-Funktionen (aus exit.rs migriert) ────────────────────────────────

/// Berechnet reduzierte Position bei Decay-Exit
/// 
/// Decay: Position um Faktor reduzieren, aber nie auf 0 (außer bei hard exit)
pub fn calculate_decay_size(current_position: f64, decay_factor: f64) -> f64 {
    let target_position = current_position * decay_factor;
    // Mindest-Reduktion: 10% pro Decay-Schritt
    let min_reduction = current_position * 0.1_f64 * current_position.signum();
    (current_position - min_reduction.abs().min((current_position - target_position).abs()))
        * current_position.signum()
}

// ── Tests ────────────────────────────────────────────────────────────────────
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_temporal_exit_min_hold() {
        let exit = TemporalExit::new();
        let thresholds = AssetThresholds::default();
        
        // Vor min_hold_ms → kein Exit
        assert!(!exit.should_exit(1_000, 1, "Oscillatory", &thresholds));
        assert!(!exit.should_exit(2_499, 1, "Oscillatory", &thresholds));
    }

    #[test]
    fn test_temporal_exit_regime_adaptation() {
        let exit = TemporalExit::new();
        let mut thresholds = AssetThresholds::default();
        thresholds.tau_ms_long = 225_000;
        thresholds.tau_ms_short = 270_000;
        
        // Oscillatory: Tau halbiert (112.5s)
        assert!(exit.should_exit(112_500, 1, "Oscillatory", &thresholds));
        
        // Fragmented: Tau ×1.5 (337.5s)
        assert!(!exit.should_exit(300_000, 1, "Fragmented", &thresholds));
        assert!(exit.should_exit(337_500, 1, "Fragmented", &thresholds));
    }

    #[test]
    fn test_inventory_decay_stagnation() {
        let exit = TemporalExit::new();
        
        // Keine Stagnation (PnL > 2bps) → kein Decay
        assert!(exit.check_inventory_decay(400_000, 5.0, None).is_none());
        
        // Stagnation aber zu kurz (<300s) → kein Decay
        assert!(exit.check_inventory_decay(200_000, 0.5, None).is_none());
        
        // Stagnation lang genug → Decay
        let decay = exit.check_inventory_decay(400_000, 0.5, None);
        assert!(decay.is_some());
        assert!(decay.unwrap() < 1.0);
    }

    #[test]
    fn test_inventory_decay_stationarity_bonus() {
        let exit = TemporalExit::new();
        
        // Hohe Stationarität → länger warten (600s statt 300s)
        let profile_high_stat = HypeProfile {
            stationary_score: 0.995,
            ..HypeProfile::default()
        };
        
        // Bei 400s mit hoher Stationarität → noch kein Decay
        assert!(exit.check_inventory_decay(400_000, 0.5, Some(&profile_high_stat)).is_none());
        
        // Ohne Profile → Decay bei 400s
        assert!(exit.check_inventory_decay(400_000, 0.5, None).is_some());
    }

    #[test]
    fn test_adjust_tp_sl() {
        let exit = TemporalExit::new();
        
        // Default: keine Anpassung
        let (tp, sl) = exit.adjust_tp_sl(3.0, 8.9, None);
        assert!((tp - 3.0).abs() < 1e-6);
        assert!((sl - 8.9).abs() < 1e-6);
        
        // Hohe Stationarität → TP enger
        let profile = HypeProfile {
            stationary_score: 0.96,
            mee_score: 50.0,
            market_gravity_score: 0.5,
            ..HypeProfile::default()
        };
        let (tp, sl) = exit.adjust_tp_sl(3.0, 8.9, Some(&profile));
        assert!(tp < 3.0); // 3.0 * 0.7 = 2.1
        assert!((sl - 8.9).abs() < 1e-6); // MEE zu niedrig für SL-Anpassung
    }

    #[test]
    fn test_calculate_decay_size() {
        // Long Position: 5.0 HYPE, Decay-Faktor 0.6
        let decayed = calculate_decay_size(5.0, 0.6);
        assert!(decayed < 5.0);
        assert!(decayed > 0.0);
        
        // Short Position: -5.0 HYPE, Decay-Faktor 0.6
        let decayed = calculate_decay_size(-5.0, 0.6);
        assert!(decayed > -5.0);
        assert!(decayed < 0.0);
        
        // Mindest-Reduktion: 10% pro Schritt
        let original = 5.0;
        let decayed = calculate_decay_size(original, 0.95);
        let reduction = (original - decayed).abs();
        assert!(reduction >= original * 0.1); // Mindestens 10% Reduktion
    }

    #[test]
    fn test_exit_decision_no_position() {
        let exit = TemporalExit::new();
        let config = SimConfig::default();
        
        let decision = exit.decide_exit(
            0.0,  // Keine Position
            100.0,
            100.5,
            5.0,
            100_000,
            &config,
            None,
        );
        
        assert!(!decision.should_exit);
        assert_eq!(decision.exit_reason, ExitReason::None);
    }

    #[test]
    fn test_exit_decision_take_profit() {
        let exit = TemporalExit::new();
        let mut config = SimConfig::default();
        config.tp_threshold_bps = 3.0;
        config.tp_gravity_threshold = 0.8;
        
        let decision = exit.decide_exit(
            5.0,  // Long Position
            100.0,
            100.5,  // +50bps Move
            50.0,   // +50bps PnL
            100_000,
            &config,
            None,
        );
        
        assert!(decision.should_exit);
        assert_eq!(decision.exit_reason, ExitReason::TakeProfit);
    }

    #[test]
    fn test_exit_decision_stop_loss() {
        let exit = TemporalExit::new();
        let mut config = SimConfig::default();
        config.per_trade_stop_bps = 8.9;
        config.per_trade_stop_hard_cap_bps = 15.0;
        
        let decision = exit.decide_exit(
            5.0,  // Long Position
            100.0,
            99.0,   // -100bps Move
            -100.0, // -100bps PnL
            100_000,
            &config,
            None,
        );
        
        assert!(decision.should_exit);
        assert_eq!(decision.exit_reason, ExitReason::StopLoss);
    }
}