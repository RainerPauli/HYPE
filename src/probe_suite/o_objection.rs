// HYPE/src/probe_suite/o_objection.rs
// Objection-Module O1–O7

use super::common::{
    self, TickMetrics, MIN_TICKS, SIGNAL_QUANTILE, BEP_BPS,
    first_at_or_after, percentile,
};
use rusqlite::Connection;
use std::collections::HashMap;
use std::fs::File;
use std::io::{BufWriter, Write};

const O1_HORIZONS_MS:    &[i64]  = &[30_000, 45_000, 60_000, 90_000, 120_000, 180_000, 300_000];
const O2_TAU_MS:         &[i64]  = &[30_000, 60_000, 120_000];
const O2_STOP_BPS:       &[f64]  = &[4.5, 9.0, 13.0];
const O2_MAX_HOLD_MS:    i64     = 300_000;
const O4_BUCKETS:        usize   = 8;
const O6_FIXED_DELAY_MS: i64     = 500;
const O7_WINDOWS_MS:     &[i64]  = &[200, 500, 1_000];
const TAU_OUTCOME_MS:    i64     = 10_000;

#[derive(Clone, Default)]
struct O2Cell { n: u64, n_pos: u64, sum_net: f64 }
impl O2Cell {
    fn record(&mut self, net: f64) {
        self.n += 1;
        if net > 0.0 { self.n_pos += 1; }
        self.sum_net += net;
    }
}

pub fn run_with_store(
    conn: &Connection, 
    out_dir: &str, 
    _pconn: &Connection, 
    _run_id: i64
) {
    println!("[OBJECTION] Starte Modul O...");

    let open = |name: &str| -> BufWriter<File> {
        BufWriter::new(
            File::create(format!("{out_dir}/{name}"))
                .unwrap_or_else(|e| panic!("{name}: {e}"))
        )
    };

    let mut w_o1r = open("o1_tau_raw.csv");
    let mut w_o1a = open("o1_tau_extended.csv");
    let mut w_o2  = open("o2_exit_simulation.csv");
    let mut w_o3  = open("o3_ghost_direction.csv");
    let mut w_o4  = open("o4_vola_shape.csv");
    let mut w_o5  = open("o5_signal_comparison.csv");
    let mut w_o6a = open("o6_persistence_timing.csv");
    let mut w_o6b = open("o6_fixed_delay_comparison.csv");
    let mut w_o7  = open("o7_maker_feasibility.csv");

    write!(w_o1r, "ts,direction").unwrap();
    for dt in O1_HORIZONS_MS { write!(w_o1r, ",ret_{dt}ms").unwrap(); }
    for dt in O1_HORIZONS_MS { write!(w_o1r, ",hit_{dt}ms").unwrap(); }
    writeln!(w_o1r).unwrap();

    writeln!(w_o1a, "horizon_ms,n_signals,hit_rate,mean_ret_bps").unwrap();
    writeln!(w_o2, "strategy,tau_ms,stop_bps,n,n_positive,hit_rate,mean_net_pnl_bps").unwrap();
    writeln!(w_o3, "ghost_bucket,n_signal,n_base,hit_rate,mean_ret_bps,lift").unwrap();
    writeln!(w_o4, "vola_lo,vola_hi,n_signal,n_base,hit_rate,mean_ret_bps,lift").unwrap();
    writeln!(w_o5, "signal_type,n_signals,hit_rate,mean_ret_bps,lift_vs_base").unwrap();
    writeln!(w_o6a, "percentile,delay_ms,n_confirmed").unwrap();
    writeln!(w_o6b, "filter_type,n_total,n_hits,hit_rate").unwrap();
    writeln!(w_o7, "refill_window_ms,n_signals,n_filled,refill_rate,post_fill_hit_rate,mean_post_fill_ret_bps").unwrap();

    let raw = common::load_ticks_raw(conn);
    if raw.len() < MIN_TICKS {
        println!("— {} Ticks (übersprungen)", raw.len());
        return;
    }
    let m = common::compute_metrics(&raw);

    run_o1(&m, &mut w_o1r, &mut w_o1a);
    print!("O1 ");
    
    run_o2(&m, &mut w_o2);
    print!("O2 ");
    
    run_o3(&m, &mut w_o3);
    print!("O3 ");
    
    run_o4(&m, &mut w_o4);
    print!("O4 ");
    
    run_o5(&m, &mut w_o5);
    print!("O5 ");
    
    run_o6(&m, &mut w_o6a, &mut w_o6b);
    print!("O6 ");
    
    run_o7(&m, &mut w_o7);
    print!("O7 ");
    
    println!("✓");

    w_o1r.flush().ok();
    w_o1a.flush().ok();
    w_o2.flush().ok();
    w_o3.flush().ok();
    w_o4.flush().ok();
    w_o5.flush().ok();
    w_o6a.flush().ok();
    w_o6b.flush().ok();
    w_o7.flush().ok();
    
    println!("[OBJECTION] abgeschlossen → {out_dir}");
}

