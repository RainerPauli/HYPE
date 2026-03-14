use tracing::info;
use super::kalman::Kalman1D;
use crate::probe_suite::probe_store;

pub struct StateManager {
    pub adv_sel_filter: Kalman1D,
}

impl StateManager {
    pub fn new(probes_db_path: &str) -> Self {
        // Priors aus probes.db laden (neuester MM-Probe-Lauf) via probe_store
        let priors = probe_store::load_latest_kalman_priors(probes_db_path);

        info!(
            "🧠 Kalman Prior: AdvSel={:.3}bps (var={:.4}, Q={:.4}, R={:.3})",
            priors.baseline_bps, priors.variance,
            priors.process_noise, priors.sensor_noise
        );

        Self {
            adv_sel_filter: Kalman1D::new(
                priors.baseline_bps,
                priors.variance,
                priors.process_noise,
                priors.sensor_noise,
            ),
        }
    }

    /// Reload priors from probes.db — wird nach jedem embedded Probe-Lauf aufgerufen.
    /// Gibt true zurück wenn sich die Priors geändert haben.
    pub fn reload_priors(&mut self, probes_db_path: &str) -> bool {
        let priors = probe_store::load_latest_kalman_priors(probes_db_path);
        let changed =
            (priors.baseline_bps  - self.adv_sel_filter.x).abs() > 0.01 ||
            (priors.process_noise - self.adv_sel_filter.q).abs() > 0.001 ||
            (priors.sensor_noise  - self.adv_sel_filter.r).abs() > 0.01;

        if changed {
            // Nur Q und R neu setzen — x (aktueller Zustand) bleibt erhalten
            // um Sprünge im gefilterten Signal zu vermeiden
            self.adv_sel_filter.q = priors.process_noise;
            self.adv_sel_filter.r = priors.sensor_noise;
            info!(
                "🔄 Kalman Priors aktualisiert: Q={:.4} R={:.3} (baseline={:.3}bps)",
                priors.process_noise, priors.sensor_noise, priors.baseline_bps
            );
        }
        changed
    }

    /// Feed a raw noisy measurement from the analyzers (OFI → bps proxy).
    /// Returns the filtered smooth state for the trading logic.
    pub fn tick_adverse_selection(&mut self, live_proxy_bps: f64) -> f64 {
        self.adv_sel_filter.step(live_proxy_bps)
    }
}

// ── Priors laden ──────────────────────────────────────────────────────────────

