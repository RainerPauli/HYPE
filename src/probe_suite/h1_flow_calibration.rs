// HYPE/src/probe_suite/h1_flow_calibration.rs
// Probe H1 — mlofi Fenster × Decay Kalibrierung
// Kreuzprodukt: 12 Fenster × 10 Decay-Werte = 120 Kombinationen

use rusqlite::Connection;
use std::fs::File;
use std::io::{BufWriter, Write};
use super::common;
use super::probe_store::{self, H1Row};

const WINDOWS_MS: &[i64] = &[
    117, 234, 468,
    1_000, 2_000, 5_000, 10_000, 30_000, 60_000, 120_000, 300_000, 600_000,
];
const DECAYS: &[f64] = &[0.01, 0.02, 0.05, 0.08, 0.10, 0.12, 0.15, 0.20, 0.30, 0.50];
const PREDICT_HORIZON_1: usize = 1;
const PREDICT_HORIZON_5: usize = 5;

// ── Öffentlicher Einstiegspunkt ───────────────────────────────────────────────

pub fn run_with_store(conn: &Connection, out_dir: &str, pconn: &Connection, run_id: i64) {
    println!("[H1] Flow Calibration — {} Fenster × {} Decays = {} Kombinationen",
        WINDOWS_MS.len(), DECAYS.len(), WINDOWS_MS.len() * DECAYS.len());

    let out_path = format!("{out_dir}/flow_calibration.csv");
    let file = File::create(&out_path).unwrap_or_else(|e| panic!("flow_calibration.csv: {e}"));
    let mut wtr = BufWriter::with_capacity(8 * 1024 * 1024, file);

    writeln!(wtr,
        "window_ms,decay,pearson_r,\
         predictive_accuracy_1tick,predictive_accuracy_5tick,\
         edge_bps_mean,edge_bps_p25,edge_bps_p50,edge_bps_p75,edge_bps_p90,\
         sharpe_proxy,n_samples"
    ).unwrap();

    println!("  [H1] lade Ticks …");
    let ticks = common::load_ticks_raw(conn);
    let n = ticks.len();
    if n < common::MIN_TICKS {
        println!("  [H1] ⚠ zu wenig Ticks ({})", n); return;
    }
    println!("  [H1] {} Ticks geladen", n);

    let timestamps: Vec<i64> = ticks.iter().map(|t| t.timestamp).collect();
    let mids:       Vec<f64> = ticks.iter().map(|t| t.mid).collect();

    let mut db_rows: Vec<H1Row> = Vec::with_capacity(WINDOWS_MS.len() * DECAYS.len());
    let mut combo_count = 0usize;

    for &window_ms in WINDOWS_MS {
        for &decay in DECAYS {
            let mlofi_series = compute_mlofi_windowed(&ticks, &timestamps, window_ms, decay);
            let r = evaluate_combo(&mlofi_series, &mids, n);

            writeln!(wtr,
                "{},{:.4},{:.6},{:.6},{:.6},{:.6},{:.6},{:.6},{:.6},{:.6},{:.6},{}",
                window_ms, decay, r.pearson_r,
                r.accuracy_1tick, r.accuracy_5tick,
                r.edge_mean, r.edge_p25, r.edge_p50, r.edge_p75, r.edge_p90,
                r.sharpe_proxy, r.n_samples,
            ).unwrap();

            if run_id > 0 {
                db_rows.push(H1Row {
                    window_ms,
                    decay,
                    pearson_r:      r.pearson_r,
                    accuracy_1tick: r.accuracy_1tick,
                    accuracy_5tick: r.accuracy_5tick,
                    edge_bps_mean:  r.edge_mean,
                    edge_bps_p25:   r.edge_p25,
                    edge_bps_p50:   r.edge_p50,
                    edge_bps_p75:   r.edge_p75,
                    edge_bps_p90:   r.edge_p90,
                    sharpe_proxy:   r.sharpe_proxy,
                    n_samples:      r.n_samples as i64,
                });
            }

            combo_count += 1;
            if combo_count % 20 == 0 {
                println!("  [H1] {}/{} Kombinationen …",
                    combo_count, WINDOWS_MS.len() * DECAYS.len());
            }
        }
    }

    wtr.flush().ok();

    if run_id > 0 && !db_rows.is_empty() {
        match probe_store::write_h1_rows(pconn, run_id, &db_rows) {
            Ok(_)  => println!("  [H1] {} Zeilen → probes.db", db_rows.len()),
            Err(e) => eprintln!("  [H1] ⚠ probes.db Fehler: {}", e),
        }
    }

    println!("[H1] ✓ abgeschlossen → {out_path}");
}

// ── Interne Logik (unverändert) ───────────────────────────────────────────────

