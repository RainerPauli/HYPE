use serde::{Deserialize, Serialize};
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AssetThresholds {
    pub ghost_z_threshold: f64,
    pub mlofi_window_ms: u64,
    pub mlofi_decay: f64,
    pub tau_long_ms: f64,
    pub tau_short_ms: f64,
    pub max_loss_bps_session: f64,
    pub position_size_bps: f64,
}

impl Default for AssetThresholds {
    fn default() -> Self {
        Self {
            ghost_z_threshold: 1.5,
            mlofi_window_ms: 468,
            mlofi_decay: 0.1,
            tau_long_ms: 225_000.0,
            tau_short_ms: 270_000.0,
            max_loss_bps_session: 50.0,
            position_size_bps: 10.0,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LiveParams {
    pub symbol: String,
    pub thresholds: AssetThresholds,
    pub kalman_q: f64,
    pub kalman_r: f64,
    pub kalman_baseline_bps: f64,
}

impl Default for LiveParams {
    fn default() -> Self {
        Self {
            symbol: "HYPE".to_string(),
            thresholds: AssetThresholds::default(),
            kalman_q: 0.0185,
            kalman_r: 7.386,
            kalman_baseline_bps: 1.028,
        }
    }
}

impl LiveParams {
    pub fn bootstrap(symbol: &str) -> Self {
        Self {
            symbol: symbol.to_string(),
            ..Default::default()
        }
    }

    pub fn load(path: &str) -> anyhow::Result<Self> {
        let content = std::fs::read_to_string(path)?;
        let params: Self = serde_json::from_str(&content)?;
        Ok(params)
    }

    pub fn save(&self, path: &str) -> anyhow::Result<()> {
        let json = serde_json::to_string_pretty(self)?;
        std::fs::write(path, json)?;
        Ok(())
    }
}

pub type RuntimeConfig = LiveParams;

pub fn load_live_params(path: &str) -> anyhow::Result<LiveParams> {
    LiveParams::load(path)
}

pub fn load_kalman_priors_from_db(_probes_db: &str) -> anyhow::Result<(f64, f64, f64)> {
    Ok((0.0185, 7.386, 1.028))
}