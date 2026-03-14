// HYPE/src/probe_suite/a_orderflow.rs
// Orderflow-Module A-D - HYPE Optimized

use rusqlite::{Connection, params};
use std::collections::HashMap;
use std::fs::File;
use std::io::{BufRead, BufReader, BufWriter, Write};

const TAU_HORIZONS_MS: &[i64] = &[
    2_000,4_000,6_000,8_000,10_000,12_000,15_000,20_000,25_000,30_000,
    35_000,40_000,45_000,50_000,55_000,60_000,
    70_000,80_000,90_000,105_000,120_000,
    150_000,180_000,240_000,300_000,360_000,420_000,480_000,540_000,600_000,
];

const DECAY_VALUES: &[f64] = &[0.1, 0.2, 0.3, 0.5, 0.7, 1.0];
const VEL_THRESHOLD: f64 = 1.50;
const MID_MATCH_TOLERANCE_MS: i64 = 2_000;
const SHAPE_NAMES: &[&str] = &["steep_bid_flat_ask","flat_bid_steep_ask","sym_thin","sym_thick","neutral"];

struct SignalRow {
    t0_ms:          i64,
    mid_price:      f64,
    ofi:            f64,
    imb_l1:         f64,
    imb_l5:         f64,
    book_slope_bid: f64,
    book_slope_ask: f64,
    book_depth:     f64,
    is_long:        bool,
}

struct BookLevel20 {
    bid_sz: [f64; 20],
    ask_sz: [f64; 20],
}

impl BookLevel20 {
    fn imb(&self, level: usize) -> f64 {
        let i = level - 1;
        let b = self.bid_sz[i]; let a = self.ask_sz[i];
        let d = b + a;
        if d < 1e-15 { 0.0 } else { (b - a) / d }
    }
    fn mlofi_exp(&self, decay: f64) -> f64 {
        (1..=20usize).map(|k| (-decay * (k as f64 - 1.0)).exp() * self.imb(k)).sum()
    }
    fn bid_depth_l5(&self) -> f64 { self.bid_sz[0..5].iter().sum() }
    fn ask_depth_l5(&self) -> f64 { self.ask_sz[0..5].iter().sum() }
    fn depth_asymmetry_l5(&self) -> f64 {
        let b = self.bid_depth_l5();
        let a = self.ask_depth_l5();
        if a > 1e-9 { (b / a).clamp(0.0, 10.0) } else { 1.0 }
    }
}

#[derive(Default)]
struct RetStats { rets: Vec<f64> }
impl RetStats {
    fn push(&mut self, r: f64) { self.rets.push(r); }
    fn n(&self) -> usize { self.rets.len() }
    fn mean(&self) -> f64 {
        if self.rets.is_empty() { return 0.0; }
        self.rets.iter().sum::<f64>() / self.rets.len() as f64
    }
    fn hit_rate(&self) -> f64 {
        if self.rets.is_empty() { return 0.0; }
        self.rets.iter().filter(|&&r| r > 0.0).count() as f64 / self.rets.len() as f64
    }
    fn percentiles(&self) -> (f64, f64, f64) {
        if self.rets.is_empty() { return (0.0, 0.0, 0.0); }
        let mut s = self.rets.clone();
        s.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
        let n = s.len();
        (s[n / 4], s[n / 2], s[(n * 3) / 4])
    }
}

fn q90_abs(vals: &[f64]) -> f64 {
    if vals.is_empty() { return 0.0; }
    let mut v: Vec<f64> = vals.iter().map(|x| x.abs()).collect();
    v.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    v[((v.len() as f64 * 0.90) as usize).min(v.len() - 1)]
}

fn pct(vals: &[f64], p: f64) -> f64 {
    if vals.is_empty() { return 0.0; }
    let mut v = vals.to_vec();
    v.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    v[((v.len() as f64 * p) as usize).min(v.len() - 1)]
}

fn nearest_val(sorted: &[(i64, f64)], target: i64, tol: i64) -> Option<f64> {
    if sorted.is_empty() { return None; }
    let pos = sorted.partition_point(|&(ts, _)| ts < target);
    let mut best: Option<(i64, f64)> = None;
    for idx in [pos.wrapping_sub(1), pos] {
        if let Some(&(ts, v)) = sorted.get(idx) {
            let d = (ts - target).abs();
            if d <= tol && best.map_or(true, |(bd, _)| d < bd) {
                best = Some((d, v));
            }
        }
    }
    best.map(|(_, v)| v)
}

