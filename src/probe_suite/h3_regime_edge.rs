// HYPE/src/probe_suite/h3_regime_edge.rs
// Probe H3 — Regime × Funding × Ghost-Direction × Ghost-Z-Bucket → Edge-Matrix
//
// Änderungen v2 (Session 5):
// - H3Boundaries: alle Klassifizierungs-Schwellen werden aus den tatsächlichen
//   Percentilen des vorliegenden Tick-Sets berechnet (keine absoluten Konstanten mehr)
// - ghost_z_bucket: p50/p80 der ghost_z-Werte (>= 1.5) statt 3.0/10.0
// - funding_regime: p33/p67 der |funding_rate|-Verteilung statt ±0.0001
// - regime_classify: mlofi/vola-Grenzen weiterhin percentile-basiert (unverändert)
// - Boundaries werden im Log ausgegeben (Diagnostik)
// - Alle 81 Kombinationen (3×3×3×3) werden ausgegeben, auch mit count=0

use rusqlite::Connection;
use std::collections::HashMap;
use std::fs::File;
use std::io::{BufWriter, Write};

use super::common;
use super::probe_store::{self, H3Row};

// ── Konstanten ───────────────────────────────────────────────────────────────

const REGIME_LABELS: &[&str] = &["Oscillatory", "Expansive", "Fragmented"];
const FUNDING_REGIMES: &[&str] = &["positive", "negative", "neutral"];
const GHOST_DIRS: &[&str] = &["bid", "ask", "neutral"];
const GHOST_Z_BUCKETS: &[&str] = &["low", "medium", "high"];

const EDGE_HORIZON_TICKS: usize = 5;
const MIN_SAMPLES: usize = 30;

// Minimaler ghost_z-Boden (konsistent mit H2 v2)
const GHOST_Z_FLOOR: f64 = 1.5;

// ── Typen ────────────────────────────────────────────────────────────────────

type ComboKey = (usize, usize, usize, usize);

#[derive(Default)]
struct BucketStats {
    edges: Vec<f64>,
    wins: usize,
}

struct TickFeatures {
    regime_idx: usize,
    funding_idx: usize,
    ghost_dir_idx: usize,
    ghost_z_bucket_idx: usize,
}

// ── H3Boundaries: Prozentil-basierte Grenzen ─────────────────────────────────
//
// Werden einmalig aus dem geladenen Tick-Set berechnet und dann für alle
// Klassifizierungen verwendet. Dadurch landet jeder Bucket ungefähr gleich
// viele Ticks, unabhängig von der absoluten Wertemagnitude.

struct H3Boundaries {
    // Funding: p33 / p67 der |funding_rate| → 3 gleich große Tertile
    funding_low: f64,
    funding_high: f64,

    // Ghost-Z-Bucket: p50 / p80 der ghost_z-Werte (nur Events >= GHOST_Z_FLOOR)
    // Falls zu wenig Events: Fallback auf moderate fixe Werte
    ghost_z_mid: f64,
    ghost_z_high: f64,
}

