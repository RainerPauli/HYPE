// HYPE/src/probe_suite/common.rs
// HYPE-specific probe suite common utilities

use rusqlite::Connection;

// ── Globale Konstanten ─────────────────────────────────────────────────────────
pub const MIN_TICKS:       usize = 600;
pub const VOLA_WINDOW:     usize = 20;
pub const SIGNAL_QUANTILE: f64   = 90.0;
pub const BEP_BPS:         f64   = 9.0;
pub const HYPE_DB_PATH:    &str  = "data/hype.db";

// ── Kern-Datenstrukturen ───────────────────────────────────────────────────────
#[derive(Debug, Clone)]
pub struct RawTick {
    pub timestamp: i64,
    pub mid:       f64,
    pub spread:    f64,
    pub ofi:       f64,       // from DB
    pub b_px:      [f64; 20],
    pub b_sz:      [f64; 20],
    pub a_px:      [f64; 20],
    pub a_sz:      [f64; 20],
}

#[derive(Debug, Clone)]
pub struct TickMetrics {
    pub timestamp: i64,
    pub mid:       f64,
    pub spread:    f64,
    pub imb_l1:    f64,
    pub imb_l3:    f64,
    pub imb_l5:    f64,
    pub imb_l10:   f64,
    pub mlofi_exp: f64,
    pub vel_bps:   f64,
    pub ghost:     f64,
    pub vola_hz:   f64,
    pub hour_utc:  u8,
}

// ── Math-Funktionen ────────────────────────────────────────────────────────────

pub fn imbalance(b: &[f64; 20], a: &[f64; 20], levels: usize) -> f64 {
    let bs: f64 = b[..levels].iter().sum();
    let az: f64 = a[..levels].iter().sum();
    let tot = bs + az;
    if tot > 1e-12 { (bs - az) / tot } else { 0.0 }
}

pub fn mlofi_exp_weighted(b: &[f64; 20], a: &[f64; 20]) -> f64 {
    let mut num = 0.0f64;
    let mut den = 0.0f64;
    // HYPE use 0.1 decay as optimal from docs!
    for i in 0..20usize {
        let w = (-0.1 * i as f64).exp(); 
        num += w * (b[i] - a[i]);
        den += w * (b[i] + a[i]);
    }
    if den > 1e-12 { (num / den).clamp(-1.0, 1.0) } else { 0.0 }
}

pub fn ghost_ratio(bc: &[f64;20], ac: &[f64;20], bp: &[f64;20], ap: &[f64;20]) -> f64 {
    let gone: f64 = bp.iter().zip(bc).map(|(p, c)| (p - c).max(0.0)).sum::<f64>()
                  + ap.iter().zip(ac).map(|(p, c)| (p - c).max(0.0)).sum::<f64>();
    let prev: f64 = bp.iter().sum::<f64>() + ap.iter().sum::<f64>();
    if prev > 1e-12 { (gone / prev).min(1.0) } else { 0.0 }
}

pub fn percentile(v: &[f64], p: f64) -> f64 {
    if v.is_empty() { return 0.0; }
    let mut s = v.to_vec();
    s.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let idx = ((p / 100.0) * (s.len() - 1) as f64).round() as usize;
    s[idx.min(s.len() - 1)]
}

pub fn first_at_or_after(ts: &[i64], from: usize, target: i64) -> Option<usize> {
    if from >= ts.len() { return None; }
    let pos = ts[from..].partition_point(|&t| t < target);
    let abs_pos = from + pos;
    if abs_pos < ts.len() { Some(abs_pos) } else { None }
}

pub fn spread_regime(sp: f64, p33: f64, p67: f64) -> u8 {
    if sp <= p33 { 1 } else if sp <= p67 { 2 } else { 3 }
}

pub fn time_bucket(hour_utc: u8) -> u8 {
    hour_utc / 4
}

pub fn vola_quartile(v: f64, p25: f64, p50: f64, p75: f64) -> u8 {
    if v <= p25 { 1 } else if v <= p50 { 2 } else if v <= p75 { 3 } else { 4 }
}





