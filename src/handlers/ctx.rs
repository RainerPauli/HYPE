// HYPE/src/handlers/ctx.rs
//! Context WebSocket Event Handler

use crate::session::SessionState;
use crate::storage::Storage;
use rust_decimal::prelude::ToPrimitive;
use crate::types::CtxEvent;
use tracing::error;

pub fn process_ctx_event(
    ev: &CtxEvent,
    state: &mut SessionState,
    storage: &mut Storage,
) -> bool {
    let ts = match crate::timestamp::validate(ev.timestamp as i64, crate::timestamp::Source::Ctx) {
        Ok(Some(t)) => t,
        _ => return false,
    };
    let mark_px = ev.mark_px.to_f64().unwrap_or(0.0);
    let fr = ev.funding_rate.to_f64().unwrap_or(0.0);
    let oi = ev.open_interest.to_f64().unwrap_or(0.0);
    let vlm = ev.day_volume.to_f64().unwrap_or(0.0);

    let changed = match &state.ctx_last {
        None => true,
        Some(last) =>
            (last.mark_px - mark_px).abs() > f64::EPSILON ||
            (last.funding_rate - fr).abs() > f64::EPSILON ||
            (last.open_interest - oi).abs() > f64::EPSILON,
    };
    if !changed { return false; }

    if let Err(e) = storage.write_ctx(ts, mark_px, fr, oi, vlm) {
        error!("❌ write_ctx: {}", e);
        return false;
    }

    state.update_ctx_last(mark_px, fr, oi, vlm);
    state.increment_ctx();
    true
}