fn compute_h3_boundaries(
    ticks: &[common::RawTick],
    timestamps: &[i64],
    funding_map: &[(i64, f64)],
) -> H3Boundaries {
    // ── Funding-Grenzen ──────────────────────────────────────────────────────
    let mut abs_funding: Vec<f64> = timestamps
        .iter()
        .map(|&ts| {
            let rate = lookup_funding(ts, funding_map);
            rate.abs()
        })
        .filter(|&f| f > 0.0)
        .collect();

    abs_funding.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));

    let funding_low = percentile_sorted(&abs_funding, 33.0).max(1e-7);
    let funding_high = percentile_sorted(&abs_funding, 67.0).max(funding_low * 1.5);

    // ── Ghost-Z-Grenzen ──────────────────────────────────────────────────────
    // Ghost-Ratios berechnen (wie in compute_tick_features)
    let n = ticks.len();
    let mut ghost_ratios = Vec::with_capacity(n);
    ghost_ratios.push(0.0_f64);
    for i in 1..n {
        ghost_ratios.push(common::ghost_ratio(&ticks[i].b_sz, &ticks[i].a_sz, &ticks[i-1].b_sz, &ticks[i-1].a_sz));
    }

    // Z-Normierung der Ghost-Ratios
    let mean_gr = ghost_ratios.iter().sum::<f64>() / n as f64;
    let var_gr = ghost_ratios
        .iter()
        .map(|g| (g - mean_gr).powi(2))
        .sum::<f64>()
        / n as f64;
    let std_gr = var_gr.sqrt().max(1e-12);

    // Nur relevante ghost_z-Werte (>= GHOST_Z_FLOOR)
    let mut relevant_ghost_zs: Vec<f64> = (0..n)
        .filter_map(|i| {
            let gz = (ghost_ratios[i] - mean_gr) / std_gr;
            if gz >= GHOST_Z_FLOOR {
                Some(gz)
            } else {
                None
            }
        })
        .collect();

    relevant_ghost_zs
        .sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));

    let (ghost_z_mid, ghost_z_high) = if relevant_ghost_zs.len() >= 10 {
        (
            percentile_sorted(&relevant_ghost_zs, 50.0).max(GHOST_Z_FLOOR),
            percentile_sorted(&relevant_ghost_zs, 80.0).max(GHOST_Z_FLOOR + 0.5),
        )
    } else {
        // Zu wenig Events: moderate Fallbacks (etwas über Boden)
        (GHOST_Z_FLOOR + 0.3, GHOST_Z_FLOOR + 1.0)
    };

    H3Boundaries {
        funding_low,
        funding_high,
        ghost_z_mid,
        ghost_z_high,
    }
}

// ── Öffentlicher Einstiegspunkt ───────────────────────────────────────────────