// ── DB-Laden ──────────────────────────────────────────────────────────────────

pub fn get_db_conn() -> anyhow::Result<Connection> {
    Connection::open(HYPE_DB_PATH).map_err(Into::into)
}

pub fn load_ticks_raw(conn: &Connection) -> Vec<RawTick> {
    let b_cols: String = (1usize..=20).map(|i| format!("b{i}_px, b{i}_sz")).collect::<Vec<_>>().join(", ");
    let a_cols: String = (1usize..=20).map(|i| format!("a{i}_px, a{i}_sz")).collect::<Vec<_>>().join(", ");
    let q = format!(
        "SELECT timestamp, mid, spread_bps, ofi, {}, {} \
         FROM l2_book ORDER BY timestamp ASC",
        b_cols, a_cols
    );
    let mut stmt = conn.prepare(&q).unwrap();
    stmt.query_map([], |row| {
        let mut b_px = [0.0f64; 20];
        let mut b_sz = [0.0f64; 20];
        let mut a_px = [0.0f64; 20];
        let mut a_sz = [0.0f64; 20];
        
        let mut col_idx = 4;
        for i in 0..20usize {
            b_px[i] = row.get::<_, f64>(col_idx).unwrap_or(0.0);
            b_sz[i] = row.get::<_, f64>(col_idx + 1).unwrap_or(0.0);
            col_idx += 2;
        }
        for i in 0..20usize {
            a_px[i] = row.get::<_, f64>(col_idx).unwrap_or(0.0);
            a_sz[i] = row.get::<_, f64>(col_idx + 1).unwrap_or(0.0);
            col_idx += 2;
        }
        
        Ok(RawTick {
            timestamp: row.get(0)?,
            mid:       row.get(1)?,
            spread:    row.get(2)?,
            ofi:       row.get(3)?,
            b_px, b_sz, a_px, a_sz,
        })
    })
    .unwrap()
    .filter_map(|r| r.ok())
    .collect()
}

pub fn compute_metrics(ticks: &[RawTick]) -> Vec<TickMetrics> {
    let n = ticks.len();
    let mut vola = vec![0.0f64; n];
    for i in VOLA_WINDOW..n {
        let returns: Vec<f64> = ticks[i - VOLA_WINDOW..i]
            .windows(2)
            .map(|w| if w[0].mid > 1e-10 { (w[1].mid / w[0].mid).ln() } else { 0.0 })
            .collect();
        let mean = returns.iter().sum::<f64>() / returns.len() as f64;
        let var: f64 = returns.iter().map(|r| (r - mean).powi(2)).sum::<f64>()
                     / returns.len() as f64;
        vola[i] = var.sqrt();
    }

    ticks.iter().enumerate().map(|(i, t)| {
        let vel_bps = if i > 0 && ticks[i - 1].mid > 1e-10 {
            (t.mid - ticks[i - 1].mid) / ticks[i - 1].mid * 10_000.0
        } else {
            0.0
        };
        let ghost_v = if i > 0 {
            ghost_ratio(&t.b_sz, &t.a_sz, &ticks[i - 1].b_sz, &ticks[i - 1].a_sz)
        } else {
            0.0
        };
        let hour_utc = ((t.timestamp / 1_000 % 86_400) / 3_600) as u8;

        TickMetrics {
            timestamp: t.timestamp,
            mid:       t.mid,
            spread:    t.spread,
            imb_l1:    imbalance(&t.b_sz, &t.a_sz, 1),
            imb_l3:    imbalance(&t.b_sz, &t.a_sz, 3),
            imb_l5:    imbalance(&t.b_sz, &t.a_sz, 5),
            imb_l10:   imbalance(&t.b_sz, &t.a_sz, 10),
            mlofi_exp: mlofi_exp_weighted(&t.b_sz, &t.a_sz),
            vel_bps,
            ghost:     ghost_v,
            vola_hz:   vola[i],
            hour_utc,
        }
    }).collect()
}