fn signal_thresholds(m: &[TickMetrics]) -> (f64, f64) {
    let abs_imb: Vec<f64> = m.iter().map(|t| t.imb_l1.abs()).collect();
    let abs_vel: Vec<f64> = m.iter().map(|t| t.vel_bps.abs()).collect();
    (percentile(&abs_imb, SIGNAL_QUANTILE), percentile(&abs_vel, SIGNAL_QUANTILE))
}

fn signal_dir(tick: &TickMetrics, q_imb: f64, q_vel: f64) -> Option<f64> {
    if tick.imb_l1.abs() <= q_imb || tick.vel_bps.abs() <= q_vel { return None; }
    match (tick.imb_l1 > 0.0, tick.vel_bps > 0.0) {
        (true,  true)  => Some( 1.0),
        (false, false) => Some(-1.0),
        _              => None,
    }
}

fn run_o1(m: &[TickMetrics], w_raw: &mut BufWriter<File>, w_agg: &mut BufWriter<File>) {
    let (q_imb, q_vel) = signal_thresholds(m);
    let ts: Vec<i64> = m.iter().map(|t| t.timestamp).collect();
    let nh = O1_HORIZONS_MS.len();
    let mut agg: Vec<(u64, u64, f64)> = vec![(0, 0, 0.0); nh];

    for (i, tick) in m.iter().enumerate() {
        let dir = match signal_dir(tick, q_imb, q_vel) { Some(d) => d, None => continue };

        let mut rets = vec![f64::NAN; nh];
        let mut hits = vec![-1i8;     nh];
        for (h, &dt) in O1_HORIZONS_MS.iter().enumerate() {
            if let Some(fi) = first_at_or_after(&ts, i + 1, tick.timestamp + dt) {
                let ret = (m[fi].mid - tick.mid) / tick.mid * 10_000.0 * dir;
                rets[h] = ret;
                hits[h] = if ret >= BEP_BPS { 1 } else { 0 };
                agg[h].0 += hits[h].max(0) as u64;
                agg[h].1 += 1;
                agg[h].2 += ret;
            }
        }
        write!(w_raw, "{},{}", tick.timestamp, dir as i8).unwrap();
        for r in &rets {
            if r.is_nan() { write!(w_raw, ",NaN").unwrap(); }
            else          { write!(w_raw, ",{r:.4}").unwrap(); }
        }
        for h in &hits { write!(w_raw, ",{h}").unwrap(); }
        writeln!(w_raw).unwrap();
    }

    for (h, &dt) in O1_HORIZONS_MS.iter().enumerate() {
        let (hits, total, sum_ret) = agg[h];
        if total == 0 { continue; }
        writeln!(w_agg, "{},{},{:.4},{:.4}",
            dt, total,
            hits as f64 / total as f64,
            sum_ret / total as f64,
        ).unwrap();
    }
}

