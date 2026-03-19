// HYPE/src/execution/slippage_estimator.rs
//! Live-Slippage-Tracking — MM-Probe Integration
//!
//! Trackt tatsächliche Slippage pro Fill und aktualisiert Schätzungen.
//! Wird von MM-Probe mit Kalman-Priors initialisiert.

use std::collections::VecDeque;

const SLIPPAGE_WINDOW_SIZE: usize = 100;
const MIN_SAMPLES_FOR_ESTIMATE: usize = 10;

/// Einzelner Slippage-Sample
#[derive(Debug, Clone, Copy)]
pub struct SlippageSample {
    pub timestamp_ms: i64,
    pub expected_bps: f64,   // Erwarteter Preis (Mid ± Offset)
    pub actual_bps: f64,     // Tatsächlicher Fill-Preis
    pub slippage_bps: f64,   // actual - expected
    pub side: i8,            // 1 = Buy/Ask, -1 = Sell/Bid
}

/// Slippage-Schätzer mit rolling window
#[derive(Debug)]
pub struct SlippageEstimator {
    samples: VecDeque<SlippageSample>,
    baseline_bps: f64,
    variance: f64,
    last_update_ms: i64,
}

impl Default for SlippageEstimator {
    fn default() -> Self {
        Self {
            samples: VecDeque::with_capacity(SLIPPAGE_WINDOW_SIZE),
            baseline_bps: 1.5,      // Default aus MM-Probe run_id=1
            variance: 3.13,         // Default aus MM-Probe run_id=1
            last_update_ms: 0,
        }
    }
}

impl SlippageEstimator {
    pub fn new() -> Self {
        Self::default()
    }

    /// Initialisiert mit Kalman-Priors aus MM-Probe
    pub fn from_kalman_priors(baseline_bps: f64, variance: f64) -> Self {
        Self {
            samples: VecDeque::with_capacity(SLIPPAGE_WINDOW_SIZE),
            baseline_bps,
            variance,
            last_update_ms: 0,
        }
    }

    /// Fügt neuen Slippage-Sample hinzu
    pub fn add_sample(&mut self, sample: SlippageSample) {
        if self.samples.len() >= SLIPPAGE_WINDOW_SIZE {
            self.samples.pop_front();
        }
        self.samples.push_back(sample);
        self.last_update_ms = sample.timestamp_ms;

        // Update Statistik wenn genug Samples
        if self.samples.len() >= MIN_SAMPLES_FOR_ESTIMATE {
            self.update_statistics();
        }
    }

    /// Aktualisiert Baseline und Varianz aus Rolling Window
    fn update_statistics(&mut self) {
        if self.samples.is_empty() {
            return;
        }

        let n = self.samples.len() as f64;
        let mean: f64 = self.samples.iter()
            .map(|s| s.slippage_bps.abs())
            .sum::<f64>() / n;

        let variance: f64 = self.samples.iter()
            .map(|s| (s.slippage_bps.abs() - mean).powi(2))
            .sum::<f64>() / n;

        self.baseline_bps = mean;
        self.variance = variance;
    }

    /// Gibt aktuelle Slippage-Schätzung zurück (in bps)
    pub fn estimate_slippage_bps(&self) -> f64 {
        self.baseline_bps
    }

    /// Gibt Varianz der Slippage-Schätzung zurück
    pub fn slippage_variance(&self) -> f64 {
        self.variance
    }

    /// Prüft ob Schätzung zuverlässig ist (genug Samples)
    pub fn is_reliable(&self) -> bool {
        self.samples.len() >= MIN_SAMPLES_FOR_ESTIMATE
    }

    /// Anzahl gesammelter Samples
    pub fn sample_count(&self) -> usize {
        self.samples.len()
    }

    /// Letzter Update-Zeitpunkt
    pub fn last_update_ms(&self) -> i64 {
        self.last_update_ms
    }

    /// Reset für neue Session
    pub fn reset(&mut self) {
        self.samples.clear();
        self.baseline_bps = 1.5;
        self.variance = 3.13;
        self.last_update_ms = 0;
    }

    /// Exportiert Statistik für Logging/Debug
    pub fn to_log_string(&self) -> String {
        format!(
            "Slippage: baseline={:.3}bps var={:.4} n={} reliable={}",
            self.baseline_bps,
            self.variance,
            self.samples.len(),
            self.is_reliable()
        )
    }
}

// ── Tests ────────────────────────────────────────────────────────────────────
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_slippage_estimator() {
        let mut estimator = SlippageEstimator::new();

        // Anfangs nicht zuverlässig
        assert!(!estimator.is_reliable());
        assert_eq!(estimator.sample_count(), 0);

        // Samples hinzufügen
        for i in 0..15 {
            estimator.add_sample(SlippageSample {
                timestamp_ms: i * 1000,
                expected_bps: 3.0,
                actual_bps: 3.0 + (i as f64 * 0.1),
                slippage_bps: i as f64 * 0.1,
                side: 1,
            });
        }

        // Jetzt zuverlässig
        assert!(estimator.is_reliable());
        assert_eq!(estimator.sample_count(), 15);

        // Statistik sollte aktualisiert sein
        assert!(estimator.estimate_slippage_bps() > 0.0);
    }

    #[test]
    fn test_kalman_init() {
        let estimator = SlippageEstimator::from_kalman_priors(1.028, 1.8464);

        assert!((estimator.baseline_bps - 1.028).abs() < 0.001);
        assert!((estimator.variance - 1.8464).abs() < 0.001);
    }

    #[test]
    fn test_reset() {
        let mut estimator = SlippageEstimator::new();

        // Samples hinzufügen
        for i in 0..20 {
            estimator.add_sample(SlippageSample {
                timestamp_ms: i * 1000,
                expected_bps: 3.0,
                actual_bps: 3.1,
                slippage_bps: 0.1,
                side: 1,
            });
        }

        assert!(estimator.is_reliable());

        // Reset
        estimator.reset();

        assert!(!estimator.is_reliable());
        assert_eq!(estimator.sample_count(), 0);
    }
}