pub fn run_with_store(
    conn: &Connection,
    out_dir: &str,
    pconn: &Connection,
    run_id: i64,
) {
    let total_combos = REGIME_LABELS.len()
        * FUNDING_REGIMES.len()
        * GHOST_DIRS.len()
        * GHOST_Z_BUCKETS.len();

    println!(
        "[H3] Regime Edge Matrix — {}×{}×{}×{} = {} Kombinationen",
        REGIME_LABELS.len(),
        FUNDING_REGIMES.len(),
        GHOST_DIRS.len(),
        GHOST_Z_BUCKETS.len(),
        total_combos
    );

    let out_path = format!("{out_dir}/regime_edge.csv");
    let file =
        File::create(&out_path).unwrap_or_else(|e| panic!("regime_edge.csv: {e}"));
    let mut wtr = BufWriter::with_capacity(4 * 1024 * 1024, file);

    writeln!(
        wtr,
        "regime_label,funding_regime,ghost_direction,ghost_z_bucket,\
         count,min_samples_ok,\
         edge_bps_mean,edge_bps_std,edge_bps_p25,edge_bps_p50,edge_bps_p75,edge_bps_p90,\
         win_rate,sharpe_proxy"
    )
    .unwrap();

    println!("  [H3] lade L2-Ticks …");
    let ticks = common::load_ticks_raw(conn);
    let n = ticks.len();

    if n < common::MIN_TICKS {
        println!("  [H3] ⚠ zu wenig Ticks ({})", n);
        return;
    }

    let timestamps: Vec<i64> = ticks.iter().map(|t| t.timestamp).collect();
    let mids: Vec<f64> = ticks.iter().map(|t| t.mid).collect();

    println!("  [H3] lade Context-Daten (Funding) …");
    let funding_map = load_funding_map(conn);
    println!("  [H3] {} Funding-Einträge geladen", funding_map.len());

    // ── Boundaries aus Daten berechnen ──────────────────────────────────────
    let bounds = compute_h3_boundaries(&ticks, &timestamps, &funding_map);
    println!(
        "  [H3] Boundaries: funding=[{:.6},{:.6}] ghost_z=[{:.2},{:.2}]",
        bounds.funding_low, bounds.funding_high, bounds.ghost_z_mid, bounds.ghost_z_high
    );

    println!("  [H3] berechne Tick-Features …");
    let features = compute_tick_features(&ticks, &timestamps, &funding_map, &bounds);
    println!("  [H3] {} Feature-Vektoren berechnet", features.len());

    // ── Edge-Akkumulation ────────────────────────────────────────────────────
    let mut buckets: HashMap<ComboKey, BucketStats> = HashMap::new();

    for i in 0..features.len() {
        if i + EDGE_HORIZON_TICKS >= n {
            break;
        }
        if mids[i] < 1e-10 {
            continue;
        }

        let f = &features[i];
        let mid_future = mids[i + EDGE_HORIZON_TICKS];
        let ret_bps = (mid_future - mids[i]) / mids[i] * 10_000.0;

        // Edge aus Perspektive der Ghost-Richtung:
        // bid-Phantom → bid-Seite verschwindet → Druck nach oben → long Edge
        // ask-Phantom → ask-Seite verschwindet → Druck nach unten → short Edge (ret negiert)
        // neutral     → absoluter Betrag (non-direktional)
        let edge_bps = match f.ghost_dir_idx {
            0 => ret_bps,
            1 => -ret_bps,
            _ => ret_bps.abs(),
        };

        let key = (
            f.regime_idx,
            f.funding_idx,
            f.ghost_dir_idx,
            f.ghost_z_bucket_idx,
        );
        let stats = buckets.entry(key).or_default();
        stats.wins += usize::from(edge_bps > 0.0);
        stats.edges.push(edge_bps);
    }

    // ── Ausgabe ──────────────────────────────────────────────────────────────
    let mut db_rows: Vec<H3Row> = Vec::new();

    for ri in 0..REGIME_LABELS.len() {
        for fi in 0..FUNDING_REGIMES.len() {
            for gi in 0..GHOST_DIRS.len() {
                for zi in 0..GHOST_Z_BUCKETS.len() {
                    let key = (ri, fi, gi, zi);
                    let stats = buckets.get(&key);
                    let count = stats.map(|s| s.edges.len()).unwrap_or(0);
                    let min_ok = u8::from(count >= MIN_SAMPLES);

                    if count == 0 {
                        writeln!(
                            wtr,
                            "{},{},{},{},{},{},0,0,0,0,0,0,0,0",
                            REGIME_LABELS[ri],
                            FUNDING_REGIMES[fi],
                            GHOST_DIRS[gi],
                            GHOST_Z_BUCKETS[zi],
                            count,
                            min_ok
                        )
                        .unwrap();

                        if run_id > 0 {
                            db_rows.push(H3Row {
                                regime_label: REGIME_LABELS[ri].to_string(),
                                funding_regime: FUNDING_REGIMES[fi].to_string(),
                                ghost_direction: GHOST_DIRS[gi].to_string(),
                                ghost_z_bucket: GHOST_Z_BUCKETS[zi].to_string(),
                                count: 0,
                                min_samples_ok: 0,
                                edge_bps_mean: 0.0,
                                edge_bps_std: 0.0,
                                edge_bps_p25: 0.0,
                                edge_bps_p50: 0.0,
                                edge_bps_p75: 0.0,
                                edge_bps_p90: 0.0,
                                win_rate: 0.0,
                                sharpe_proxy: 0.0,
                            });
                        }
                        continue;
                    }

                    let edges = &stats.unwrap().edges;
                    let wins = stats.unwrap().wins;
                    let n_f = count as f64;
                    let mean = edges.iter().sum::<f64>() / n_f;
                    let var =
                        edges.iter().map(|e| (e - mean).powi(2)).sum::<f64>() / n_f;
                    let std = var.sqrt();
                    let p25 = common::percentile(edges, 25.0);
                    let p50 = common::percentile(edges, 50.0);
                    let p75 = common::percentile(edges, 75.0);
                    let p90 = common::percentile(edges, 90.0);
                    let win_rate = wins as f64 / n_f;
                    let sharpe_proxy = if std > 1e-12 {
                        mean / std
                    } else {
                        0.0
                    };

                    writeln!(
                        wtr,
                        "{},{},{},{},{},{},{:.6},{:.6},{:.6},{:.6},{:.6},{:.6},{:.6},{:.6}",
                        REGIME_LABELS[ri],
                        FUNDING_REGIMES[fi],
                        GHOST_DIRS[gi],
                        GHOST_Z_BUCKETS[zi],
                        count,
                        min_ok,
                        mean,
                        std,
                        p25,
                        p50,
                        p75,
                        p90,
                        win_rate,
                        sharpe_proxy,
                    )
                    .unwrap();

                    if run_id > 0 {
                        db_rows.push(H3Row {
                            regime_label: REGIME_LABELS[ri].to_string(),
                            funding_regime: FUNDING_REGIMES[fi].to_string(),
                            ghost_direction: GHOST_DIRS[gi].to_string(),
                            ghost_z_bucket: GHOST_Z_BUCKETS[zi].to_string(),
                            count: count as i64,
                            min_samples_ok: min_ok as i64,
                            edge_bps_mean: mean,
                            edge_bps_std: std,
                            edge_bps_p25: p25,
                            edge_bps_p50: p50,
                            edge_bps_p75: p75,
                            edge_bps_p90: p90,
                            win_rate,
                            sharpe_proxy,
                        });
                    }
                }
            }
        }
    }

    wtr.flush().ok();

    if run_id > 0 && !db_rows.is_empty() {
        match probe_store::write_h3_rows(pconn, run_id, &db_rows) {
            Ok(_) => println!("  [H3] {} Zeilen → probes.db", db_rows.len()),
            Err(e) => eprintln!("  [H3] ⚠ probes.db Fehler: {}", e),
        }
    }

    println!(
        "[H3] ✓ {} valide Kombinationen (>={} Samples) → {out_path}",
        buckets
            .values()
            .filter(|s| s.edges.len() >= MIN_SAMPLES)
            .count(),
        MIN_SAMPLES
    );
}

