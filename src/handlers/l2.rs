// HYPE/src/handlers/l2.rs
//! L2 WebSocket Event Handler

use crate::session::SessionState;
use crate::analyzers::quantum_heatmap::QuantumAnalyzer;
use crate::storage::Storage;
use crate::config::profile_builder::ProfileBuilder;
use rust_decimal::prelude::ToPrimitive;
use crate::analyzers::l2book_analyzer::L2Row;
use crate::types::L2Snapshot;
use tracing::{error, warn};

pub struct L2EventResult {
    pub mid: f64,
    pub spread_bps: f64,
    pub ofi: f64,
    pub ts: i64,
    pub new_bids: Vec<(f64, f64)>,
    pub new_asks: Vec<(f64, f64)>,
}

pub fn process_l2_event(
    snap: &L2Snapshot,
    state: &mut SessionState,
    quantum: &QuantumAnalyzer,
    storage: &mut Storage,
    builder: &mut ProfileBuilder,
    mlofi_window_ms: u64,
    mlofi_decay: f64,
) -> Option<L2EventResult> {
    if snap.bids.is_empty() || snap.asks.is_empty() { return None; }

    let b1_px = snap.bids[0].price.to_f64().unwrap_or(0.0);
    let a1_px = snap.asks[0].price.to_f64().unwrap_or(0.0);
    let b1_sz = snap.bids[0].size.to_f64().unwrap_or(0.0);
    let a1_sz = snap.asks[0].size.to_f64().unwrap_or(0.0);
    if b1_px <= 0.0 { return None; }

    let ts = match crate::timestamp::validate(snap.timestamp as i64, crate::timestamp::Source::L2) {
        Ok(Some(t)) => t,
        _ => { warn!("⚠️ L2: Timestamp verworfen."); return None; }
    };

    let new_bids: Vec<(f64, f64)> = snap.bids.iter()
        .map(|l| (l.price.to_f64().unwrap_or(0.0), l.size.to_f64().unwrap_or(0.0)))
        .collect();
    let new_asks: Vec<(f64, f64)> = snap.asks.iter()
        .map(|l| (l.price.to_f64().unwrap_or(0.0), l.size.to_f64().unwrap_or(0.0)))
        .collect();

    if state.is_l2_duplicate(&new_bids, &new_asks) { return None; }

    let mid = (b1_px + a1_px) / 2.0;
    let spread_bps = (a1_px - b1_px) / mid * 10_000.0;
    let dt = match &state.l2_last {
        Some(last) => (ts - last.ts_ms).max(1) as f64,
        None => 1.0,
    };
    let ofi = quantum.calculate_energy_state(b1_sz, a1_sz, dt);
    let absorption = QuantumAnalyzer::absorption_from_levels(&new_bids, &new_asks);

    if let Err(e) = storage.write_l2(ts, mid, spread_bps, ofi, &new_bids, &new_asks) {
        error!("❌ write_l2: {}", e);
        return None;
    }

    let _ = absorption; // Nicht mehr in process_l2 benötigt
    builder.process_l2(spread_bps, ofi, ts as u64);

    // Rolling Window
    state.windows.push_ofi(ts as u64, ofi, mlofi_window_ms);
    state.mlofi_exp = state.mlofi_exp * (1.0 - mlofi_decay) + ofi * mlofi_decay;

    // L2Row für Book-Integrity
    let mut row_bids = [(0.0, 0.0); 20];
    let mut row_asks = [(0.0, 0.0); 20];
    for (i, b) in snap.bids.iter().take(20).enumerate() {
        row_bids[i] = (b.size.to_f64().unwrap_or(0.0), b.price.to_f64().unwrap_or(0.0));
    }
    for (i, a) in snap.asks.iter().take(20).enumerate() {
        row_asks[i] = (a.size.to_f64().unwrap_or(0.0), a.price.to_f64().unwrap_or(0.0));
    }
    state.windows.push_l2_row(L2Row { timestamp: ts, bids: row_bids, asks: row_asks });

    state.update_l2_last(new_bids.clone(), new_asks.clone(), ts);

    Some(L2EventResult { mid, spread_bps, ofi, ts, new_bids, new_asks })
}