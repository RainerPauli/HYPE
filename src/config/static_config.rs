// HYPE/src/config/static_config.rs
//! Statische Konfiguration — HYPE-Empirics aus Probes
//! 
//! HYPE-only: Keine match-Statements für 15 Assets.
//! Alle Werte aus PROBE_REPORTS_KONSOLIDIERT.md + HYPE_SKILL.md.

use serde::{Deserialize, Serialize};

// ── HYPE-Konstanten (empirisch kalibriert) ────────────────────────────────────

// Tau (Exit-Zeit, richtungsabhängig) — Orderflow Probe A
pub const TAU_LONG_MS: u64 = 225_000;   // 300s Peak × 0.75
pub const TAU_SHORT_MS: u64 = 270_000;  // 360s Peak × 0.75

// Stop-Loss — Decay Probe M2 (MAE p75)
pub const STOP_LOSS_BPS: f64 = 8.9;  // 8.9 bps (Basis-Punkte)

// Entry-Guards — SHLONG Probe N.2
pub const OFI_MIN_ENTRY: f64 = 0.523;
pub const VEL_MIN_ENTRY: f64 = 0.0;      // [VM-OFF] q90 blockiert 89% aller Ticks
pub const SIGNAL_THRESHOLD: f64 = 0.55;

// Signal-Processing — H1-Probe + Orderflow Probe B
pub const MLOFI_DECAY: f64 = 0.1;        // O5-Probe-Gewinner
pub const MLOFI_WINDOW_MS: u64 = 468;    // 2× HYPE-Tick (234ms)

// Ghost — H2-Probe
pub const GHOST_Z_THRESHOLD: f64 = 1.5;  // Effektiv (nicht 3.0+)
pub const GHOST_BASELINE: f64 = 0.057;

// Exit — Objection Probe
pub const EXIT_COHERENCE: f64 = 0.247;   // Empirisch kalibriert

// HYPE-Fingerprint — hype_profile.json
pub const AVG_TICK_GAP_MS: f64 = 234.0;
pub const OSCILLATORY_PROB: f64 = 0.70;
pub const MEE_SCORE: f64 = 92.76;

// ── HypeProfile — Serialisierbare Datenstruktur ──────────────────────────────

#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct HypeProfile {
    // Meta
    pub symbol: String,
    pub exchange: String,
    pub version: String,
    pub last_updated_ms: i64,
    pub l2_rows_used: u64,
    pub trade_rows_used: u64,

    // Regime
    pub stationary_score: f64,
    pub mean_reversion_pressure: f64,
    pub oscillatory_probability: f64,
    pub entropy_z: f64,
    pub vola_relative: f64,
    pub regime_label: String,
    pub is_calibrated: bool,

    // Context
    pub avg_funding_rate: f64,
    pub funding_skew: f64,
    pub funding_regime: String,
    pub oi_velocity: f64,
    pub market_gravity_score: f64,

    // Execution / Tau
    pub tau_ms: u64,
    pub tau_long_ms: u64,
    pub tau_short_ms: u64,
    pub vol_threshold_exit: f64,
    pub z_score_reversion: f64,
    pub max_spread_mult: f64,
    pub exhaustion_signal: f64,
    pub reversion_delay_ms: u64,
    pub whale_execution_style: f64,
    pub sweep_velocity: f64,

    // Micro-DNA
    pub avg_tick_gap_ms: f64,
    pub battle_zone_density: f64,
    pub usd_to_quantum_impact: f64,
    pub effective_depth_limit: i32,
    pub ghost_liquidity_ratio: f64,
    pub ghost_direction: String,
    pub ghost_z: f64,
    pub jump_intensity: f64,
    pub jump_direction_bias: f64,

    // Flow
    pub mlofi_current: f64,
    pub mlofi_exp: f64,
    pub micro_price_lead: f64,
    pub inventory_risk_score: f64,
    pub imbalance_flip_rate: f64,
    pub informed_trade_pressure: f64,
    pub vpin: f64,
    pub side_bias: f64,
    pub price_impact_kyle: f64,
    pub avg_trade_size_usd: f64,

    // Composite
    pub hype_composite_z: f64,
    pub z_mlofi_contrib: f64,
    pub z_ghost_contrib: f64,
    pub z_entropy_contrib: f64,
    pub z_mrp_contrib: f64,

    // Derived MM
    pub mee_score: f64,
    pub avg_spread_bps: f64,
    pub spread_volatility: f64,
    pub order_flow_imbalance_std: f64,
    pub fragmented_probability: f64,
    pub regime_transition_freq: f64,
    pub absorption_efficiency: f64,
    pub orderbook_elasticity: f64,
    pub vol_decay_threshold: f64,
    pub micro_reversion_zscore: f64,

    // Oracle–Perp Spread (Kalman gefiltert)
    pub oracle_spread_filtered: f64,

    // Kybernetik / Health
    pub last_probe_run_id: Option<i64>,
    pub last_probe_ts: Option<i64>,
    pub kalman_x: f64,
    pub kalman_p: f64,
    pub seconds_since_last_l2: f64,
    pub seconds_since_last_trade: f64,

    // State-Tracking (v2.3.0)
    pub z_velocity: f64,
    pub confidence_score: f64,
    pub last_composite_z: f64,
    pub last_profile_ts: u64,

    // Phase 21: Autonomous Perception
    pub active_weights: [f64; 5],
    pub active_signs: [f64; 5],
    pub num_audit_trades: usize,
    pub utc_hour: u32,
}