// ── Feature-Berechnung ────────────────────────────────────────────────────────

fn compute_tick_features(
    ticks: &[common::RawTick],
    timestamps: &[i64],
    funding_map: &[(i64, f64)],
    bounds: &H3Boundaries,
) -> Vec<TickFeatures> {
    let n = ticks.len();
    if n < 2 {
        return vec![];
    }

    // Ghost-Ratios + Richtungen
    let mut ghost_ratios = Vec::with_capacity(n);
    let mut ghost_directions = Vec::with_capacity(n);
    ghost_ratios.push(0.0_f64);
    ghost_directions.push(2usize);
    for i in 1..n {
        ghost_ratios.push(common::ghost_ratio(&ticks[i].b_sz, &ticks[i].a_sz, &ticks[i-1].b_sz, &ticks[i-1].a_sz));
        // Richtung: bid-seitig dominant → Bid-Phantom (dir=0),
        // ask-seitig → Ask (dir=1), sonst neutral (dir=2)
        let bid_gone: f64 = ticks[i-1].b_sz.iter().zip(ticks[i].b_sz.iter()).map(|(p, c)| (p - c).max(0.0)).sum();
        let ask_gone: f64 = ticks[i-1].a_sz.iter().zip(ticks[i].a_sz.iter()).map(|(p, c)| (p - c).max(0.0)).sum();

        let dir = if bid_gone > ask_gone * 1.2 {
            0
        } else if ask_gone > bid_gone * 1.2 {
            1
        } else {
            2
        };
        ghost_directions.push(dir);
    }

    // Z-Normierung der Ghost-Ratios
    let mean_gr = ghost_ratios.iter().sum::<f64>() / n as f64;
    let var_gr = ghost_ratios
        .iter()
        .map(|g| (g - mean_gr).powi(2))
        .sum::<f64>()
        / n as f64;
    let std_gr = var_gr.sqrt().max(1e-12);

    // Regime-Grenzen aus mlofi/vola-Percentilen
    let metrics = common::compute_metrics(ticks);
    let mlofi_vals: Vec<f64> = metrics.iter().map(|m| m.mlofi_exp.abs()).collect();
    let vola_vals: Vec<f64> = metrics.iter().map(|m| m.vola_hz).collect();
    let mlofi_p67 = common::percentile(&mlofi_vals, 67.0);
    let vola_p50 = common::percentile(&vola_vals, 50.0);
    let vola_p80 = common::percentile(&vola_vals, 80.0);

    (0..n)
        .map(|i| {
            let ghost_z = (ghost_ratios[i] - mean_gr) / std_gr;
            let m = &metrics[i];
            TickFeatures {
                regime_idx: classify_regime(
                    m.mlofi_exp,
                    m.vola_hz,
                    mlofi_p67,
                    vola_p50,
                    vola_p80,
                ),
                funding_idx: classify_funding(timestamps[i], funding_map, bounds),
                ghost_dir_idx: ghost_directions[i],
                ghost_z_bucket_idx: classify_ghost_z_bucket(ghost_z, bounds),
            }
        })
        .collect()
}