fn load_shlong_csv(shlong_csv: &str) -> (f64, Vec<SignalRow>) {
    println!("  [shlong] Pass 1: OFI-Verteilung …");
    let mut ofis: Vec<f64> = Vec::new();
    {
        let file = match File::open(shlong_csv) {
            Ok(f) => f,
            Err(_) => {
                println!("⚠️ shlong_results.csv nicht gefunden.");
                return (0.0, Vec::new());
            }
        };
        let f = BufReader::new(file);
        let mut lines = f.lines();
        let hdr = lines.next().expect("CSV leer").expect("Header-Lesen");
        let headers: Vec<String> = hdr.split(',').map(|h| h.trim().to_string()).collect();
        let c_ofi = headers.iter().position(|h| h == "ofi").expect("Spalte 'ofi' fehlt");
        for line in lines.flatten() {
            let flds: Vec<&str> = line.split(',').collect();
            if flds.len() <= c_ofi { continue; }
            ofis.push(flds[c_ofi].trim().parse().unwrap_or(0.0));
        }
    }
    let ofi_thr = q90_abs(&ofis);
    println!("  [shlong]   HYPE ofi_thr={:.4}", ofi_thr);

    println!("  [shlong] Pass 2: Signale …");
    let mut signals: Vec<SignalRow> = Vec::new();
    let (mut n_long, mut n_short) = (0usize, 0usize);
    {
        let f = BufReader::new(File::open(shlong_csv).unwrap());
        let mut lines = f.lines();
        let hdr = lines.next().unwrap().unwrap();
        let headers: Vec<String> = hdr.split(',').map(|h| h.trim().to_string()).collect();
        let col = |n: &str| headers.iter().position(|h| h == n).unwrap_or_else(|| panic!("Spalte '{n}' fehlt"));
        let (c_t0, c_mid, c_ofi, c_vel) = (col("ts_ms"), col("mid_price"), col("ofi"), col("vel_raw"));
        let (c_il1, c_il5, c_slb, c_sla) = (col("imb_l1"), col("imb_l5"), col("book_slope_bid"), col("book_slope_ask"));
        let max_c = [c_t0,c_mid,c_ofi,c_vel,c_il1,c_il5,c_slb,c_sla].iter().copied().max().unwrap();

        for line in lines.flatten() {
            let flds: Vec<&str> = line.split(',').collect();
            if flds.len() <= max_c { continue; }
            let ofi: f64 = flds[c_ofi].trim().parse().unwrap_or(0.0);
            let vel: f64 = flds[c_vel].trim().parse().unwrap_or(0.0);
            let is_long  = ofi >  ofi_thr && vel >  VEL_THRESHOLD;
            let is_short = ofi < -ofi_thr && vel < -VEL_THRESHOLD;
            if !is_long && !is_short { continue; }
            if is_long { n_long += 1; } else { n_short += 1; }
            let p = |c: usize| -> f64 { flds[c].trim().parse().unwrap_or(0.0) };
            signals.push(SignalRow {
                t0_ms: flds[c_t0].trim().parse().unwrap_or(0),
                mid_price: p(c_mid), ofi,
                imb_l1: p(c_il1), imb_l5: p(c_il5),
                book_slope_bid: p(c_slb), book_slope_ask: p(c_sla),
                book_depth: 0.0, // Not used strictly in HYPE currently unless needed
                is_long,
            });
        }
    }
    println!("  [shlong] {} Long + {} Short = {} Signale gesamt", n_long, n_short, n_long + n_short);
    (ofi_thr, signals)
}

fn load_mid_series(conn: &Connection, min_ts: i64, max_ts: i64) -> Vec<(i64, f64)> {
    let mut stmt = conn.prepare(
        "SELECT timestamp, mid FROM l2_book 
         WHERE timestamp>=?1 AND timestamp<=?2 
         ORDER BY timestamp DESC"
    ).unwrap();
    let mut rows: Vec<(i64, f64)> = stmt
        .query_map(params![min_ts, max_ts], |row| {
            Ok((row.get::<_,i64>(0)?, row.get::<_,f64>(1)?))
        }).unwrap().filter_map(|r| r.ok()).collect();
    rows.reverse(); rows
}