fn run_o2(m: &[TickMetrics], w: &mut BufWriter<File>) {
    let n = m.len();
    let (q_imb, q_vel) = signal_thresholds(m);
    let ts: Vec<i64> = m.iter().map(|t| t.timestamp).collect();
    let mut agg: HashMap<(u8, usize, usize), O2Cell> = HashMap::new();

    for (i, tick) in m.iter().enumerate() {
        let dir = match signal_dir(tick, q_imb, q_vel) { Some(d) => d, None => continue };

        let end_ts = tick.timestamp + O2_MAX_HOLD_MS;
        let window_start = i + 1;
        let mut window_end = window_start;
        while window_end < n && m[window_end].timestamp <= end_ts { window_end += 1; }
        if window_start >= window_end { continue; }

        let hold_ret = (m[window_end - 1].mid - tick.mid) / tick.mid * 10_000.0 * dir;
        agg.entry((3, 0, 0)).or_default().record(hold_ret - BEP_BPS);

        let mut stop_hit: Vec<Option<f64>> = vec![None; O2_STOP_BPS.len()];
        for k in window_start..window_end {
            let adverse = (m[k].mid - tick.mid) / tick.mid * 10_000.0 * dir;
            for (si, &stop) in O2_STOP_BPS.iter().enumerate() {
                if stop_hit[si].is_none() && adverse <= -stop {
                    stop_hit[si] = Some(adverse);
                }
            }
        }

        for (ti, &tau) in O2_TAU_MS.iter().enumerate() {
            let exit_ret = match first_at_or_after(&ts, window_start, tick.timestamp + tau) {
                Some(fi) if fi < window_end =>
                    (m[fi].mid - tick.mid) / tick.mid * 10_000.0 * dir,
                _ =>
                    (m[window_end - 1].mid - tick.mid) / tick.mid * 10_000.0 * dir,
            };
            agg.entry((0, ti, 0)).or_default().record(exit_ret - BEP_BPS);
        }

        for (si, _) in O2_STOP_BPS.iter().enumerate() {
            let exit_ret = stop_hit[si].unwrap_or_else(||
                (m[window_end - 1].mid - tick.mid) / tick.mid * 10_000.0 * dir
            );
            agg.entry((1, 0, si)).or_default().record(exit_ret - BEP_BPS);
        }

        for (ti, &tau) in O2_TAU_MS.iter().enumerate() {
            let tau_ts = tick.timestamp + tau;
            for (si, &stop) in O2_STOP_BPS.iter().enumerate() {
                let time_ret = match first_at_or_after(&ts, window_start, tau_ts) {
                    Some(fi) if fi < window_end =>
                        Some((m[fi].mid - tick.mid) / tick.mid * 10_000.0 * dir),
                    _ => None,
                };
                let stop_ret_opt = stop_hit[si];
                let exit_ret = match (stop_ret_opt, time_ret) {
                    (Some(sr), Some(tr)) => {
                        if sr <= -stop { sr } else { tr }
                    }
                    (Some(sr), None) => sr,
                    (None, Some(tr)) => tr,
                    (None, None) =>
                        (m[window_end - 1].mid - tick.mid) / tick.mid * 10_000.0 * dir,
                };
                agg.entry((2, ti, si)).or_default().record(exit_ret - BEP_BPS);
            }
        }
    }

    let strat_names = ["time_only", "stop_only", "combined", "hold_300s"];
    let mut rows: Vec<_> = agg.into_iter().collect();
    rows.sort_by_key(|((s, ti, si), _)| (*s, *ti, *si));
    for ((strat, ti, si), cell) in rows {
        if cell.n == 0 { continue; }
        let tau_ms   = if strat == 0 || strat == 2 { O2_TAU_MS.get(ti).copied().unwrap_or(0) } else { 0 };
        let stop_bps = if strat == 1 || strat == 2 { O2_STOP_BPS.get(si).copied().unwrap_or(0.0) } else { 0.0 };
        writeln!(w, "{},{},{},{},{},{:.4},{:.4}",
            strat_names[strat as usize], tau_ms, stop_bps,
            cell.n, cell.n_pos,
            cell.n_pos as f64 / cell.n as f64,
            cell.sum_net / cell.n as f64,
        ).unwrap();
    }
}

