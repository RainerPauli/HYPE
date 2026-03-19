// HYPE/src/execution/mod.rs
//! Execution-Module — SimTrader, SimState, SimFeedback

// ── Sub-Module deklarieren (MUSS vor pub use kommen!) ───────────────────────
pub mod sim_state;
pub mod sim_trader;
pub mod sim_feedback;
pub mod sim_orders;
pub mod offset_calculator;
pub mod slippage_estimator;

// ── Re-exports für bequemen Zugriff ─────────────────────────────────────────
// Aus sim_state
pub use sim_state::{SimState, SimConfig, SimPersistence, GhostDirection, ParameterDelta};

// Aus sim_trader
pub use sim_trader::SimTrader;

// Aus sim_feedback
pub use sim_feedback::FeedbackCollector;

// Aus sim_orders
pub use sim_orders::{VirtualOrder, BlockedQuote, VirtualFillMonitor, EntryDecision, decide_entry, calculate_quote_prices};

// ── Konstanten für SimTrader (aus static_config.rs + empirische Werte) ─────
// Tau (Exit-Zeit, richtungsabhängig)
pub const TAU_LONG_MS: u64 = 225_000;
pub const TAU_SHORT_MS: u64 = 270_000;

// Stop-Loss
pub const STOP_LOSS_BPS: f64 = 8.9;

// Entry-Guards
pub const OFI_MIN_ENTRY: f64 = 0.523;
pub const VEL_MIN_ENTRY: f64 = 0.0;

// Ghost
pub const GHOST_Z_THRESHOLD: f64 = 1.5;

// Execution
pub const ADV_SEL_HARD_CAP: f64 = 3.0;
pub const SPREAD_MULTIPLIER: f64 = 1.5;
pub const ORDER_REFRESH_MS: u64 = 234;
pub const MAX_POSITION: f64 = 5.0;
pub const LEVERAGE: f64 = 10.0;
pub const START_CAPITAL_USD: f64 = 200.0;
pub const TP_THRESHOLD_BPS: f64 = 3.0;
pub const TP_GRAVITY_THRESHOLD: f64 = 0.3;
pub const BOOST_FACTOR: f64 = 3.0;
pub const HARD_STOP_CAP_BPS: f64 = 22.25;
pub const ASIA_OPEN_OFFSET: f64 = 0.0;

// Ghost-Zone
pub const GHOST_Z_MIN: f64 = 0.80;
pub const GHOST_Z_MAX: f64 = 3.00;