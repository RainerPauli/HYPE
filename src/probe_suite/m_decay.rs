// HYPE/src/probe_suite/m_decay.rs
// Decay-Module M1–M5

use super::common::{
    self, TickMetrics, MIN_TICKS, SIGNAL_QUANTILE, BEP_BPS,
    first_at_or_after, percentile, spread_regime, time_bucket, vola_quartile,
};
use rusqlite::Connection;
use std::collections::HashMap;
use std::fs::File;
use std::io::{BufWriter, Write};

const DECAY_HORIZONS_MS: &[i64] = &[100, 200, 500, 1_000, 2_000, 5_000, 10_000, 30_000];
const TAU_M2_MS:         i64    = 30_000;
const TAU_OUTCOME_MS:    i64    = 10_000;
const M4_MIN_SIGNALS:    u64    = 20;
const IMB_LEVELS:        [u8;4] = [1, 3, 5, 10];
const STABILITY_WINDOWS: &[usize] = &[100, 200, 500, 1_000, 2_000, 5_000];
const CONSEC_MAX:        u32    = 10;

pub fn run_with_store(
    conn: &Connection, 
    out_dir: &str, 
    _pconn: &Connection, 
    _run_id: i64
) {
    println!("[DECAY] Starte Modul M...");

    let open = |name: &str| -> BufWriter<File> {
        BufWriter::new(
            File::create(format!("{out_dir}/{name}"))
                .unwrap_or_else(|e| panic!("{name}: {e}"))
        )
    };

    let mut w1 = open("m1_edge_decay.csv");
    let mut w2 = open("m2_mae_mfe.csv");
    let mut w3 = open("m3_signal_persistence.csv");
    let mut w4 = open("m4_ofi_depth.csv");
    let mut w5 = open("m5_stability.csv");

    write!(w1, "ts,direction,spread_regime").unwrap();
    for dt in DECAY_HORIZONS_MS { write!(w1, ",ret_{dt}ms").unwrap(); }
    for dt in DECAY_HORIZONS_MS { write!(w1, ",hit_{dt}ms").unwrap(); }
    writeln!(w1).unwrap();

    writeln!(w2, "ts,direction,spread_regime,mae_bps,mfe_bps,hit_final,consecutive_count").unwrap();
    writeln!(w3, "consecutive_count,n_signals,n_hits,hit_rate,mean_ret_bps,activation_pct").unwrap();
    writeln!(w4, "level_depth,spread_regime,time_bucket_utc,vola_quartile,n_signals,hit_rate,mean_ret_bps,lift_vs_base").unwrap();
    writeln!(w5, "window_size,metric,n_windows,mean,std,cv").unwrap();

    let raw = common::load_ticks_raw(conn);
    if raw.len() < MIN_TICKS {
        println!("— {} Ticks (übersprungen)", raw.len());
        return;
    }
    let metrics = common::compute_metrics(&raw);

    run_m1_m2(&metrics, &mut w1, &mut w2);
    print!("M1+M2 ");
    
    run_m3_fn(&metrics, &mut w3);
    print!("M3 ");
    
    run_m4_fn(&metrics, &mut w4);
    print!("M4 ");
    
    run_m5_fn(&metrics, &mut w5);
    print!("M5 ");
    
    println!("✓");

    w1.flush().ok();
    w2.flush().ok();
    w3.flush().ok();
    w4.flush().ok();
    w5.flush().ok();
    println!("[DECAY] abgeschlossen → {out_dir}");
}


