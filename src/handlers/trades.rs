// HYPE/src/handlers/trades.rs
//! Trade WebSocket Event Handler

use crate::session::SessionState;
use crate::storage::Storage;
use crate::config::profile_builder::ProfileBuilder;
use crate::types::TradeEvent;
use rust_decimal::prelude::ToPrimitive;
use tracing::error;

pub fn process_trade_event(
    events: &[TradeEvent],
    state: &mut SessionState,
    storage: &mut Storage,
    builder: &mut ProfileBuilder,
    sim_trade_buffer: &mut Vec<(f64, String)>,
) {
    for ev in events {
        let ts = match crate::timestamp::validate(ev.timestamp as i64, crate::timestamp::Source::Trade) {
            Ok(Some(t)) => t,
            _ => continue,
        };
        let price = ev.price.to_f64().unwrap_or(0.0);
        let size = ev.size.to_f64().unwrap_or(0.0);
        if price == 0.0 || size == 0.0 { continue; }

        if let Err(e) = storage.write_trade(ts, ev.side.as_str(), price, size, &ev.trade_id) {
            error!("❌ write_trade: {}", e);
            continue;
        }

        sim_trade_buffer.push((price, ev.side.as_str().to_string()));
        let is_buy = matches!(ev.side, crate::types::TradeSide::Buy);
        builder.process_trade(price, size, is_buy);
    }
    state.increment_trades(events.len() as u64);
}