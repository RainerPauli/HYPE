// HYPE/src/handlers/mod.rs
//! Event-Handler für WebSocket-Sonden

pub mod l2;
pub mod trades;
pub mod ctx;

pub use l2::{process_l2_event, L2EventResult};
pub use trades::process_trade_event;
pub use ctx::process_ctx_event;