fn run_m1_m2(m: &[TickMetrics], w1: &mut BufWriter<File>, w2: &mut BufWriter<File>) {
    let n = m.len();
    if n < MIN_TICKS { return; }

    let abs_imb: Vec<f64> = m.iter().map(|t| t.imb_l1.abs()).collect();
    let abs_vel: Vec<f64> = m.iter().map(|t| t.vel_bps.abs()).collect();
    let q90_imb = percentile(&abs_imb, SIGNAL_QUANTILE);
    let q90_vel = percentile(&abs_vel, SIGNAL_QUANTILE);

    let spreads: Vec<f64> = m.iter().map(|t| t.spread).collect();
    let sp33 = percentile(&spreads, 33.0);
    let sp67 = percentile(&spreads, 67.0);
    let ts:   Vec<i64> = m.iter().map(|t| t.timestamp).collect();

    for (i, tick) in m.iter().enumerate() {
        if tick.imb_l1.abs() <= q90_imb { continue; }
        if tick.vel_bps.abs() <= q90_vel { continue; }
        let dir: f64 = match (tick.imb_l1 > 0.0, tick.vel_bps > 0.0) {
            (true,  true)  =>  1.0,
            (false, false) => -1.0,
            _              => continue,
        };
        let sr = spread_regime(tick.spread, sp33, sp67);

        let mut rets = [-9999.0f64; 8];
        let mut hits = [-1i8;       8];
        for (h, &dt) in DECAY_HORIZONS_MS.iter().enumerate() {
            if let Some(fi) = first_at_or_after(&ts, i + 1, tick.timestamp + dt) {
                let ret = (m[fi].mid - tick.mid) / tick.mid * 10_000.0 * dir;
                rets[h] = ret;
                hits[h] = if ret >= BEP_BPS { 1 } else { 0 };
            }
        }
        write!(w1, "{},{},{}", tick.timestamp, dir as i8, sr).unwrap();
        for r in &rets { write!(w1, ",{r:.4}").unwrap(); }
        for h in &hits { write!(w1, ",{h}").unwrap(); }
        writeln!(w1).unwrap();

        let end_ts = tick.timestamp + TAU_M2_MS;
        let mut mae = 0.0f64;
        let mut mfe = 0.0f64;
        let mut j = i + 1;
        while j < n && m[j].timestamp <= end_ts {
            let mv = (m[j].mid - tick.mid) / tick.mid * 10_000.0 * dir;
            if mv < 0.0 && mv.abs() > mae { mae = mv.abs(); }
            if mv > mfe { mfe = mv; }
            j += 1;
        }
        let hit_final: i8 = if j > i + 1 {
            let fin = (m[j - 1].mid - tick.mid) / tick.mid * 10_000.0 * dir;
            if fin >= BEP_BPS { 1 } else { 0 }
        } else { -1 };

        let mut consecutive: u32 = 0;
        let mut k = i + 1;
        while k < n && consecutive < CONSEC_MAX {
            let nt = &m[k];
            let ok = if dir > 0.0 {
                nt.imb_l1 > q90_imb && nt.vel_bps > q90_vel
            } else {
                nt.imb_l1 < -q90_imb && nt.vel_bps < -q90_vel
            };
            if ok { consecutive += 1; k += 1; } else { break; }
        }

        writeln!(w2, "{},{},{},{:.4},{:.4},{},{}",
            tick.timestamp, dir as i8, sr,
            mae, mfe, hit_final, consecutive
        ).unwrap();
    }
}

fn run_m3_fn(m: &[TickMetrics], w: &mut BufWriter<File>) {
    let n = m.len();
    if n < MIN_TICKS { return; }

    let abs_imb: Vec<f64> = m.iter().map(|t| t.imb_l1.abs()).collect();
    let abs_vel: Vec<f64> = m.iter().map(|t| t.vel_bps.abs()).collect();
    let q90_imb = percentile(&abs_imb, SIGNAL_QUANTILE);
    let q90_vel = percentile(&abs_vel, SIGNAL_QUANTILE);
    let ts:      Vec<i64> = m.iter().map(|t| t.timestamp).collect();

    let mut agg: HashMap<u32, (u64, u64, f64)> = HashMap::new();

    for (i, tick) in m.iter().enumerate() {
        if tick.imb_l1.abs() <= q90_imb { continue; }
        if tick.vel_bps.abs() <= q90_vel { continue; }
        let dir: f64 = match (tick.imb_l1 > 0.0, tick.vel_bps > 0.0) {
            (true,  true)  =>  1.0,
            (false, false) => -1.0,
            _              => continue,
        };

        let mut consecutive: u32 = 0;
        let mut k = i + 1;
        while k < n && consecutive < CONSEC_MAX {
            let nt = &m[k];
            let ok = if dir > 0.0 {
                nt.imb_l1 > q90_imb && nt.vel_bps > q90_vel
            } else {
                nt.imb_l1 < -q90_imb && nt.vel_bps < -q90_vel
            };
            if ok { consecutive += 1; k += 1; } else { break; }
        }

        if let Some(fi) = first_at_or_after(&ts, i + 1, tick.timestamp + TAU_OUTCOME_MS) {
            let ret = (m[fi].mid - tick.mid) / tick.mid * 10_000.0 * dir;
            let hit = u64::from(ret >= BEP_BPS);
            let e = agg.entry(consecutive).or_insert((0, 0, 0.0));
            e.0 += 1; e.1 += hit; e.2 += ret;
        }
    }

    let total: u64 = agg.values().map(|(n, _, _)| *n).sum();
    if total == 0 { return; }
    let mut rows: Vec<_> = agg.into_iter().collect();
    rows.sort_by_key(|(k, _)| *k);
    for (consec, (n, hits, sum_ret)) in rows {
        writeln!(w, "{},{},{},{:.4},{:.4},{:.2}",
            consec, n, hits,
            hits as f64 / n as f64,
            sum_ret / n as f64,
            n as f64 / total as f64 * 100.0
        ).unwrap();
    }
}

