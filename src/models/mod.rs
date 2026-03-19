// HYPE/src/models/mod.rs
//! Grundlegende Datenstrukturen für Order- und Position-Management
//!
//! Diese Module kapseln die Kern-Typen für:
//! - Virtuelle Orders (Sim-Trading)
//! - Position-Tracking (Long/Short/PnL)
//! - Risk-Metrics (Drawdown, Exposure)

pub mod order;
pub mod position;

// Re-exports für bequemen Zugriff
pub use order::{OrderType, Side, VirtualOrder, BlockedQuote};
pub use position::{Position, PositionState, PnLMetrics, RiskMetrics};