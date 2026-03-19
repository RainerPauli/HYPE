// HYPE/src/execution/sim_state.rs
//! Sim-Config und State — Serialisierbare Datenstrukturen

use serde::{Deserialize, Serialize};

// ── Konstanten-Importe aus execution_bridge (lib.rs) ────────────────────────
use crate::execution_bridge::{
    DEFAULT_STOP_LOSS_BPS, DEFAULT_TAU_LONG_MS, DEFAULT_TAU_SHORT_MS,
    DEFAULT_OFI_MIN, DEFAULT_VEL_MIN, MAX_LOSS_BPS_SESSION, SIM_SIZE,
    MAX_POSITION, ORDER_REFRESH_MS, START_CAPITAL_USD,
    SPREAD_MULTIPLIER, ADV_SEL_HARD_CAP, LEVERAGE, BOOST_FACTOR,
};

// ── SimConfig — Parameter (aus sim_config.toml) ─────────────────────────────
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SimConfig {
    #[serde(default)]
    pub sim_size: f64,
    #[serde(default)]
    pub spread_multiplier: f64,
    #[serde(default)] 
    pub min_half_spread_bps: f64,
    #[serde(default)] 
    pub adv_sel_hard_cap: f64,
    #[serde(default)]
    pub max_position: f64,
    #[serde(default)]
    pub order_refresh_ms: u64,
    #[serde(default)]
    pub ghost_z_threshold: f64,
    #[serde(default)]
    pub max_loss_bps_session: f64,
    #[serde(default = "default_per_trade_stop")]
    pub per_trade_stop_bps: f64,
    #[serde(default = "default_tau_long")]
    pub tau_ms_long: u64,
    #[serde(default = "default_tau_short")]
    pub tau_ms_short: u64,
    #[serde(default = "default_hard_stop_cap")]
    pub per_trade_stop_hard_cap_bps: f64,
    #[serde(default = "default_tp_threshold")]
    pub tp_threshold_bps: f64,
    #[serde(default = "default_tp_gravity")]
    pub tp_gravity_threshold: f64,
    #[serde(default = "default_leverage")]
    pub leverage: f64,
    #[serde(default = "default_boost")]
    pub boost_factor: f64,
    #[serde(default = "default_ofi_min")]
    pub ofi_min: f64,
    #[serde(default = "default_vel_min")]
    pub vel_min: f64,
}

// ── SimState — Persistierter Zustand ────────────────────────────────────────
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SimState {
    #[serde(default)] pub position: f64,
    #[serde(default)] pub entry_mid: f64,
    #[serde(default)] pub entry_ts: u64,
    #[serde(default = "default_balance")] pub balance: f64,
    #[serde(default)] pub realized_pnl: f64,
    #[serde(default)] pub total_fills: u64,
    #[serde(default)] pub fills_bid: u64,
    #[serde(default)] pub fills_ask: u64,
    #[serde(default)] pub l2_update_count: u64,
    #[serde(default)] pub tick_count: u64,
    #[serde(default)] pub virtual_stop_avoidance_count: u64,
    #[serde(default)] pub avoided_loss_sum: f64,
    #[serde(default)] pub tp_damping_count: u64,
    #[serde(default)] pub tp_extra_alpha_bps: f64,
    #[serde(default)] pub cumulative_max_unrealized: f64,
    #[serde(default)] pub total_time_saved_ms: u64,
    // --- Phase 28: Cybernetic Hardening v3.0.3+ ---
    #[serde(default)] pub last_toxic_event_ts: u64,
    #[serde(default)] pub session_max_realized_pnl: f64,
    #[serde(default)] pub drawdown_locked: bool,
    // --- Phase 29: Market-Pulse Catalyst v3.0.7 ---
    #[serde(default)] pub is_probing: bool,
    // --- Phase 30: Cybernetic Kickstart v3.0.8 ---
    #[serde(default)] pub is_slippage_locked: bool,
    #[serde(default)] pub ghost_z_reset_ticks: u32,
}

impl Default for SimState {
    fn default() -> Self {
        Self {
            position: 0.0,
            entry_mid: 0.0,
            entry_ts: 0,
            balance: default_balance(),
            realized_pnl: 0.0,
            total_fills: 0,
            fills_bid: 0,
            fills_ask: 0,
            l2_update_count: 0,
            tick_count: 0,
            virtual_stop_avoidance_count: 0,
            avoided_loss_sum: 0.0,
            tp_damping_count: 0,
            tp_extra_alpha_bps: 0.0,
            cumulative_max_unrealized: 0.0,
            total_time_saved_ms: 0,
            last_toxic_event_ts: 0,
            session_max_realized_pnl: -999.0,
            drawdown_locked: false,
            is_probing: false,
            is_slippage_locked: false,
            ghost_z_reset_ticks: 0,
        }
    }
}

// ── SimPersistence ─────────────────────────────────────────────────────────
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SimPersistence {
    #[serde(default)] pub config: SimConfig,
    #[serde(default)] pub state: SimState,
}

// ── GhostDirection ─────────────────────────────────────────────────────────
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GhostDirection { Bid, Ask, Neutral }

impl Default for GhostDirection {
    fn default() -> Self { GhostDirection::Neutral }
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

// ── ParameterDelta ─────────────────────────────────────────────────────────
#[derive(Debug, Clone, Default)]
pub struct ParameterDelta {
    pub ghost_z_adj: Option<f64>,
    pub half_spread_adj: Option<f64>,
    pub spread_mult_adj: Option<f64>,
    pub max_pos_adj: Option<f64>,
}

// ── Default-Helfer ─────────────────────────────────────────────────────────
fn default_per_trade_stop() -> f64 { DEFAULT_STOP_LOSS_BPS }
fn default_tau_long() -> u64 { DEFAULT_TAU_LONG_MS }
fn default_tau_short() -> u64 { DEFAULT_TAU_SHORT_MS }
fn default_hard_stop_cap() -> f64 { 22.25 }
fn default_tp_threshold() -> f64 { 3.0 }
fn default_tp_gravity() -> f64 { 0.3 }
fn default_leverage() -> f64 { LEVERAGE }
fn default_boost() -> f64 { BOOST_FACTOR }
fn default_ofi_min() -> f64 { DEFAULT_OFI_MIN }
fn default_vel_min() -> f64 { DEFAULT_VEL_MIN }
fn default_balance() -> f64 { START_CAPITAL_USD }

// ── Default für SimConfig ──────────────────────────────────────────────────
impl Default for SimConfig {
    fn default() -> Self {
        Self {
            sim_size: SIM_SIZE,
            spread_multiplier: SPREAD_MULTIPLIER,
            min_half_spread_bps: 1.0,
            adv_sel_hard_cap: ADV_SEL_HARD_CAP,
            max_position: MAX_POSITION,
            order_refresh_ms: ORDER_REFRESH_MS,
            ghost_z_threshold: 0.8,
            max_loss_bps_session: MAX_LOSS_BPS_SESSION,
            per_trade_stop_bps: default_per_trade_stop(),
            per_trade_stop_hard_cap_bps: default_hard_stop_cap(),
            tp_threshold_bps: default_tp_threshold(),
            tp_gravity_threshold: default_tp_gravity(),
            leverage: default_leverage(),
            boost_factor: default_boost(),
            tau_ms_long: default_tau_long(),
            tau_ms_short: default_tau_short(),
            ofi_min: default_ofi_min(),
            vel_min: default_vel_min(),
        }
    }
}