impl Default for HypeProfile {
    fn default() -> Self {
        Self {
            symbol: "HYPE".into(),
            exchange: "Hyperliquid".into(),
            version: "1.0.0".into(),
            last_updated_ms: 0,
            l2_rows_used: 0,
            trade_rows_used: 0,
            stationary_score: 0.0,
            mean_reversion_pressure: 0.0,
            oscillatory_probability: OSCILLATORY_PROB,
            entropy_z: 0.0,
            vola_relative: 0.0,
            regime_label: "Oscillatory".into(),
            is_calibrated: false,
            avg_funding_rate: 0.0,
            funding_skew: 0.0,
            funding_regime: "neutral".into(),
            oi_velocity: 0.0,
            market_gravity_score: 0.0,
            tau_ms: TAU_LONG_MS,
            tau_long_ms: TAU_LONG_MS,
            tau_short_ms: TAU_SHORT_MS,
            vol_threshold_exit: 0.0,
            z_score_reversion: 0.5,
            max_spread_mult: 2.5,
            exhaustion_signal: 0.0,
            reversion_delay_ms: 0,
            whale_execution_style: 1.0,
            sweep_velocity: 1.0,
            avg_tick_gap_ms: AVG_TICK_GAP_MS,
            battle_zone_density: 0.0,
            usd_to_quantum_impact: 0.0,
            effective_depth_limit: 1,
            ghost_liquidity_ratio: 0.0,
            ghost_direction: "neutral".into(),
            ghost_z: 0.0,
            jump_intensity: 0.01,
            jump_direction_bias: 0.0,
            mlofi_current: 0.0,
            mlofi_exp: 0.0,
            micro_price_lead: 0.5,
            inventory_risk_score: 0.5,
            imbalance_flip_rate: 0.0,
            informed_trade_pressure: 0.0,
            vpin: 0.5,
            side_bias: 0.0,
            price_impact_kyle: 0.0,
            avg_trade_size_usd: 0.0,
            hype_composite_z: 0.0,
            z_mlofi_contrib: 0.0,
            z_ghost_contrib: 0.0,
            z_entropy_contrib: 0.0,
            z_mrp_contrib: 0.0,
            mee_score: 0.0,
            avg_spread_bps: 0.0,
            spread_volatility: 0.0,
            order_flow_imbalance_std: 0.0,
            fragmented_probability: 0.0,
            regime_transition_freq: 0.0,
            absorption_efficiency: 0.0,
            orderbook_elasticity: 0.1,
            vol_decay_threshold: 0.0,
            micro_reversion_zscore: 0.3,
            oracle_spread_filtered: 0.0,
            last_probe_run_id: None,
            last_probe_ts: None,
            kalman_x: 0.0,
            kalman_p: 1.0,
            seconds_since_last_l2: 0.0,
            seconds_since_last_trade: 0.0,
            z_velocity: 0.0,
            confidence_score: 0.5,
            last_composite_z: 0.0,
            last_profile_ts: 0,
            active_weights: [0.2, 0.2, 0.2, 0.2, 0.2],
            active_signs: [1.0, 1.0, 1.0, 1.0, 1.0],
            num_audit_trades: 0,
            utc_hour: 0,
        }
    }
}

// ── HypeConstants — Hilfs-Struct für Konstanten-Zugriff ─────────────────────

pub struct HypeConstants;

impl HypeConstants {
    pub const fn tau_long() -> u64 { TAU_LONG_MS }
    pub const fn tau_short() -> u64 { TAU_SHORT_MS }
    pub const fn stop_loss() -> f64 { STOP_LOSS_BPS }
    pub const fn ofi_min() -> f64 { OFI_MIN_ENTRY }
    pub const fn vel_min() -> f64 { VEL_MIN_ENTRY }
    pub const fn mlofi_decay() -> f64 { MLOFI_DECAY }
    pub const fn mlofi_window() -> u64 { MLOFI_WINDOW_MS }
    pub const fn ghost_z() -> f64 { GHOST_Z_THRESHOLD }
    pub const fn ghost_baseline() -> f64 { GHOST_BASELINE }
    pub const fn exit_coherence() -> f64 { EXIT_COHERENCE }
    pub const fn tick_gap() -> f64 { AVG_TICK_GAP_MS }
}