fn run_m4_fn(m: &[TickMetrics], w: &mut BufWriter<File>) {
    let n = m.len();
    if n < MIN_TICKS { return; }

    let imb_series: [Vec<f64>; 4] = [
        m.iter().map(|t| t.imb_l1).collect(),
        m.iter().map(|t| t.imb_l3).collect(),
        m.iter().map(|t| t.imb_l5).collect(),
        m.iter().map(|t| t.imb_l10).collect(),
    ];
    let thresholds: [f64; 4] = std::array::from_fn(|lv| {
        percentile(&imb_series[lv].iter().map(|v: &f64| v.abs()).collect::<Vec<_>>(), SIGNAL_QUANTILE)
    });

    let abs_vel: Vec<f64> = m.iter().map(|t| t.vel_bps.abs()).collect();
    let q90_vel = percentile(&abs_vel, SIGNAL_QUANTILE);

    let spreads: Vec<f64> = m.iter().map(|t| t.spread).collect();
    let sp33 = percentile(&spreads, 33.0);
    let sp67 = percentile(&spreads, 67.0);
    let volas: Vec<f64>  = m.iter().map(|t| t.vola_hz).collect();
    let vp25 = percentile(&volas, 25.0);
    let vp50 = percentile(&volas, 50.0);
    let vp75 = percentile(&volas, 75.0);
    let ts:   Vec<i64>   = m.iter().map(|t| t.timestamp).collect();

    let mut agg:  HashMap<(u8, u8, u8, u8), (u64, u64, f64)> = HashMap::new();
    let mut base: HashMap<(u8, u8, u8),     (u64, u64, f64)> = HashMap::new();

    for (i, tick) in m.iter().enumerate() {
        let sr  = spread_regime(tick.spread, sp33, sp67);
        let tb  = time_bucket(tick.hour_utc);
        let vq  = vola_quartile(tick.vola_hz, vp25, vp50, vp75);
        let tgt = tick.timestamp + TAU_OUTCOME_MS;
        let fi  = match first_at_or_after(&ts, i + 1, tgt) { Some(f) => f, None => continue };

        let base_dir: f64 = if tick.imb_l1 >= 0.0 { 1.0 } else { -1.0 };
        let base_ret = (m[fi].mid - tick.mid) / tick.mid * 10_000.0 * base_dir;
        let be = base.entry((sr, tb, vq)).or_insert((0, 0, 0.0));
        be.0 += u64::from(base_ret >= BEP_BPS); be.1 += 1; be.2 += base_ret;

        for (lv, &depth) in IMB_LEVELS.iter().enumerate() {
            let imb = imb_series[lv][i];
            if imb.abs() <= thresholds[lv]  { continue; }
            if tick.vel_bps.abs() <= q90_vel { continue; }
            let dir: f64 = match (imb > 0.0, tick.vel_bps > 0.0) {
                (true,  true)  =>  1.0,
                (false, false) => -1.0,
                _ => continue,
            };
            let ret = (m[fi].mid - tick.mid) / tick.mid * 10_000.0 * dir;
            let e = agg.entry((depth, sr, tb, vq)).or_insert((0, 0, 0.0));
            e.0 += u64::from(ret >= BEP_BPS); e.1 += 1; e.2 += ret;
        }
    }

    let mut rows: Vec<_> = agg.into_iter().collect();
    rows.sort_by_key(|((d, s, t, v), _)| (*d, *s, *t, *v));
    for ((depth, sr, tb, vq), (hits, total, sum_ret)) in rows {
        if total < M4_MIN_SIGNALS { continue; }
        let base_rate = base.get(&(sr, tb, vq))
            .map(|(bh, bt, _)| *bh as f64 / (*bt as f64).max(1.0))
            .unwrap_or(0.5);
        let hit_rate = hits as f64 / total as f64;
        let lift     = if base_rate > 1e-6 { hit_rate / base_rate } else { 0.0 };
        writeln!(w, "{},{},{},{},{},{:.4},{:.4},{:.3}",
            depth, sr, tb, vq, total,
            hit_rate, sum_ret / total as f64, lift
        ).unwrap();
    }
}

fn run_m5_fn(m: &[TickMetrics], w: &mut BufWriter<File>) {
    let n = m.len();
    if n < *STABILITY_WINDOWS.iter().min().unwrap() { return; }

    let stat_series: [(&str, Vec<f64>); 4] = [
        ("spread",      m.iter().map(|t| t.spread).collect()),
        ("ghost_ratio", m.iter().map(|t| t.ghost).collect()),
        ("abs_imb_l1",  m.iter().map(|t| t.imb_l1.abs()).collect()),
        ("vola_hz",     m.iter().map(|t| t.vola_hz).collect()),
    ];

    for &window in STABILITY_WINDOWS {
        if window > n { continue; }
        for (name, vals) in &stat_series {
            let mut sum: f64 = vals[..window].iter().sum();
            let mut rolling: Vec<f64> = Vec::with_capacity(n - window + 1);
            rolling.push(sum / window as f64);
            for i in window..n {
                sum += vals[i] - vals[i - window];
                rolling.push(sum / window as f64);
            }
            let cnt  = rolling.len() as f64;
            let mean = rolling.iter().sum::<f64>() / cnt;
            let var: f64 = rolling.iter().map(|v| (v - mean).powi(2)).sum::<f64>() / cnt;
            let std  = var.sqrt();
            let cv   = if mean.abs() > 1e-12 { std / mean.abs() } else { 0.0 };
            writeln!(w, "{},{},{},{:.6},{:.6},{:.6}",
                window, name, rolling.len(), mean, std, cv
            ).unwrap();
        }
    }
}