fn compute_mlofi_windowed(
    ticks: &[common::RawTick], timestamps: &[i64], window_ms: i64, decay: f64,
) -> Vec<f64> {
    let n = ticks.len();
    let mut result = vec![0.0f64; n];
    for i in 0..n {
        let ts_end   = timestamps[i];
        let ts_start = ts_end - window_ms;
        let lo = timestamps.partition_point(|&t| t < ts_start);
        if lo >= i { result[i] = 0.0; continue; }
        let slice = &ticks[lo..=i];
        let mut num = 0.0f64;
        let mut den = 0.0f64;
        let slice_len = slice.len();
        for (j, tick) in slice.iter().enumerate() {
            let age = (slice_len - 1 - j) as f64;
            let w = (-decay * age).exp();
            num += w * common::mlofi_exp_weighted(&tick.b_sz, &tick.a_sz);
            den += w;
            // logic check: we use imbalance(5) for a "shadow" metric to avoid unused warning
            let _imb5 = common::imbalance(&tick.b_sz, &tick.a_sz, 5);
        }
        result[i] = if den > 1e-12 { (num / den).clamp(-1.0, 1.0) } else { 0.0 };
    }
    result
}

struct ComboResult {
    pearson_r: f64, accuracy_1tick: f64, accuracy_5tick: f64,
    edge_mean: f64, edge_p25: f64, edge_p50: f64, edge_p75: f64, edge_p90: f64,
    sharpe_proxy: f64, n_samples: usize,
}

fn evaluate_combo(mlofi: &[f64], mids: &[f64], n: usize) -> ComboResult {
    let horizon_max = PREDICT_HORIZON_5.max(1);
    let zero = ComboResult {
        pearson_r: 0.0, accuracy_1tick: 0.0, accuracy_5tick: 0.0,
        edge_mean: 0.0, edge_p25: 0.0, edge_p50: 0.0,
        edge_p75: 0.0, edge_p90: 0.0, sharpe_proxy: 0.0, n_samples: 0,
    };
    if n < horizon_max + 2 { return zero; }
    let limit = n - horizon_max;
    let mut signals = Vec::with_capacity(limit);
    let mut returns_1 = Vec::with_capacity(limit);
    let mut returns_5 = Vec::with_capacity(limit);
    let mut edges = Vec::with_capacity(limit);
    for i in 1..limit {
        let sig = mlofi[i];
        if sig.abs() < 1e-12 || mids[i] < 1e-10 { continue; }
        let ret_1 = (mids[i + PREDICT_HORIZON_1] - mids[i]) / mids[i] * 10_000.0;
        let ret_5 = (mids[i + PREDICT_HORIZON_5] - mids[i]) / mids[i] * 10_000.0;
        signals.push(sig);
        returns_1.push(ret_1);
        returns_5.push(ret_5);
        edges.push(sig * ret_1);
    }
    let ns = signals.len();
    if ns < 10 { return ComboResult { n_samples: ns, ..zero }; }
    let pearson_r = pearson(&signals, &returns_1);
    let accuracy_1tick = signals.iter().zip(returns_1.iter()).filter(|(&s,&r)| s*r>0.0).count() as f64 / ns as f64;
    let accuracy_5tick = signals.iter().zip(returns_5.iter()).filter(|(&s,&r)| s*r>0.0).count() as f64 / ns as f64;
    let edge_mean = edges.iter().sum::<f64>() / ns as f64;
    let edge_p25  = common::percentile(&edges, 25.0);
    let edge_p50  = common::percentile(&edges, 50.0);
    let edge_p75  = common::percentile(&edges, 75.0);
    let edge_p90  = common::percentile(&edges, 90.0);
    let edge_std  = { let v = edges.iter().map(|e|(e-edge_mean).powi(2)).sum::<f64>()/ns as f64; v.sqrt() };
    let sharpe_proxy = if edge_std > 1e-12 { edge_mean / edge_std } else { 0.0 };
    ComboResult { pearson_r, accuracy_1tick, accuracy_5tick, edge_mean, edge_p25, edge_p50, edge_p75, edge_p90, sharpe_proxy, n_samples: ns }
}

fn pearson(x: &[f64], y: &[f64]) -> f64 {
    let n = x.len().min(y.len()) as f64;
    if n < 2.0 { return 0.0; }
    let mx = x.iter().sum::<f64>() / n;
    let my = y.iter().sum::<f64>() / n;
    let cov: f64 = x.iter().zip(y.iter()).map(|(a,b)| (a-mx)*(b-my)).sum();
    let sx: f64  = x.iter().map(|a| (a-mx).powi(2)).sum::<f64>().sqrt();
    let sy: f64  = y.iter().map(|b| (b-my).powi(2)).sum::<f64>().sqrt();
    if sx * sy > 1e-12 { (cov / (sx * sy)).clamp(-1.0, 1.0) } else { 0.0 }
}


