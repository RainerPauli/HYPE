// HYPE/src/probe_suite/s_shlong.rs
// SHLONG Probe — Feature Extraktion für HYPE

use rusqlite::Connection;
use std::collections::VecDeque;
use std::fs;
use std::io::{BufWriter, Write};
use std::path::Path;
use std::time::Instant;

use super::common::{self, RawTick};

const HORIZONS:               [f64; 4] = [0.5, 1.0, 2.0, 3.0];
const TAU_MS:                 f64      = 225_000.0; // HYPE operative Tau
const SPREAD_BPS_MAX:         f64      = 20.0;
const TAKER_FEE_BPS:          f64      = 4.5;
const ROUND_TRIP_BPS:         f64      = TAKER_FEE_BPS * 2.0;

const VEL_NORM_WINDOW_LONG:  usize = 50;
const VEL_NORM_WINDOW_SHORT: usize = 10;
const OFI_PERSIST_WINDOW:    usize = 10;

const TFI_WINDOW_1S_MS: i64 = 1_000;
const TFI_WINDOW_5S_MS: i64 = 5_000;

#[derive(Debug, Clone)]
pub struct TradeTick {
    pub ts_ms: i64,
    pub side:  f64,
    pub size:  f64,
}

#[derive(Debug, Default)]
struct PathResult {
    ret_bps:        f64,
    max_favorable:  f64,
    max_adverse:    f64,
    time_to_bep_ms: i64,
    dir_long:       u8,
    dir_short:      u8,
    dir_flat:       u8,
    net_pnl_long:   f64,
    net_pnl_short:  f64,
}

pub fn run_with_store(
    conn: &Connection, 
    output_dir: &str, 
    _pconn: &Connection, 
    _run_id: i64
) {
    let t_start = Instant::now();
    let out_path_str = format!("{}/shlong_results.csv", output_dir);
    println!("╔══════════════════════════════════════════════════════════════════════╗");
    println!("║  SHLONG PROBE v5.0 — Modul S | HYPE-Optimized                     ║");
    println!("║  BEP={:.1} bps | TAU={:.0} ms                                         ║", ROUND_TRIP_BPS, TAU_MS);
    println!("╚══════════════════════════════════════════════════════════════════════╝");
    
    let out_path = Path::new(&out_path_str);
    if let Some(parent) = out_path.parent() {
        fs::create_dir_all(parent).unwrap();
    }
    let file = fs::File::create(out_path).unwrap();
    let mut wtr = BufWriter::with_capacity(8 * 1024 * 1024, file);

    writeln!(wtr,
        "ts_ms,horizon,mid_price,spread_bps,ofi,vel_raw,vel_z_50,vel_z_10,vel_divergence,\
         mlofi_exp,imb_l1,imb_l3,imb_l5,imb_l10,ofi_persistence,book_slope_bid,book_slope_ask,\
         tfi_1s,tfi_5s,ghost_ratio,vola_hz,\
         ret_bps,max_favorable,max_adverse,time_to_bep_ms,\
         dir_long,dir_short,dir_flat,net_pnl_long,net_pnl_short"
    ).unwrap();

    let ticks = common::load_ticks_raw(conn);
    let trades = load_trades(conn).unwrap_or_default();
    
    if ticks.is_empty() {
        println!("Keine Ticks gefunden in l2_book.");
        return;
    }
    
    let metrics = common::compute_metrics(&ticks);

    let mut vel_win_long:  VecDeque<f64> = VecDeque::with_capacity(VEL_NORM_WINDOW_LONG + 1);
    let mut vel_win_short: VecDeque<f64> = VecDeque::with_capacity(VEL_NORM_WINDOW_SHORT + 1);
    let mut ofi_sign_win:  VecDeque<f64> = VecDeque::with_capacity(OFI_PERSIST_WINDOW + 1);

    let mut total_rows = 0;

    for i in 0..ticks.len() {
        let t = &ticks[i];
        let m = &metrics[i];

        if t.spread > SPREAD_BPS_MAX { continue; }

        let vel_raw = m.vel_bps;

        if vel_win_long.len() >= VEL_NORM_WINDOW_LONG { vel_win_long.pop_front(); }
        vel_win_long.push_back(vel_raw);
        let vel_z_50 = z_score_from_window(&vel_win_long, vel_raw, 5);

        if vel_win_short.len() >= VEL_NORM_WINDOW_SHORT { vel_win_short.pop_front(); }
        vel_win_short.push_back(vel_raw);
        let vel_z_10 = z_score_from_window(&vel_win_short, vel_raw, 3);
        
        let vel_divergence = vel_z_10 - vel_z_50;

        if ofi_sign_win.len() >= OFI_PERSIST_WINDOW { ofi_sign_win.pop_front(); }
        ofi_sign_win.push_back(t.ofi.signum());
        let curr_ofi_sign = t.ofi.signum();
        
        let ofi_persistence = if curr_ofi_sign.abs() > 0.5 && !ofi_sign_win.is_empty() {
            let same = ofi_sign_win.iter().filter(|&&s| s == curr_ofi_sign).count();
            same as f64 / ofi_sign_win.len() as f64
        } else {
            0.5
        };

        let book_slope_bid = book_slope(&t.b_sz);
        let book_slope_ask = book_slope(&t.a_sz);

        let tfi_1s = compute_tfi(&trades, t.timestamp, TFI_WINDOW_1S_MS);
        let tfi_5s = compute_tfi(&trades, t.timestamp, TFI_WINDOW_5S_MS);

        for &h in &HORIZONS {
            let horizon_ms = (TAU_MS * h) as i64;
            let target_ts = t.timestamp + horizon_ms;
            let signal_is_long = t.ofi > 0.0;

            if let Some(path) = compute_path(&ticks, i, t.mid, target_ts, signal_is_long) {
                writeln!(wtr,
                    "{},{},{:.8},{:.6},{:.6},{:.6},{:.6},{:.6},{:.6},\
                     {:.6},{:.6},{:.6},{:.6},{:.6},{:.6},{:.6},{:.6},\
                     {:.6},{:.6},{:.6},{:.6},\
                     {:.4},{:.4},{:.4},{},{},{},{},{:.4},{:.4}",
                    t.timestamp, h, t.mid, t.spread, t.ofi, vel_raw, vel_z_50, vel_z_10, vel_divergence,
                    m.mlofi_exp, m.imb_l1, m.imb_l3, m.imb_l5, m.imb_l10, ofi_persistence, book_slope_bid, book_slope_ask,
                    tfi_1s, tfi_5s, m.ghost, m.vola_hz,
                    path.ret_bps, path.max_favorable, path.max_adverse, path.time_to_bep_ms,
                    path.dir_long, path.dir_short, path.dir_flat, path.net_pnl_long, path.net_pnl_short
                ).unwrap();
                total_rows += 1;
            }
        }
    }

    wtr.flush().unwrap();
    println!("  -> {} Zeilen exportiert in {:.1}s", total_rows, t_start.elapsed().as_secs_f64());
}

