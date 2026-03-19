// HYPE/src/probe_suite/h2_ghost_timing.rs
// Probe H2 — Ghost-Event Timing: Zeit von ghost_z-Schwelle bis Preisbewegung
//
// Änderungen v2 (Session 5):
// - Dynamische Schwellen aus Quantilen der tatsächlichen ghost_z-Verteilung
//   (p50 / p75 / p90 / p95 / p99) — statt absoluter Hardcoded-Werte
// - Feste Untergrenze 1.5 bleibt erhalten
// - Zeitbins an HYPE-Takt (234ms) ausgerichtet
// - Deduplizierung: Schwellen mit Abstand < 0.2 werden zusammengeführt

use rusqlite::Connection;
use std::fs::File;
use std::io::{BufWriter, Write};

use super::common;
use super::probe_store::{self, H2Row};

// Zeitbins orientiert an HYPE avg_tick_gap (234ms) und H1-Gewinner (468ms)
const BIN_EDGES_MS: &[i64] = &[0, 117, 234, 468, 936, 2_000, 5_000, 10_000];
const DIRECTIONS: &[&str] = &["bid", "ask", "neutral"];

// ── Interne Datenstruktur ──────────────────────────────────────────────────────

#[derive(Debug, Clone, Copy)]
struct GhostEvent {
    ts_ms: i64,
    ghost_z: f64,
    direction: u8, // 0=bid, 1=ask, 2=neutral
}

// ── Öffentlicher Einstiegspunkt ───────────────────────────────────────────────