fn load_book_series(conn: &Connection, min_ts: i64, max_ts: i64) -> Vec<(i64, BookLevel20)> {
    let b_sz: String = (1..=20).map(|i| format!("b{i}_sz")).collect::<Vec<_>>().join(", ");
    let a_sz: String = (1..=20).map(|i| format!("a{i}_sz")).collect::<Vec<_>>().join(", ");
    let q = format!(
        "SELECT timestamp, {b_sz}, {a_sz} FROM l2_book 
         WHERE timestamp>=?1 AND timestamp<=?2 ORDER BY timestamp DESC"
    );
    let mut stmt = conn.prepare(&q).unwrap();
    let mut rows: Vec<(i64, BookLevel20)> = stmt.query_map(params![min_ts, max_ts], |row| {
        let ts: i64 = row.get(0)?;
        let mut bid_sz = [0.0f64; 20]; let mut ask_sz = [0.0f64; 20];
        for i in 0..20usize {
            bid_sz[i] = row.get::<_,f64>(1  + i).unwrap_or(0.0);
            ask_sz[i] = row.get::<_,f64>(21 + i).unwrap_or(0.0);
        }
        Ok((ts, BookLevel20 { bid_sz, ask_sz }))
    }).unwrap().filter_map(|r| r.ok()).collect();
    rows.reverse(); rows
}

pub fn run_with_store(
    conn: &Connection, 
    shlong_csv: &str, 
    out_dir: &str, 
    _pconn: &Connection, 
    _run_id: i64
) {
    println!("[ORDERFLOW] Starte Modul A...");

    let (_ofi_thr, signals) = load_shlong_csv(shlong_csv);
    let total: usize = signals.len();
    println!("  Gesamt-Signale: {total}");

    let open = |name: &str| -> BufWriter<File> {
        BufWriter::new(File::create(format!("{out_dir}/{name}"))
            .unwrap_or_else(|e| panic!("{name}: {e}")))
    };

    std::fs::create_dir_all(out_dir).unwrap();
    let mut w_a_fine  = open("tau_fine.csv");
    let mut w_a_peaks = open("tau_peaks.csv");
    let mut w_b_lvl   = open("book_levels.csv");
    let mut w_b_decay = open("decay_sensitivity.csv");
    let mut w_b_asym  = open("asymmetry.csv");
    let mut w_b_full  = open("book_full.csv");
    let mut w_d_shape = open("book_shape.csv");

    writeln!(w_a_fine, "direction,horizon_ms,n,hit_rate,mean_ret,median_ret,p25,p75").unwrap();
    writeln!(w_a_peaks, "direction,peak_tau_ms,peak_mean_ret,zerfall_tau_ms").unwrap();
    writeln!(w_b_lvl, "level,lift,hit_rate,n").unwrap();
    writeln!(w_b_decay, "decay,lift,hit_rate,threshold_used").unwrap();
    writeln!(w_b_asym, "direction,n,lift,hit_rate").unwrap();
    writeln!(w_b_full, "signal_type,n,lift,hit_rate,mean_ret").unwrap();
    writeln!(w_d_shape, "shape_type,direction,n,lift,hit_rate,mean_ret").unwrap();

    if signals.is_empty() {
        println!("  HYPE — keine Signale");
        return;
    }

    let min_ts = signals.iter().map(|s| s.t0_ms).min().unwrap();
    let max_ts = signals.iter().map(|s| s.t0_ms).max().unwrap()
        + TAU_HORIZONS_MS.last().copied().unwrap_or(600_000) + 5_000;

    let mid = load_mid_series(conn, min_ts, max_ts);
    run_module_a(&signals, &mid, &mut w_a_fine, &mut w_a_peaks);

    let books = load_book_series(conn, min_ts, max_ts);
    run_module_b(&signals, &books, &mut w_b_lvl, &mut w_b_decay, &mut w_b_asym, &mut w_b_full);

    run_module_d(&signals, &mut w_d_shape);
    
    println!("  HYPE ✓");

    w_a_fine.flush().ok();
    w_a_peaks.flush().ok();
    w_b_lvl.flush().ok();
    w_b_decay.flush().ok();
    w_b_asym.flush().ok();
    w_b_full.flush().ok();
    w_d_shape.flush().ok();
    println!("[ORDERFLOW] abgeschlossen → {out_dir}");
}