fn z_score_from_window(window: &VecDeque<f64>, val: f64, min_len: usize) -> f64 {
    if window.len() < min_len { return 0.0; }
    let n = window.len() as f64;
    let mean = window.iter().sum::<f64>() / n;
    let std = (window.iter().map(|v| (v - mean).powi(2)).sum::<f64>() / n).sqrt();
    if std > 1e-15 {
        ((val - mean) / std).clamp(-5.0, 5.0)
    } else {
        0.0
    }
}

fn book_slope(sz: &[f64; 20]) -> f64 {
    let top3: f64 = sz[0..3].iter().sum();
    let deep7: f64 = sz[3..10].iter().sum();
    if deep7 < 1e-12 {
        10.0_f64.min(top3)
    } else {
        (top3 / deep7).clamp(0.0, 10.0)
    }
}

fn compute_tfi(trades: &[TradeTick], ts_ms: i64, window_ms: i64) -> f64 {
    if trades.is_empty() { return 0.0; }
    let t_min = ts_ms - window_ms;
    
    let end_idx = trades.partition_point(|t| t.ts_ms <= ts_ms);
    if end_idx == 0 { return 0.0; }

    let mut buy_vol = 0.0f64;
    let mut sell_vol = 0.0f64;

    for t in trades[..end_idx].iter().rev() {
        if t.ts_ms < t_min { break; }
        if t.side > 0.0 { buy_vol += t.size; }
        else { sell_vol += t.size; }
    }

    let total = buy_vol + sell_vol;
    if total < 1e-12 { 0.0 } else { ((buy_vol - sell_vol) / total).clamp(-1.0, 1.0) }
}

fn compute_path(ticks: &[RawTick], src_idx: usize, mid0: f64, target_ts: i64, signal_is_long: bool) -> Option<PathResult> {
    if src_idx + 1 >= ticks.len() { return None; }

    let t0 = ticks[src_idx].timestamp;
    let mut max_fav = 0.0f64;
    let mut max_adv = 0.0f64;
    let mut time_to_bep: i64 = -1;
    let mut final_ret = 0.0f64;
    let mut found_end = false;

    for tick in &ticks[src_idx + 1..] {
        let ret_bps = (tick.mid - mid0) / mid0 * 10_000.0;
        let favorable = if signal_is_long { ret_bps } else { -ret_bps };
        let adverse = if signal_is_long { -ret_bps } else { ret_bps };

        if favorable > max_fav { max_fav = favorable; }
        if adverse > max_adv { max_adv = adverse; }

        if time_to_bep == -1 && favorable > ROUND_TRIP_BPS {
            time_to_bep = tick.timestamp - t0;
        }

        if tick.timestamp >= target_ts {
            final_ret = ret_bps;
            found_end = true;
            break;
        }
    }

    if !found_end { return None; }

    let dir_long = (final_ret > ROUND_TRIP_BPS) as u8;
    let dir_short = (final_ret < -ROUND_TRIP_BPS) as u8;
    let dir_flat = (final_ret.abs() <= ROUND_TRIP_BPS) as u8;

    Some(PathResult {
        ret_bps: final_ret,
        max_favorable: max_fav,
        max_adverse: max_adv,
        time_to_bep_ms: time_to_bep,
        dir_long, dir_short, dir_flat,
        net_pnl_long: final_ret - ROUND_TRIP_BPS,
        net_pnl_short: -final_ret - ROUND_TRIP_BPS,
    })
}

fn load_trades(conn: &Connection) -> Result<Vec<TradeTick>, rusqlite::Error> {
    let mut stmt = conn.prepare("SELECT timestamp, side, size FROM trades WHERE size > 0 ORDER BY timestamp ASC")?;
    let trades = stmt.query_map([], |row| {
        let ts: i64 = row.get(0)?;
        let side_str: String = row.get(1)?;
        let side = match side_str.as_str() {
            "B" => 1.0,
            "S" => -1.0,
            _ => 0.0,
        };
        let size: f64 = row.get(2)?;
        Ok(TradeTick { ts_ms: ts, side, size })
    })?
    .filter_map(|r| r.ok())
    .collect();
    
    Ok(trades)
}