pub fn run_with_store(
    conn: &Connection,
    out_dir: &str,
    pconn: &Connection,
    run_id: i64,
) {
    let n_bins = BIN_EDGES_MS.len().saturating_sub(1);
    println!(
        "[H2] Ghost Timing — dynamische Schwellen × {} Richtungen × {} Bins",
        DIRECTIONS.len(),
        n_bins
    );

    let out_path = format!("{out_dir}/ghost_timing.csv");
    let file = File::create(&out_path).unwrap_or_else(|e| panic!("ghost_timing.csv: {e}"));
    let mut wtr = BufWriter::with_capacity(4 * 1024 * 1024, file);

    writeln!(
        wtr,
        "ghost_z_threshold,ghost_direction,bin_start_ms,bin_end_ms,count,\
         direction_accuracy,median_move_bps,p25_move_bps,p75_move_bps,p90_move_bps,\
         mean_move_bps,move_gt_halfspread_pct"
    )
    .unwrap();

    println!("  [H2] lade L2-Ticks …");
    let ticks = common::load_ticks_raw(conn);
    let n = ticks.len();
    if n < common::MIN_TICKS {
        println!("  [H2] ⚠ zu wenig Ticks ({})", n);
        return;
    }

    let timestamps: Vec<i64> = ticks.iter().map(|t| t.timestamp).collect();
    let mids: Vec<f64> = ticks.iter().map(|t| t.mid).collect();
    let spreads: Vec<f64> = ticks.iter().map(|t| t.spread).collect();

    // Ghost-Events mit festem Boden 1.5 extrahieren
    println!("  [H2] berechne Ghost-Events …");
    let events = extract_ghost_events(&ticks, &timestamps, 1.5);
    println!(
        "  [H2] {} Ghost-Events extrahiert (ghost_z > 1.5)",
        events.len()
    );

    if events.is_empty() {
        println!("  [H2] ⚠ keine Ghost-Events gefunden");
        return;
    }

    // Dynamische Schwellen aus Verteilung berechnen
    let all_ghost_zs: Vec<f64> = events.iter().map(|e| e.ghost_z).collect();
    let thresholds = compute_dynamic_thresholds(&all_ghost_zs);
    println!(
        "  [H2] Dynamische Schwellen ({} Events): {:?}",
        all_ghost_zs.len(),
        thresholds
    );

    let mut db_rows: Vec<H2Row> = Vec::new();

    for &threshold in &thresholds {
        let filtered: Vec<&GhostEvent> = events
            .iter()
            .filter(|e| e.ghost_z >= threshold)
            .collect();

        if filtered.is_empty() {
            println!(
                "  [H2] threshold={:.1} → 0 Events, übersprungen",
                threshold
            );
            continue;
        }

        for (dir_idx, &dir_label) in DIRECTIONS.iter().enumerate() {
            let dir_events: Vec<&GhostEvent> = filtered
                .iter()
                .filter(|e| e.direction as usize == dir_idx)
                .copied()
                .collect();

            if dir_events.is_empty() {
                continue;
            }

            for bin_idx in 0..n_bins {
                let bin_start = BIN_EDGES_MS[bin_idx];
                let bin_end = BIN_EDGES_MS[bin_idx + 1];

                let mut moves_bps: Vec<f64> = Vec::new();
                let mut direction_hits: usize = 0;
                let mut total_checked: usize = 0;
                let mut gt_halfspread: usize = 0;

                for ev in &dir_events {
                    let t_bin_start = ev.ts_ms + bin_start;
                    let t_bin_end = ev.ts_ms + bin_end;

                    let idx_start = common::first_at_or_after(&timestamps, 0, t_bin_start);
                    let idx_end = common::first_at_or_after(&timestamps, 0, t_bin_end);

                    let (Some(i0), Some(i1)) = (idx_start, idx_end) else {
                        continue;
                    };
                    if i0 >= n || i1 >= n || i0 == i1 {
                        continue;
                    }

                    let mid_start = mids[i0];
                    let mid_end = mids[i1];
                    if mid_start < 1e-10 {
                        continue;
                    }

                    let move_bps = (mid_end - mid_start) / mid_start * 10_000.0;
                    moves_bps.push(move_bps.abs());

                    // dir_idx 0=bid → erwarten Aufwärtsbewegung
                    // (bid verschwindet → Druck nach oben)
                    let expected_up = dir_idx == 0;
                    let actual_up = mid_end > mid_start;
                    if expected_up == actual_up {
                        direction_hits += 1;
                    }
                    total_checked += 1;

                    let half_spread_bps = spreads[i0] / 2.0;
                    if move_bps.abs() > half_spread_bps {
                        gt_halfspread += 1;
                    }
                }

                if moves_bps.is_empty() {
                    continue;
                }

                let count = moves_bps.len();
                let dir_acc = if total_checked > 0 {
                    direction_hits as f64 / total_checked as f64
                } else {
                    0.0
                };
                let median = common::percentile(&moves_bps, 50.0);
                let p25 = common::percentile(&moves_bps, 25.0);
                let p75 = common::percentile(&moves_bps, 75.0);
                let p90 = common::percentile(&moves_bps, 90.0);
                let mean = moves_bps.iter().sum::<f64>() / count as f64;
                let gt_hs = gt_halfspread as f64 / count as f64;

                writeln!(
                    wtr,
                    "{:.1},{},{},{},{},{:.6},{:.6},{:.6},{:.6},{:.6},{:.6},{:.6}",
                    threshold,
                    dir_label,
                    bin_start,
                    bin_end,
                    count,
                    dir_acc,
                    median,
                    p25,
                    p75,
                    p90,
                    mean,
                    gt_hs,
                )
                .unwrap();

                if run_id > 0 {
                    db_rows.push(H2Row {
                        ghost_z_threshold: threshold,
                        ghost_direction: dir_label.to_string(),
                        bin_start_ms: bin_start,
                        bin_end_ms: bin_end,
                        count: count as i64,
                        direction_accuracy: dir_acc,
                        median_move_bps: median,
                        p25_move_bps: p25,
                        p75_move_bps: p75,
                        p90_move_bps: p90,
                        mean_move_bps: mean,
                        move_gt_halfspread_pct: gt_hs,
                    });
                }
            }
        }

        println!(
            "  [H2] threshold={:.1} ✓ ({} Events)",
            threshold,
            filtered.len()
        );
    }

    wtr.flush().ok();

    if run_id > 0 && !db_rows.is_empty() {
        match probe_store::write_h2_rows(pconn, run_id, &db_rows) {
            Ok(_) => println!("  [H2] {} Zeilen → probes.db", db_rows.len()),
            Err(e) => eprintln!("  [H2] ⚠ probes.db Fehler: {}", e),
        }
    }

    println!("[H2] ✓ abgeschlossen → {out_path}");
}

