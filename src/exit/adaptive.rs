// src/exit/adaptive.rs
//! Adaptive Exit-Logik: Z-Score-Collapse als Signal-Ende-Indikator

use crate::config::live_params::AssetThresholds;

pub struct AdaptiveExit {
    /// Z-Floor: Unter diesem Wert gilt Signal als kollabiert
    pub z_floor: f64,
}

impl AdaptiveExit {
    pub fn new(z_floor: f64) -> Self {
        Self { z_floor }
    }

    /// Exit wenn hype_composite_z unter Floor fällt (Signal kollabiert)
    pub fn should_exit(&self, z_collapse: bool, _thresholds: &AssetThresholds) -> bool {
        // z_collapse wird extern berechnet: z < z_floor
        z_collapse
    }
}

/// Helper: Prüft Z-Collapse basierend auf aktuellem Z und Floor
pub fn check_z_collapse(z_value: f64, z_floor: f64) -> bool {
    z_value < z_floor
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_z_collapse_detection() {
        assert!(check_z_collapse(0.25, 0.35));  // Kollabiert
        assert!(!check_z_collapse(0.45, 0.35)); // Noch stabil
    }
}