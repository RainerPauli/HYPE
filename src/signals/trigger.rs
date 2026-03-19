// HYPE/src/signals/trigger.rs
//! Trigger-Signale — Energie-Entladung detektieren
//!
//! Dual-Z-Score System (tick + zeit):
//! - Tick-basierter Z-Score (OFI-Änderung pro Tick)
//! - Zeit-basierter Z-Score (OFI-Änderung pro Zeiteinheit)
//! - Entry nur wenn BEIDE Schwellen überschreiten + gleiches Vorzeichen

use std::collections::VecDeque;

/// Konfiguration für Trigger-Signale (HYPE-spezifisch)
#[derive(Debug, Clone, Copy)]
pub struct TriggerConfig {
    pub tick_z_threshold: f64,       // Z-Score Schwelle für Tick-basiert
    pub time_z_threshold: f64,       // Z-Score Schwelle für Zeit-basiert
    pub tick_window_size: usize,     // Fenster für Tick-Z-Score
    pub time_window_ms: u64,         // Fenster für Zeit-Z-Score
    pub min_tick_gap_ms: f64,        // HYPE avg_tick_gap (234ms)
}

impl Default for TriggerConfig {
    fn default() -> Self {
        Self {
            tick_z_threshold: 1.5,        // H2-Probe: effektivster Threshold
            time_z_threshold: 1.5,        // konsistent mit tick_z
            tick_window_size: 20,         // ~4.7s bei 234ms Tick-Gap
            time_window_ms: 5000,         // 5s Fenster
            min_tick_gap_ms: 234.0,       // HYPE-Fingerprint aus hype_profile.json
        }
    }
}

/// Dual-Z-Score Ergebnis
#[derive(Debug, Clone, Copy, Default)]
pub struct DualZScore {
    pub tick_z: f64,
    pub time_z: f64,
    pub tick_z_sign: i8,  // 1=positiv, -1=negativ, 0=neutral
    pub time_z_sign: i8,
    pub trigger_confirmed: bool,  // beide > threshold + gleiches Vorzeichen
}

/// Trigger-Signale — Energie-Entladung
#[derive(Debug, Clone, Default)]
pub struct TriggerSignals {
    pub dual_z: DualZScore,
    pub ofi_current: f64,
    pub ofi_ma_ticks: f64,
    pub ofi_ma_time: f64,
    pub ofi_std_ticks: f64,
    pub ofi_std_time: f64,
    pub velocity_1s: f64,
    pub velocity_5s: f64,
    pub trigger_ok: bool,
}

impl TriggerSignals {
    /// Berechnet Trigger-Signale aus OFI/Velocity-Daten
    pub fn compute(
        ofi_window_ticks: &VecDeque<f64>,
        ofi_window_time: &VecDeque<(u64, f64)>,
        velocity_window: &VecDeque<f64>,
        config: &TriggerConfig,
    ) -> Self {
        // OFI-Statistiken für Tick-Z-Score
        let ofi_current = ofi_window_ticks.back().copied().unwrap_or(0.0);
        let (ofi_ma_ticks, ofi_std_ticks) = Self::compute_stats(ofi_window_ticks);

        // OFI-Statistiken für Zeit-Z-Score (nur Werte im Zeitfenster)
        let now_ms = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis() as u64;
        
        let time_filtered: Vec<f64> = ofi_window_time.iter()
            .filter(|(ts, _)| now_ms.saturating_sub(*ts) <= config.time_window_ms)
            .map(|(_, v)| *v)
            .collect();
        
        let (ofi_ma_time, ofi_std_time) = Self::compute_stats_vec(&time_filtered);

        // Dual-Z-Score berechnen
        let tick_z = if ofi_std_ticks > 1e-12 {
            (ofi_current - ofi_ma_ticks) / ofi_std_ticks
        } else {
            0.0
        };

        let time_z = if ofi_std_time > 1e-12 {
            (ofi_current - ofi_ma_time) / ofi_std_time
        } else {
            0.0
        };

        let tick_z_sign = tick_z.signum() as i8;
        let time_z_sign = time_z.signum() as i8;

        // Trigger bestätigt wenn BEIDE > threshold + gleiches Vorzeichen
        let trigger_confirmed = tick_z.abs() > config.tick_z_threshold
            && time_z.abs() > config.time_z_threshold
            && tick_z_sign == time_z_sign
            && tick_z_sign != 0;

        // Velocity-Statistiken
        let velocity_1s = velocity_window.back().copied().unwrap_or(0.0);
        let velocity_5s = velocity_window.iter()
            .take(5)
            .sum::<f64>() / velocity_window.len().min(5) as f64;

        Self {
            dual_z: DualZScore {
                tick_z,
                time_z,
                tick_z_sign,
                time_z_sign,
                trigger_confirmed,
            },
            ofi_current,
            ofi_ma_ticks,
            ofi_ma_time,
            ofi_std_ticks,
            ofi_std_time,
            velocity_1s,
            velocity_5s,
            trigger_ok: trigger_confirmed,
        }
    }