// ── Dynamische Schwellen aus Quantilen ───────────────────────────────────────
//
// Strategie:
//   1. Feste Untergrenze 1.5 (empirisch validiert — einzige wirksame Schwelle)
//   2. p50 / p75 / p90 / p95 / p99 der tatsächlichen ghost_z-Verteilung
//   3. Werte < 1.5 werden verworfen
//   4. Werte mit Abstand < 0.2 zum Vorgänger werden als Duplikat verworfen
//      (verhindert sinnlose Cluster bei schmaler Verteilung)
//   5. Ergebnis: 1–6 distinkte Schwellen, immer aufsteigend sortiert

fn compute_dynamic_thresholds(ghost_zs: &[f64]) -> Vec<f64> {
    if ghost_zs.is_empty() {
        return vec![1.5];
    }

    let mut sorted = ghost_zs.to_vec();
    sorted.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let n = sorted.len();

    let pct = |p: f64| -> f64 {
        let idx = p / 100.0 * (n.saturating_sub(1)) as f64;
        let lo = idx.floor() as usize;
        let hi = (lo + 1).min(n.saturating_sub(1));
        let frac = idx - lo as f64;
        sorted[lo] + frac * (sorted[hi] - sorted[lo])
    };

    let candidates = [
        1.5_f64,
        pct(50.0),
        pct(75.0),
        pct(90.0),
        pct(95.0),
        pct(99.0),
    ];

    let mut result: Vec<f64> = Vec::with_capacity(6);
    for &c in &candidates {
        // Auf 1 Dezimalstelle runden (konsistent mit Logging-Format {:.1})
        let c_r = (c * 10.0).round() / 10.0;
        if c_r < 1.5 {
            continue;
        }
        // Mindestabstand 0.2 zum letzten aufgenommenen Wert
        if result.last().map_or(true, |&last| (c_r - last) > 0.2) {
            result.push(c_r);
        }
    }

    if result.is_empty() {
        result.push(1.5);
    }

    result
}

// ── Ghost-Events extrahieren ──────────────────────────────────────────────────
//
// Berechnet pro Tick den "Ghost Ratio" (verschwindende Liquidität relativ zum
// Vorherigen Book-Volumen), z-normiert über alle Ticks, filtert auf min_z.

fn extract_ghost_events(
    ticks: &[common::RawTick],
    timestamps: &[i64],
    min_z: f64,
) -> Vec<GhostEvent> {
    let n = ticks.len();
    if n < 2 {
        return vec![];
    }

    let mut ghost_ratios = Vec::with_capacity(n);
    let mut ghost_directions = Vec::with_capacity(n);

    // Tick 0: kein Vorgänger → Baseline
    ghost_ratios.push(0.0_f64);
    ghost_directions.push(2u8);

    for i in 1..n {
        let bid_gone: f64 = ticks[i-1].b_sz.iter().zip(ticks[i].b_sz.iter()).map(|(p, c)| (p - c).max(0.0)).sum();
        let ask_gone: f64 = ticks[i-1].a_sz.iter().zip(ticks[i].a_sz.iter()).map(|(p, c)| (p - c).max(0.0)).sum();

        // Richtung: bid-seitig dominant → Bid-Phantom (dir=0),
        // ask-seitig → Ask (dir=1)
        let dir: u8 = if bid_gone > ask_gone * 1.2 {
            0
        } else if ask_gone > bid_gone * 1.2 {
            1
        } else {
            2
        };

        ghost_ratios.push(common::ghost_ratio(&ticks[i].b_sz, &ticks[i].a_sz, &ticks[i-1].b_sz, &ticks[i-1].a_sz));
        ghost_directions.push(dir);
    }

    // Z-Normierung
    let mean = ghost_ratios.iter().sum::<f64>() / n as f64;
    let variance = ghost_ratios
        .iter()
        .map(|g| (g - mean).powi(2))
        .sum::<f64>()
        / n as f64;
    let std = variance.sqrt().max(1e-12);

    (1..n)
        .filter_map(|i| {
            let ghost_z = (ghost_ratios[i] - mean) / std;
            if ghost_z >= min_z {
                Some(GhostEvent {
                    ts_ms: timestamps[i],
                    ghost_z,
                    direction: ghost_directions[i],
                })
            } else {
                None
            }
        })
        .collect()
}