// ── Klassifizierungs-Helfer ───────────────────────────────────────────────────

fn classify_regime(
    mlofi: f64,
    vola: f64,
    mlofi_p67: f64,
    vola_p50: f64,
    vola_p80: f64,
) -> usize {
    if mlofi.abs() < mlofi_p67 && vola < vola_p50 {
        return 0; // Oscillatory
    }
    if mlofi.abs() >= mlofi_p67 && vola < vola_p80 {
        return 1; // Expansive
    }
    2 // Fragmented
}

fn classify_funding(
    ts_ms: i64,
    funding_map: &[(i64, f64)],
    bounds: &H3Boundaries,
) -> usize {
    let rate = lookup_funding(ts_ms, funding_map);
    let abs = rate.abs();

    if abs < bounds.funding_low {
        2 // neutral (betragsmäßig klein)
    } else if rate > 0.0 {
        0 // positive
    } else {
        1 // negative
    }
}

fn classify_ghost_z_bucket(ghost_z: f64, bounds: &H3Boundaries) -> usize {
    let gz = ghost_z.abs();
    if gz < bounds.ghost_z_mid {
        0 // low
    } else if gz < bounds.ghost_z_high {
        1 // medium
    } else {
        2 // high
    }
}

fn lookup_funding(ts_ms: i64, funding_map: &[(i64, f64)]) -> f64 {
    if funding_map.is_empty() {
        return 0.0;
    }
    let pos = funding_map.partition_point(|(t, _)| *t <= ts_ms);
    let idx = if pos == 0 { 0 } else { pos - 1 };
    funding_map[idx].1
}

// ── Percentile-Hilfsfunktion (sortiertes Slice) ───────────────────────────────
//
// Erwartet ein bereits sortiertes Slice. Für unsortierte Slices: common::percentile().

fn percentile_sorted(sorted: &[f64], p: f64) -> f64 {
    if sorted.is_empty() {
        return 0.0;
    }
    let idx = (p / 100.0 * (sorted.len() - 1) as f64).floor() as usize;
    sorted[idx.min(sorted.len() - 1)]
}

// ── Funding-Map laden ─────────────────────────────────────────────────────────

fn load_funding_map(conn: &Connection) -> Vec<(i64, f64)> {
    let sql = "SELECT timestamp, funding_rate FROM context
               WHERE funding_rate IS NOT NULL ORDER BY timestamp ASC";

    let mut stmt = match conn.prepare(sql) {
        Ok(s) => s,
        Err(_) => return vec![],
    };

    let x = match stmt.query_map([], |row| {
        Ok((row.get::<_, i64>(0)?, row.get::<_, f64>(1)?))
    }) {
        Ok(rows) => rows.filter_map(|r| r.ok()).collect(),
        Err(_) => vec![],
    };

    x
}