// HYPE/src/probe_suite/h4_session_edge.rs
// Probe H4 — Session-Edge-Matrix (UTC-Hour)
//
// Erfassung von Alpha × Volatilität nach Tageszeit, um den Asia-Open (und andere)
// optimal zu timen.

use rusqlite::Connection;
use std::collections::HashMap;
use std::fs::File;
use std::io::{BufWriter, Write};
use super::common;
use super::probe_store::{self, H4Row};
use chrono::{Timelike, TimeZone, Utc};

const MIN_SAMPLES: usize = 50;
const EDGE_HORIZON_TICKS: usize = 5;

pub fn run_with_store(conn: &Connection, out_dir: &str, pconn: &Connection, run_id: i64) {
    println!("[H4] Session Edge Matrix — 24 Stunden Matrix");

    let out_path = format!("{out_dir}/session_edge.csv");
    let file = File::create(&out_path).unwrap_or_else(|e| panic!("session_edge.csv: {e}"));
    let mut wtr = BufWriter::with_capacity(1 * 1024 * 1024, file);

    writeln!(wtr,
        "hour_utc,session_label,count,edge_bps_mean,win_rate,volatility_cluster,pearson_r"
    ).unwrap();

    println!("  [H4] lade Ticks …");
    let ticks = common::load_ticks_raw(conn);
    let n = ticks.len();
    if n < common::MIN_TICKS {
        println!("  [H4] ⚠ zu wenig Ticks ({})", n); return;
    }

    let mids: Vec<f64> = ticks.iter().map(|t| t.mid).collect();
    let metrics = common::compute_metrics(&ticks); // mlofi, vola

    let mut hour_buckets: HashMap<u32, Vec<(f64, f64, f64)>> = HashMap::new(); // hour -> vec<(sig, ret, vola)>

    for i in 0..n {
        if i + EDGE_HORIZON_TICKS >= n { break; }
        if mids[i] < 1e-10 { continue; }

        let ts_sec = ticks[i].timestamp / 1000;
        let dt = Utc.timestamp_opt(ts_sec, 0).unwrap();
        let hour = dt.hour();

        let sig = metrics[i].mlofi_exp;
        let ret = (mids[i + EDGE_HORIZON_TICKS] - mids[i]) / mids[i] * 10_000.0;
        let vol = metrics[i].vola_hz;

        hour_buckets.entry(hour).or_default().push((sig, ret, vol));
    }

    let mut db_rows: Vec<H4Row> = Vec::new();

    for hour in 0..24 {
        let session = match hour {
            0..=7  => "Asia",
            8..=15 => "London",
            16..=23 => "NY",
            _ => "Unknown",
        };

        let bucket = match hour_buckets.get(&hour) {
            Some(b) if b.len() >= MIN_SAMPLES => b,
            _ => {
                writeln!(wtr, "{},{},0,0,0,0,0", hour, session).unwrap();
                if run_id > 0 {
                    db_rows.push(H4Row {
                        hour_utc: hour as i32,
                        session_label: session.to_string(),
                        count: 0,
                        edge_bps_mean: 0.0,
                        win_rate: 0.0,
                        volatility_cluster: 0.0,
                        pearson_r: 0.0,
                    });
                }
                continue;
            }
        };

        let n_f = bucket.len() as f64;
        let edge_mean = bucket.iter().map(|(s, r, _)| s * r).sum::<f64>() / n_f;
        let win_rate  = bucket.iter().filter(|(s, r, _)| s * *r > 0.0).count() as f64 / n_f;
        let vol_mean  = bucket.iter().map(|(_, _, v)| *v).sum::<f64>() / n_f;

        // Pearson correlation
        let sigs: Vec<f64> = bucket.iter().map(|(s, _, _)| *s).collect();
        let rets: Vec<f64> = bucket.iter().map(|(_, r, _)| *r).collect();
        let p_r = pearson(&sigs, &rets);

        writeln!(wtr, "{},{},{},{:.6},{:.4},{:.6},{:.6}",
            hour, session, bucket.len(), edge_mean, win_rate, vol_mean, p_r
        ).unwrap();

        if run_id > 0 {
            db_rows.push(H4Row {
                hour_utc: hour as i32,
                session_label: session.to_string(),
                count: bucket.len() as i64,
                edge_bps_mean: edge_mean,
                win_rate,
                volatility_cluster: vol_mean,
                pearson_r: p_r,
            });
        }
    }

    wtr.flush().ok();

    if run_id > 0 && !db_rows.is_empty() {
        match probe_store::write_h4_rows(pconn, run_id, &db_rows) {
            Ok(_)  => println!("  [H4] {} Zeilen → probes.db", db_rows.len()),
            Err(e) => eprintln!("  [H4] ⚠ probes.db Fehler: {}", e),
        }
    }

    println!("[H4] ✓ {} Stunden analysiert → {out_path}", hour_buckets.len());
}

fn pearson(x: &[f64], y: &[f64]) -> f64 {
    let n = x.len() as f64;
    if n < 2.0 { return 0.0; }
    let mx = x.iter().sum::<f64>() / n;
    let my = y.iter().sum::<f64>() / n;
    let cov: f64 = x.iter().zip(y.iter()).map(|(a,b)| (a-mx)*(b-my)).sum();
    let sx: f64  = x.iter().map(|a| (a-mx).powi(2)).sum::<f64>().sqrt();
    let sy: f64  = y.iter().map(|b| (b-my).powi(2)).sum::<f64>().sqrt();
    if sx * sy > 1e-12 { (cov / (sx * sy)).clamp(-1.0, 1.0) } else { 0.0 }
}