fn run_o3(m: &[TickMetrics], w: &mut BufWriter<File>) {
    let (q_imb, q_vel) = signal_thresholds(m);
    let ts: Vec<i64> = m.iter().map(|t| t.timestamp).collect();

    const GHOST_EDGES: [f64; 6] = [0.0, 0.1, 0.2, 0.4, 0.6, 1.001];
    let mut sig_agg:  [(u64, u64, f64); 5] = [(0,0,0.0); 5];
    let mut base_agg: (u64, u64, f64)      = (0, 0, 0.0);

    for (i, tick) in m.iter().enumerate() {
        let dir = match signal_dir(tick, q_imb, q_vel) { Some(d) => d, None => continue };
        let fi  = match first_at_or_after(&ts, i + 1, tick.timestamp + TAU_OUTCOME_MS) {
            Some(f) => f, None => continue,
        };
        let ret = (m[fi].mid - tick.mid) / tick.mid * 10_000.0 * dir;
        let hit = u64::from(ret >= BEP_BPS);

        base_agg.0 += hit; base_agg.1 += 1; base_agg.2 += ret;

        for b in 0..5 {
            if tick.ghost >= GHOST_EDGES[b] && tick.ghost < GHOST_EDGES[b + 1] {
                sig_agg[b].0 += hit; sig_agg[b].1 += 1; sig_agg[b].2 += ret;
            }
        }
    }

    let base_rate = if base_agg.1 > 0 { base_agg.0 as f64 / base_agg.1 as f64 } else { 0.5 };
    for b in 0..5 {
        let (hits, total, sum_ret) = sig_agg[b];
        if total == 0 { continue; }
        let hr   = hits as f64 / total as f64;
        let lift = if base_rate > 1e-6 { hr / base_rate } else { 0.0 };
        let bucket_label = format!("{:.1}-{:.1}", GHOST_EDGES[b], GHOST_EDGES[b+1].min(1.0));
        writeln!(w, "{},{},{},{:.4},{:.4},{:.3}",
            bucket_label,
            total, base_agg.1, hr,
            sum_ret / total as f64, lift
        ).unwrap();
    }
}

fn run_o4(m: &[TickMetrics], w: &mut BufWriter<File>) {
    let (q_imb, q_vel) = signal_thresholds(m);
    let ts: Vec<i64> = m.iter().map(|t| t.timestamp).collect();

    let mut volas: Vec<f64> = m.iter().map(|t| t.vola_hz).filter(|&v| v > 0.0).collect();
    volas.sort_by(|a: &f64, b: &f64| a.partial_cmp(b).unwrap());
    if volas.is_empty() { return; }
    let p5  = volas[(volas.len() as f64 * 0.05) as usize];
    let p95 = volas[(volas.len() as f64 * 0.95).min(volas.len() as f64 - 1.0) as usize];
    if p95 <= p5 { return; }
    let edges: Vec<f64> = (0..=O4_BUCKETS).map(|i| {
        p5 * ((p95 / p5).ln() * i as f64 / O4_BUCKETS as f64).exp()
    }).collect();

    let mut sig_agg:  Vec<(u64, u64, f64)> = vec![(0,0,0.0); O4_BUCKETS];
    let mut base_agg: (u64, u64, f64) = (0, 0, 0.0);

    for (i, tick) in m.iter().enumerate() {
        let dir = match signal_dir(tick, q_imb, q_vel) { Some(d) => d, None => continue };
        let fi  = match first_at_or_after(&ts, i + 1, tick.timestamp + TAU_OUTCOME_MS) {
            Some(f) => f, None => continue,
        };
        let ret = (m[fi].mid - tick.mid) / tick.mid * 10_000.0 * dir;
        let hit = u64::from(ret >= BEP_BPS);
        base_agg.0 += hit; base_agg.1 += 1; base_agg.2 += ret;

        for b in 0..O4_BUCKETS {
            if tick.vola_hz >= edges[b] && tick.vola_hz < edges[b + 1] {
                sig_agg[b].0 += hit; sig_agg[b].1 += 1; sig_agg[b].2 += ret;
            }
        }
    }

    let base_rate = if base_agg.1 > 0 { base_agg.0 as f64 / base_agg.1 as f64 } else { 0.5 };
    for b in 0..O4_BUCKETS {
        let (hits, total, sum_ret) = sig_agg[b];
        if total == 0 { continue; }
        let hr   = hits as f64 / total as f64;
        let lift = if base_rate > 1e-6 { hr / base_rate } else { 0.0 };
        writeln!(w, "{:.6},{:.6},{},{},{:.4},{:.4},{:.3}",
            edges[b], edges[b+1],
            total, base_agg.1, hr,
            sum_ret / total as f64, lift
        ).unwrap();
    }
}