fn run_module_a(signals: &[SignalRow], mid_series: &[(i64, f64)],
                w_fine: &mut BufWriter<File>, w_peaks: &mut BufWriter<File>)
{
    for (dir_name, is_long_dir) in [("long", true), ("short", false)] {
        let dir_sigs: Vec<&SignalRow> = signals.iter().filter(|s| s.is_long == is_long_dir).collect();
        if dir_sigs.is_empty() { continue; }

        let mut stats: Vec<(i64, RetStats)> = TAU_HORIZONS_MS.iter().map(|&h| (h, RetStats::default())).collect();
        for sig in &dir_sigs {
            if sig.mid_price < 1e-15 { continue; }
            for (h_ms, acc) in &mut stats {
                if let Some(mid_fut) = nearest_val(mid_series, sig.t0_ms + *h_ms, MID_MATCH_TOLERANCE_MS) {
                    let raw = (mid_fut - sig.mid_price) / sig.mid_price * 10_000.0;
                    acc.push(if is_long_dir { raw } else { -raw });
                }
            }
        }

        let mut mean_rets: Vec<(i64, f64)> = Vec::new();
        for (h_ms, acc) in &stats {
            if acc.n() < 10 { continue; }
            let (p25, med, p75) = acc.percentiles();
            writeln!(w_fine, "{},{},{},{:.4},{:.4},{:.4},{:.4},{:.4}",
                dir_name, h_ms, acc.n(),
                acc.hit_rate(), acc.mean(), med, p25, p75
            ).unwrap();
            mean_rets.push((*h_ms, acc.mean()));
        }

        if let Some(&(peak_tau, peak_ret)) = mean_rets.iter()
            .max_by(|a, b| a.1.partial_cmp(&b.1).unwrap_or(std::cmp::Ordering::Equal))
        {
            let zerfall = mean_rets.iter()
                .find(|&&(h, r)| h > peak_tau && r < peak_ret / 2.0)
                .map(|&(h, _)| h)
                .unwrap_or(mean_rets.last().map(|&(h,_)| h).unwrap_or(0));
            writeln!(w_peaks, "{},{},{:.4},{}", dir_name, peak_tau, peak_ret, zerfall).unwrap();
        }
    }
}

fn run_module_b(signals: &[SignalRow], books: &[(i64, BookLevel20)],
                w_lvl: &mut BufWriter<File>, w_decay: &mut BufWriter<File>,
                w_asym: &mut BufWriter<File>, w_full: &mut BufWriter<File>)
{
    if books.is_empty() { return; }

    let mut base_stats = RetStats::default();
    let mut level_stats: Vec<RetStats> = (0..20).map(|_| RetStats::default()).collect();
    let mut decay_stats: Vec<RetStats> = DECAY_VALUES.iter().map(|_| RetStats::default()).collect();
    let mut asym_stats: [RetStats; 2] = [RetStats::default(), RetStats::default()];
    let mut interaction_stats: [RetStats; 2] = [RetStats::default(), RetStats::default()];
    let mut base_interaction = RetStats::default();

    for sig in signals {
        let book = {
            let pos = books.partition_point(|&(ts, _)| ts < sig.t0_ms);
            if pos >= books.len() { continue; }
            &books[pos].1
        };
        let dir: f64 = if sig.is_long { 1.0 } else { -1.0 };
        let imb_l1_post = book.imb(1);
        let ret_proxy = imb_l1_post * dir * 10.0;
        base_stats.push(ret_proxy);

        for lv in 0..20 {
            level_stats[lv].push(book.imb(lv + 1) * dir);
        }
        for (di, &decay) in DECAY_VALUES.iter().enumerate() {
            let thr_val = book.mlofi_exp(decay);
            decay_stats[di].push(thr_val * dir);
        }
        let asym_idx = if sig.is_long { 0 } else { 1 };
        let depth_asym = book.depth_asymmetry_l5();
        let asym_signal = if sig.is_long { depth_asym } else { 1.0 / depth_asym.max(0.1) };
        asym_stats[asym_idx].push(asym_signal - 1.0);

        let consistent = sig.imb_l1 * sig.imb_l5 > 0.0;
        base_interaction.push(ret_proxy);
        interaction_stats[usize::from(consistent)].push(ret_proxy);
    }

    let base_hr = base_stats.hit_rate();
    for (lv, acc) in level_stats.iter().enumerate() {
        if acc.n() < 10 { continue; }
        let lift = if base_hr > 1e-6 { acc.hit_rate() / base_hr } else { 0.0 };
        writeln!(w_lvl, "{},{:.3},{:.4},{}", lv+1, lift, acc.hit_rate(), acc.n()).unwrap();
    }

    for (di, acc) in decay_stats.iter().enumerate() {
        if acc.n() < 10 { continue; }
        let lift = if base_hr > 1e-6 { acc.hit_rate() / base_hr } else { 0.0 };
        writeln!(w_decay, "{},{:.3},{:.4},{:.4}",
            DECAY_VALUES[di], lift, acc.hit_rate(), DECAY_VALUES[di]).unwrap();
    }

    for (dir_name, acc) in [("long", &asym_stats[0]), ("short", &asym_stats[1])] {
        if acc.n() < 10 { continue; }
        let lift = if base_hr > 1e-6 { acc.hit_rate() / base_hr } else { 0.0 };
        writeln!(w_asym, "{},{},{:.3},{:.4}", dir_name, acc.n(), lift, acc.hit_rate()).unwrap();
    }

    for (label, acc) in [("consistent", &interaction_stats[1]), ("inconsistent", &interaction_stats[0])] {
        if acc.n() < 10 { continue; }
        let lift = if base_hr > 1e-6 { acc.hit_rate() / base_hr } else { 0.0 };
        writeln!(w_full, "{},{},{:.3},{:.4},{:.4}",
            label, acc.n(), lift, acc.hit_rate(), acc.mean()).unwrap();
    }
}

