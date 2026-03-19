// HYPE/src/signals/confirmation.rs
//! Confirmation-Signale — Fehl-Trades vermeiden
//!
//! 3 Bestätigungen vor Entry:
//! 1. Maker-Feasibility (Fill-Wahrscheinlichkeit > X%)
//! 2. Slippage-Check (erwartete Slippage < Y bps)
//! 3. Ghost-Direction-Filter (neutral = Edge, bid/ask = toxisch)

use crate::execution::{offset_calculator, slippage_estimator};

/// Konfiguration für Confirmation-Signale (HYPE-spezifisch)
#[derive(Debug, Clone, Copy)]
pub struct ConfirmationConfig {
    pub min_fill_prob: f64,           // Mindest-Fill-Wahrscheinlichkeit
    pub max_slippage_bps: f64,        // Maximale akzeptable Slippage
    pub ghost_direction_gate: bool,   // Ghost-Direction-Filter aktivieren
    pub ghost_neutral_only: bool,     // Nur neutral允许 Entry (H3-Probe)
    pub adv_sel_hard_cap: f64,        // Adverse Selection Hard Cap (bps)
}

impl Default for ConfirmationConfig {
    fn default() -> Self {
        Self {
            min_fill_prob: 0.30,          // 30% Mindest-Fill-Chance
            max_slippage_bps: 3.0,        // 3 bps maximale Slippage
            ghost_direction_gate: true,   // H3-Probe: Ghost-Direction ist kritisch
            ghost_neutral_only: true,     // H3: nur neutral hat Edge (+0.87 bis +1.80 bps)
            adv_sel_hard_cap: 3.0,        // >3 bps → kein Quote
        }
    }
}

/// Ghost-Direction Enum (konsistent mit book_integrity.rs)
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GhostDirection {
    Bid,    // Bid-Liquidität verschwindet → Aufwärtsdruck (aber toxisch für MM)
    Ask,    // Ask-Liquidität verschwindet → Abwärtsdruck (aber toxisch für MM)
    Neutral, // Symmetrisch → MM-Edge vorhanden (H3-Probe: +0.87 bis +1.80 bps)
}

impl Default for GhostDirection {
    fn default() -> Self {
        GhostDirection::Neutral
    }
}

impl GhostDirection {
    pub fn from_str(s: &str) -> Self {
        match s.to_lowercase().as_str() {
            "bid" => GhostDirection::Bid,
            "ask" => GhostDirection::Ask,
            _ => GhostDirection::Neutral,
        }
    }

    pub fn as_str(&self) -> &'static str {
        match self {
            GhostDirection::Bid => "bid",
            GhostDirection::Ask => "ask",
            GhostDirection::Neutral => "neutral",
        }
    }
}

/// Confirmation-Checks — 3 Bestätigungen vor Entry
#[derive(Debug, Clone, Copy, Default)]
pub struct ConfirmationChecks {
    pub maker_feasible: bool,
    pub slippage_acceptable: bool,
    pub ghost_direction_ok: bool,
    pub adv_sel_ok: bool,
    pub all_confirmed: bool,
    pub fill_prob_estimate: f64,
    pub slippage_estimate_bps: f64,
}

impl ConfirmationChecks {
    /// Berechnet Confirmation-Checks aus Live-Daten
    pub fn compute(
        ghost_direction: GhostDirection,
        fill_prob_estimate: f64,
        slippage_estimate: &slippage_estimator::SlippageEstimator,
        filtered_adv_sel_bps: f64,
        _offset_params: &offset_calculator::OffsetParams,
        config: &ConfirmationConfig,
    ) -> Self {
        // 1. Maker-Feasibility
        let maker_feasible = fill_prob_estimate >= config.min_fill_prob;

        // 2. Slippage-Check
        let slippage_estimate_bps = slippage_estimate.estimate_slippage_bps();
        let slippage_acceptable = slippage_estimate_bps <= config.max_slippage_bps;

        // 3. Ghost-Direction-Filter (H3-Probe: CRITICAL)
        let ghost_direction_ok = if config.ghost_direction_gate {
            if config.ghost_neutral_only {
                ghost_direction == GhostDirection::Neutral
            } else {
                // Bid/Ask允许但defensiv
                true
            }
        } else {
            true
        };

        // 4. Adverse Selection Hard Cap
        let adv_sel_ok = filtered_adv_sel_bps <= config.adv_sel_hard_cap;

        // Alle bestätigt → Entry erlaubt
        let all_confirmed = maker_feasible 
            && slippage_acceptable 
            && ghost_direction_ok 
            && adv_sel_ok;

        Self {
            maker_feasible,
            slippage_acceptable,
            ghost_direction_ok,
            adv_sel_ok,
            all_confirmed,
            fill_prob_estimate,
            slippage_estimate_bps,
        }
    }

    /// Berechnet optimalen Offset basierend auf Confirmation
    pub fn calculate_optimal_offset(
        &self,
        offset_params: &offset_calculator::OffsetParams,
    ) -> f64 {
        if !self.all_confirmed {
            // Defensiv: weiterer Offset bei schlechter Confirmation
            return offset_calculator::calculate_optimal_offset(offset_params) * 1.5;
        }

        // Normal: Standard-Offset
        offset_calculator::calculate_optimal_offset(offset_params)
    }

    /// Logging-Hilfe für Debug-Output
    pub fn to_log_string(&self) -> String {
        format!(
            "Confirmation: maker={} slippage={:.1}bps ghost={} adv_sel={} → all={}",
            self.maker_feasible,
            self.slippage_estimate_bps,
            self.ghost_direction_ok,
            self.adv_sel_ok,
            self.all_confirmed
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_ghost_direction_from_str() {
        assert_eq!(GhostDirection::from_str("bid"), GhostDirection::Bid);
        assert_eq!(GhostDirection::from_str("ask"), GhostDirection::Ask);
        assert_eq!(GhostDirection::from_str("neutral"), GhostDirection::Neutral);
        assert_eq!(GhostDirection::from_str("unknown"), GhostDirection::Neutral);
    }

    #[test]
    fn test_confirmation_checks_neutral() {
        let config = ConfirmationConfig::default();
        let slippage_est = slippage_estimator::SlippageEstimator::default();
        let offset_params = offset_calculator::OffsetParams::default();

        let checks = ConfirmationChecks::compute(
            GhostDirection::Neutral,
            0.50,  // 50% Fill-Prob
            &slippage_est,
            1.5,   // 1.5 bps Adverse Selection
            &offset_params,
            &config,
        );

        assert!(checks.ghost_direction_ok);  // Neutral允许
        assert!(checks.maker_feasible);      // 50% > 30%
        assert!(checks.all_confirmed);
    }

    #[test]
    fn test_confirmation_checks_bid_rejected() {
        let config = ConfirmationConfig {
            ghost_neutral_only: true,  // H3-Probe: nur neutral
            ..Default::default()
        };
        let slippage_est = slippage_estimator::SlippageEstimator::default();
        let offset_params = offset_calculator::OffsetParams::default();

        let checks = ConfirmationChecks::compute(
            GhostDirection::Bid,  // Bid = toxisch laut H3
            0.50,
            &slippage_est,
            1.5,
            &offset_params,
            &config,
        );

        assert!(!checks.ghost_direction_ok);  // Bid abgelehnt
        assert!(!checks.all_confirmed);
    }
}