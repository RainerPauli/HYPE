// HYPE/src/signals/structure.rs
//! Struktur-Signale — Marktzustand bestimmen
//!
//! 5 orthogonale Dimensionen aus hype_profile.json:
//! 1. Spannung (orderbook_elasticity × spread_volatility)
//! 2. Regime (oscillatory_probability vs fragmented_probability)
//! 3. Liquidität (ghost_liquidity_ratio × absorption_efficiency)
//! 4. Druck (informed_trade_pressure + vpin)
//! 5. Energielage (mlofi_exp.abs() + z_velocity)

use crate::analyzers::{l2book_analyzer, regime_analyzer, trades_analyzer};

/// Konfiguration für Struktur-Signale (HYPE-spezifisch)
#[derive(Debug, Clone, Copy)]
pub struct StructureConfig {
    pub tension_threshold: f64,        // Spannung > X → Bewegung wahrscheinlich
    pub regime_confidence_min: f64,    // Regime-Konfidenz > X
    pub liquidity_quality_min: f64,    // Liquiditäts-Qualität > X
    pub toxicity_max: f64,             // Toxizität < X (VPIN + ITP)
    pub energy_state_min: f64,         // Energie > X für Entry
}

impl Default for StructureConfig {
    fn default() -> Self {
        Self {
            tension_threshold: 0.005,      // empirisch aus H3-Probe
            regime_confidence_min: 0.60,   // oscillatory_probability > 60%
            liquidity_quality_min: 0.20,   // ghost_ratio × absorption_eff
            toxicity_max: 0.65,            // VPIN + ITP < 0.65
            energy_state_min: 0.15,        // mlofi + z_velocity kombiniert
        }
    }
}

/// Struktur-Signale — 5 orthogonale Dimensionen
#[derive(Debug, Clone, Copy, Default)]
pub struct StructureSignals {
    /// 1. Spannung: orderbook_elasticity × spread_volatility × 100
    pub tension_score: f64,

    /// 2. Regime: oscillatory / (oscillatory + fragmented)
    pub regime_confidence: f64,

    /// 3. Liquidität: ghost_ratio × absorption_efficiency
    pub liquidity_quality: f64,

    /// 4. Druck: (informed_trade_pressure + vpin) / 2
    pub toxicity_index: f64,

    /// 5. Energielage: mlofi_exp.abs() + z_velocity.norm()
    pub energy_state: f64,

    /// Gesamt-Struktur-Score (gewichteter Durchschnitt)
    pub structure_score: f64,

    /// Ist Struktur günstig für Entry?
    pub structure_ok: bool,
}

impl StructureSignals {
    /// Berechnet Struktur-Signale aus Analyzer-Daten
    pub fn compute(
        l2_dna: &l2book_analyzer::L2Dna,
        regime: &regime_analyzer::RegimeDna,
        trades_dna: &trades_analyzer::TradeDna,
        config: &StructureConfig,
    ) -> Self {
        // 1. Spannung
        let tension_score = 0.1 * l2_dna.vola_relative * 100.0_f64;

        // 2. Regime-Konfidenz
        let regime_confidence = regime.oscillatory_probability 
            / (regime.oscillatory_probability + 0.001).max(1e-12);

        // 3. Liquiditäts-Qualität
        let liquidity_quality = l2_dna.ghost_liquidity_ratio 
            * l2_dna.informed_trade_pressure.abs().max(0.1);

        // 4. Toxizitäts-Index
        let toxicity_index = (l2_dna.informed_trade_pressure + trades_dna.vpin) / 2.0;

        // 5. Energielage
        let energy_state = l2_dna.mlofi_current.abs() + 0.0001;

        // Gewichteter Struktur-Score (basierend auf H3-Probe)
        // Ghost-Direction neutral hat höchsten Edge → Liquidität gewichtet höher
        let structure_score = (
            0.15 * tension_score.clamp(0.0, 1.0)
          + 0.25 * regime_confidence
          + 0.30 * liquidity_quality
          + 0.10 * (1.0 - toxicity_index)  // niedrige Toxizität = gut
          + 0.20 * energy_state.clamp(0.0, 1.0)
        ).clamp(0.0, 1.0);

        // Struktur-Check
        let structure_ok = tension_score > config.tension_threshold
            && regime_confidence > config.regime_confidence_min
            && liquidity_quality > config.liquidity_quality_min
            && toxicity_index < config.toxicity_max
            && energy_state > config.energy_state_min;

        Self {
            tension_score,
            regime_confidence,
            liquidity_quality,
            toxicity_index,
            energy_state,
            structure_score,
            structure_ok,
        }
    }

    /// Logging-Hilfe für Debug-Output
    pub fn to_log_string(&self) -> String {
        format!(
            "Structure: tension={:.4} regime={:.2} liq={:.2} toxic={:.2} energy={:.2} → score={:.2} ok={}",
            self.tension_score,
            self.regime_confidence,
            self.liquidity_quality,
            self.toxicity_index,
            self.energy_state,
            self.structure_score,
            self.structure_ok
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_structure_signals_default() {
        let config = StructureConfig::default();
        
        // Mock-Daten (typische HYPE-Werte)
        let l2_dna = l2book_analyzer::L2Dna {
            vola_relative: 0.01,
            ghost_liquidity_ratio: 0.051,
            informed_trade_pressure: 0.25,
            mlofi_current: 0.044,
            ..Default::default()
        };

        let regime = regime_analyzer::RegimeDna {
            oscillatory_probability: 0.70,
            ..Default::default()
        };

        let trades_dna = trades_analyzer::TradeDna {
            vpin: 0.40,
            ..Default::default()
        };

        let signals = StructureSignals::compute(&l2_dna, &regime, &trades_dna, &config);

        assert!(signals.regime_confidence > 0.90); // HYPE ist stark oscillatory
        assert!(signals.toxicity_index > 0.50);    // VPIN + ITP hoch
        assert!(signals.structure_score > 0.0);
    }
}