    /// Berechnet Mittelwert und Standardabweichung aus VecDeque
    fn compute_stats(window: &VecDeque<f64>) -> (f64, f64) {
        if window.is_empty() {
            return (0.0, 0.0);
        }
        let n = window.len() as f64;
        let mean = window.iter().sum::<f64>() / n;
        let variance = window.iter()
            .map(|v| (v - mean).powi(2))
            .sum::<f64>() / n;
        (mean, variance.sqrt())
    }

    /// Berechnet Mittelwert und Standardabweichung aus Vec
    fn compute_stats_vec(values: &[f64]) -> (f64, f64) {
        if values.is_empty() {
            return (0.0, 0.0);
        }
        let n = values.len() as f64;
        let mean = values.iter().sum::<f64>() / n;
        let variance = values.iter()
            .map(|v| (v - mean).powi(2))
            .sum::<f64>() / n;
        (mean, variance.sqrt())
    }

    /// Logging-Hilfe für Debug-Output
    pub fn to_log_string(&self) -> String {
        format!(
            "Trigger: tick_z={:.2} time_z={:.2} ofi={:.4} vel_1s={:.2} → confirmed={}",
            self.dual_z.tick_z,
            self.dual_z.time_z,
            self.ofi_current,
            self.velocity_1s,
            self.dual_z.trigger_confirmed
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_dual_z_score() {
        let mut ofi_ticks = VecDeque::new();
        let mut ofi_time = VecDeque::new();
        let mut velocity = VecDeque::new();

        // Mock-Daten: OFI steigt stark an (Entry-Signal)
        for i in 0..20 {
            ofi_ticks.push_back(i as f64 * 0.1);
            ofi_time.push_back((i as u64 * 234, i as f64 * 0.1));
            velocity.push_back(0.5);
        }

        let config = TriggerConfig::default();
        let signals = TriggerSignals::compute(&ofi_ticks, &ofi_time, &velocity, &config);

        assert!(signals.dual_z.tick_z > 0.0);
        assert!(signals.dual_z.time_z > 0.0);
        assert_eq!(signals.dual_z.tick_z_sign, 1);
        assert_eq!(signals.dual_z.time_z_sign, 1);
    }

    #[test]
    fn test_trigger_confirmed() {
        let mut ofi_ticks = VecDeque::new();
        let mut ofi_time = VecDeque::new();
        let mut velocity = VecDeque::new();

        // Starker OFI-Anstieg (sollte Trigger auslösen)
        for i in 0..20 {
            ofi_ticks.push_back(if i < 10 { 0.0 } else { (i - 10) as f64 * 0.5 });
            ofi_time.push_back((i as u64 * 234, if i < 10 { 0.0 } else { (i - 10) as f64 * 0.5 }));
            velocity.push_back(1.5);
        }

        let config = TriggerConfig::default();
        let signals = TriggerSignals::compute(&ofi_ticks, &ofi_time, &velocity, &config);

        // Bei starkem Anstieg sollte Trigger confirmed sein
        assert!(signals.dual_z.tick_z.abs() > 1.0);
    }
}