fn run_o5(m: &[TickMetrics], w: &mut BufWriter<File>) {
    let ts: Vec<i64> = m.iter().map(|t| t.timestamp).collect();
    let abs_vel: Vec<f64> = m.iter().map(|t| t.vel_bps.abs()).collect();
    let q_vel = percentile(&abs_vel, SIGNAL_QUANTILE);

    let q_l1 = percentile(&m.iter().map(|t| t.imb_l1.abs()).collect::<Vec<_>>(), SIGNAL_QUANTILE);
    let q_l3 = percentile(&m.iter().map(|t| t.imb_l3.abs()).collect::<Vec<_>>(), SIGNAL_QUANTILE);
    let q_l10= percentile(&m.iter().map(|t| t.imb_l10.abs()).collect::<Vec<_>>(), SIGNAL_QUANTILE);
    let q_ml = percentile(&m.iter().map(|t| t.mlofi_exp.abs()).collect::<Vec<_>>(), SIGNAL_QUANTILE);

    let mut agg = [("imb_l1", q_l1, 0u64, 0u64, 0.0f64),
                   ("imb_l3", q_l3, 0, 0, 0.0),
                   ("imb_l10",q_l10, 0, 0, 0.0),
                   ("mlofi_exp", q_ml, 0, 0, 0.0)];
    let mut base: (u64, u64, f64) = (0, 0, 0.0);

    for (i, tick) in m.iter().enumerate() {
        let fi = match first_at_or_after(&ts, i + 1, tick.timestamp + TAU_OUTCOME_MS) {
            Some(f) => f, None => continue,
        };
        let base_dir: f64 = if tick.imb_l1 >= 0.0 { 1.0 } else { -1.0 };
        let base_ret = (m[fi].mid - tick.mid) / tick.mid * 10_000.0 * base_dir;
        base.0 += u64::from(base_ret >= BEP_BPS); base.1 += 1; base.2 += base_ret;

        if tick.vel_bps.abs() <= q_vel { continue; }

        let vals = [tick.imb_l1, tick.imb_l3, tick.imb_l10, tick.mlofi_exp];
        for (si, (_, thr, ref mut hits, ref mut total, ref mut sum)) in agg.iter_mut().enumerate() {
            let v = vals[si];
            if v.abs() <= *thr { continue; }
            let dir: f64 = match (v > 0.0, tick.vel_bps > 0.0) {
                (true,  true)  =>  1.0,
                (false, false) => -1.0,
                _ => continue,
            };
            let ret = (m[fi].mid - tick.mid) / tick.mid * 10_000.0 * dir;
            *hits  += u64::from(ret >= BEP_BPS);
            *total += 1;
            *sum   += ret;
        }
    }

    let base_rate = if base.1 > 0 { base.0 as f64 / base.1 as f64 } else { 0.5 };
    for (name, _, hits, total, sum_ret) in &agg {
        if *total == 0 { continue; }
        let hr   = *hits as f64 / *total as f64;
        let lift = if base_rate > 1e-6 { hr / base_rate } else { 0.0 };
        writeln!(w, "{},{},{:.4},{:.4},{:.3}",
            name, total, hr, sum_ret / *total as f64, lift
        ).unwrap();
    }
}

