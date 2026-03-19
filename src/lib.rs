// HYPE/src/lib.rs
pub mod types;
pub mod config;
pub mod execution;
pub mod analyzers;
pub mod exit;
pub mod filters;
pub mod handlers;
pub mod models;
pub mod probe_suite;
pub mod signals;
pub mod storage;
pub mod session;
pub mod timestamp;
pub mod ws_asset_ctx;
pub mod ws_l2book;
pub mod ws_trades;


pub use types::*;
pub use config::static_config::*;
pub use config::live_params::{LiveParams, AssetThresholds};

// Der "Übersetzer" für SimTrader (Behebt E0432)
pub mod execution_bridge {
    pub use crate::config::static_config::{
        TAU_LONG_MS as DEFAULT_TAU_LONG_MS,
        TAU_SHORT_MS as DEFAULT_TAU_SHORT_MS,
        STOP_LOSS_BPS as DEFAULT_STOP_LOSS_BPS,
        OFI_MIN_ENTRY as DEFAULT_OFI_MIN,
        VEL_MIN_ENTRY as DEFAULT_VEL_MIN,
    };
    // Konstanten die sim_state.rs direkt braucht
    pub const MAX_LOSS_BPS_SESSION: f64 = 50.0;
    pub const SIM_SIZE: f64 = 1.0;
    pub const MAX_POSITION: f64 = 5.0;
    pub const ORDER_REFRESH_MS: u64 = 468;
    // Aus execution::mod re-exportiert (nach Refactoring dort definiert)
    pub use crate::execution::{
        START_CAPITAL_USD, SPREAD_MULTIPLIER, ADV_SEL_HARD_CAP,
        LEVERAGE, BOOST_FACTOR,
    };
}

// Re-export für sim_trader.rs Pfade
pub use execution::sim_trader::SimTrader;
// GhostDirection liegt nach dem Refactoring in execution::sim_state
pub use execution::sim_state::GhostDirection;