fn run_module_d(signals: &[SignalRow], w: &mut BufWriter<File>) {
    if signals.is_empty() { return; }

    let sb: Vec<f64> = signals.iter().map(|s| s.book_slope_bid).collect();
    let sa: Vec<f64> = signals.iter().map(|s| s.book_slope_ask).collect();
    let bd: Vec<f64> = signals.iter().map(|s| s.book_depth).collect();
    let diffs: Vec<f64> = signals.iter()
        .map(|s| (s.book_slope_bid - s.book_slope_ask).abs()).collect();

    let sb_p75 = pct(&sb, 0.75); let sb_p25 = pct(&sb, 0.25);
    let sa_p75 = pct(&sa, 0.75); let sa_p25 = pct(&sa, 0.25);
    let bd_p25 = pct(&bd, 0.25); let bd_p75 = pct(&bd, 0.75);
    let diff_med = pct(&diffs, 0.50);

    let mut stats: HashMap<(usize, bool), RetStats> = HashMap::new();
    let mut base:  HashMap<bool, RetStats> = HashMap::new();

    for sig in signals {
        let shape =
            if sig.book_slope_bid > sb_p75 && sig.book_slope_ask < sa_p25 { 0 }
            else if sig.book_slope_bid < sb_p25 && sig.book_slope_ask > sa_p75 { 1 }
            else if sig.book_depth < bd_p25 { 2 }
            else if sig.book_depth > bd_p75
                 && (sig.book_slope_bid - sig.book_slope_ask).abs() < diff_med { 3 }
            else { 4 };

        let hit = (sig.is_long && sig.ofi > 0.0) || (!sig.is_long && sig.ofi < 0.0);
        let r = if hit { 1.0 } else { -1.0 };
        stats.entry((shape, sig.is_long)).or_default().push(r);
        base.entry(sig.is_long).or_default().push(r);
    }

    let bhr_long  = base.get(&true).map(|a| a.hit_rate()).unwrap_or(0.5);
    let bhr_short = base.get(&false).map(|a| a.hit_rate()).unwrap_or(0.5);

    for shape in 0..5 {
        for (dir_name, is_long_dir) in [("long", true), ("short", false)] {
            let acc = match stats.get(&(shape, is_long_dir)) {
                Some(a) if a.n() >= 5 => a, _ => continue,
            };
            let base_hr = if is_long_dir { bhr_long } else { bhr_short };
            writeln!(w, "{},{},{},{:.4},{:.4},{:.4}",
                SHAPE_NAMES[shape], dir_name, acc.n(),
                acc.hit_rate() / base_hr.max(1e-6), acc.hit_rate(), acc.mean()
            ).unwrap();
        }
    }
}