fn run_o6(m: &[TickMetrics], w_a: &mut BufWriter<File>, w_b: &mut BufWriter<File>) {
    let n = m.len();
    let (q_imb, q_vel) = signal_thresholds(m);
    let ts: Vec<i64> = m.iter().map(|t| t.timestamp).collect();

    let mut delays: Vec<i64> = Vec::new();
    let mut raw_hits:  u64 = 0;
    let mut raw_total: u64 = 0;
    let mut del_hits:  u64 = 0;
    let mut del_total: u64 = 0;

    for (i, tick) in m.iter().enumerate() {
        let dir = match signal_dir(tick, q_imb, q_vel) { Some(d) => d, None => continue };
        raw_total += 1;

        if let Some(fi) = first_at_or_after(&ts, i + 1, tick.timestamp + TAU_OUTCOME_MS) {
            let ret = (m[fi].mid - tick.mid) / tick.mid * 10_000.0 * dir;
            if ret >= BEP_BPS { raw_hits += 1; }
        }

        let mut confirm_ts: Option<i64> = None;
        for k in i + 1..n.min(i + 100) {
            let nt = &m[k];
            let ok = if dir > 0.0 {
                nt.imb_l1 > q_imb && nt.vel_bps > q_vel
            } else {
                nt.imb_l1 < -q_imb && nt.vel_bps < -q_vel
            };
            if ok { confirm_ts = Some(nt.timestamp); break; }
        }
        if let Some(cts) = confirm_ts {
            delays.push(cts - tick.timestamp);
        }

        let delayed_entry_ts = tick.timestamp + O6_FIXED_DELAY_MS;
        if let Some(di) = first_at_or_after(&ts, i + 1, delayed_entry_ts) {
            let outcome_ts = m[di].timestamp + TAU_OUTCOME_MS;
            if let Some(fi) = first_at_or_after(&ts, di + 1, outcome_ts) {
                del_total += 1;
                let ret = (m[fi].mid - m[di].mid) / m[di].mid * 10_000.0 * dir;
                if ret >= BEP_BPS { del_hits += 1; }
            }
        }
    }

    if !delays.is_empty() {
        delays.sort_unstable();
        for p in [10u8, 25, 50, 75, 90, 95] {
            let idx = ((p as f64 / 100.0) * (delays.len() - 1) as f64) as usize;
            writeln!(w_a, "{},{},{}", p, delays[idx], delays.len()).unwrap();
        }
    }

    if raw_total > 0 {
        writeln!(w_b, "raw,{},{},{:.4}",
            raw_total, raw_hits, raw_hits as f64 / raw_total as f64).unwrap();
    }
    if del_total > 0 {
        writeln!(w_b, "fixed_{}ms,{},{},{:.4}",
            O6_FIXED_DELAY_MS, del_total, del_hits,
            del_hits as f64 / del_total as f64).unwrap();
    }
}

fn run_o7(m: &[TickMetrics], w: &mut BufWriter<File>) {
    let n = m.len();
    let (q_imb, q_vel) = signal_thresholds(m);
    let mut agg: Vec<(u64, u64, u64, f64)> = vec![(0,0,0,0.0); O7_WINDOWS_MS.len()];

    for (i, tick) in m.iter().enumerate() {
        let dir = match signal_dir(tick, q_imb, q_vel) { Some(d) => d, None => continue };
        for (wi, &window_ms) in O7_WINDOWS_MS.iter().enumerate() {
            agg[wi].0 += 1;
            let end_ts = tick.timestamp + window_ms;
            let mut filled = false;
            let mut j = i + 1;
            while j < n && m[j].timestamp <= end_ts {
                let mv = (m[j].mid - tick.mid) / tick.mid * 10_000.0 * dir;
                if mv < -1.0 { filled = true; break; } 
                j += 1;
            }
            if !filled { continue; }
            agg[wi].1 += 1;
            if j < n {
                let post_ts = m[j].timestamp + TAU_OUTCOME_MS;
                let mut k = j + 1;
                while k < n && m[k].timestamp < post_ts { k += 1; }
                if k < n {
                    let post_ret = (m[k].mid - m[j].mid) / m[j].mid * 10_000.0 * dir;
                    if post_ret >= BEP_BPS { agg[wi].2 += 1; }
                    agg[wi].3 += post_ret;
                }
            }
        }
    }

    for (wi, &window_ms) in O7_WINDOWS_MS.iter().enumerate() {
        let (ns, nf, nh, sr) = agg[wi];
        if ns == 0 { continue; }
        writeln!(w, "{},{},{},{:.4},{:.4},{:.4}",
            window_ms, ns, nf,
            nf as f64 / ns as f64,
            if nf > 0 { nh as f64 / nf as f64 } else { 0.0 },
            if nf > 0 { sr / nf as f64 } else { 0.0 },
        ).unwrap();
    }
}
