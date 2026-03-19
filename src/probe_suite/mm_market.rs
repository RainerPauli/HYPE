// HYPE/src/probe_suite/mm_market.rs
// Market-Maker Probe (MM) - HYPE Optimized
// 
// Erweiterung v2: Ghost-Direction als Feature
// - Berechnet Richtung des Ghost-Events (bid/ask/neutral)
// - Exportiert als CSV-Spalte für Korrelationsanalyse
// - Test-Hypothese: ghost_direction=neutral → höhere mm_viable-Rate

use rusqlite::{Connection, params};
use std::fs::File;
use std::io::{BufWriter, Write};
use super::common;
use super::probe_store::{self, KalmanPriorRow};

// ── Konstanten (HYPE-spezifische Review-Kommentare) ──────────────────────────
// 
// TARGET_TICKS_PER_ASSET: 50_000
//   → Ausreichend für statistische Signifikanz bei ~108 Ticks/min = ~7.7h Daten
//   → Bei HYPE mit hoher Oscillatory-Wahrscheinlichkeit evtl. auf 25_000 reduzierbar
//   → Trade-off: Rechenzeit vs. Repräsentativität
const TARGET_TICKS_PER_ASSET: usize = 50_000;

// SPREAD_BPS_MAX: 30.0
//   ⚠️ HYPE-Fingerprint zeigt avg_spread_bps = 0.82, spread_volatility = 0.01
//   → 30 bps ist extrem konservativ; 99.9% der HYPE-Ticks liegen unter 5 bps
//   → Empfehlung für HYPE: auf 5.0–8.0 reduzieren, um Ausreißer-Ticks zu filtern
//   → Für andere Assets (z.B. VVV, XPL) kann 30.0 sinnvoll bleiben
const SPREAD_BPS_MAX: f64 = 30.0;  // HYPE-OPT: 5.0–8.0 empfohlen

// MM_HOLD_MS: 2_000
//   → 2 Sekunden für Fill-Probability-Berechnung
//   → Bei HYPE avg_tick_gap = 234ms ≈ 8–9 Ticks
//   → Ausreichend für "sofortige" Fill-Chance, aber evtl. zu kurz für Queue-Position
//   → Testwert: 4_000ms (≈17 Ticks) könnte realistischere Fill-Probs liefern
const MM_HOLD_MS: i64 = 2_000;  // HYPE-OPT: 4_000 testbar

// MM_ADVERSE_MS: 5_000
//   → 5 Sekunden Fenster für Adverse-Selection-Messung nach Fill
//   → Bei HYPE-Reversion-Charakter (acc_5tick > acc_1tick) sinnvoll
//   → Kann bei stark mean-reverting Assets auf 3_000ms reduziert werden
const MM_ADVERSE_MS: i64 = 5_000;

// MM_REVERSION_MS: 15_000
//   → 15 Sekunden für Reversion-Check (Mid return to half-spread)
//   → HYPE tau_long = 225s, tau_short = 270s → 15s ist nur ~5–7% des Edge-Fensters
//   → Für MM-Strategie (kurze Holds) angemessen; für Directional zu kurz
const MM_REVERSION_MS: i64 = 15_000;

// QUEUE_DEPTH_FACTOR: 0.10
//   → Fill zählt als "erfolgreich", wenn 10% des Best-Bid/Ask-Volumens durch Trades geht
//   → Konservativ: verhindert False-Positives bei dünnem Book
//   → Bei HYPE mit hoher Absorption-Efficiency (0.25) evtl. auf 0.05–0.07 reduzierbar
const QUEUE_DEPTH_FACTOR: f64 = 0.10;  // HYPE-OPT: 0.05–0.07 testbar

// REBATE_BPS: 0.3
//   → Angenommener Maker-Rebate auf Hyperliquid (kann 0 sein)
//   → Realistisch prüfen: Hyperliquid Fee-Struktur für HYPE/USD konsultieren
//   → Wenn 0: MM-Edge wird konservativer berechnet (sicherer für Paper-Trading)
const REBATE_BPS: f64 = 0.3;  // HYPERLIQUID-FEE-CHECK EMPFOHLEN

// TAKER_FEE_BPS: 3.5
//   → Taker-Fee für Close-Kosten bei nicht-revertierten Trades
//   → Hyperliquid Standard: 3.5 bps für Perpetuals (korrekt)
const TAKER_FEE_BPS: f64 = 3.5;

// MM_VIABLE_THRESHOLD_BPS: 0.0
//   → MM-Edge muss > 0 bps sein, um als "viable" zu gelten
//   → Konservativ: Keine Puffer für Slippage/Modellunsicherheit
//   → Für Live-Deployment: auf 0.2–0.5 bps erhöhen als Sicherheitsmarge
const MM_VIABLE_THRESHOLD_BPS: f64 = 0.0;  // LIVE-OPT: 0.2–0.5 empfohlen

// SPREAD_TREND_WINDOW: 5
//   → Fenster für Spread-Trend-Berechnung (lineare Regression über N Ticks)
//   → Bei HYPE 234ms Tick-Gap: 5 Ticks ≈ 1.17s → reagiert schnell auf Spread-Änderungen
//   → Angemessen für hochfrequente MM-Strategie
const SPREAD_TREND_WINDOW: usize = 5;

// ── Neue Konstante für Ghost-Direction ────────────────────────────────────────
// Schwellenwert für Ghost-Direction-Klassifizierung
// - bid_gone > ask_gone * GHOST_DIR_RATIO → "bid"
// - ask_gone > bid_gone * GHOST_DIR_RATIO → "ask"
// - sonst → "neutral"
// Wert 1.2 bedeutet: 20% Dominanz einer Seite nötig für Richtungs-Zuweisung
const GHOST_DIR_RATIO: f64 = 1.2;

// ── Datenstrukturen ───────────────────────────────────────────────────────────
struct L2Tick {
    ts_ms:      i64,
    mid:        f64,
    spread_bps: f64,
    ofi:        f64,
    bids:       Vec<(f64, f64)>,
    asks:       Vec<(f64, f64)>,
}

struct RawTrade { 
    ts_ms: i64, 
    price: f64, 
    size: f64, 
    side: i8 
}

#[derive(Default)]
struct TickCtx {
    mrp: f64, 
    entropy: f64, 
    harmony: f64, 
    ghost_ratio: f64,
    ghost_direction: String,  // ← NEU: "bid" / "ask" / "neutral"
    vpin: f64, 
    vola_hz: f64, 
    z_nrg: f64, 
    vel: f64, 
    acc: f64,
    book_depth_bid: f64, 
    book_depth_ask: f64,
    bid1_sz: f64, 
    ask1_sz: f64, 
    b2b1_ratio: f64, 
    a2a1_ratio: f64,
    spread_stability: f64, 
    ofi_delta: f64, 
    spread_bps: f64, 
    ofi: f64,
    bid1_queue_proxy: f64, 
    ask1_queue_proxy: f64,
    spread_trend: f64,
    bid_ask_depth_ratio: f64, 
    l1_l5_ratio_bid: f64, 
    l1_l5_ratio_ask: f64,
    tick_gap_ms: f64,
}

#[derive(Default)]
struct MmTargets {
    fill_prob_bid: f64, 
    fill_prob_ask: f64,
    adverse_bid_bps: f64, 
    adverse_ask_bps: f64,
    reversion_achieved: u8, 
    reversion_bps: f64,
    mm_edge_bid_bps: f64, 
    mm_edge_ask_bps: f64,
    mm_viable: u8,
}

// ── Hauptfunktion ─────────────────────────────────────────────────────────────
pub fn run_with_store(
    conn: &Connection, 
    out_dir: &str, 
    pconn: &Connection, 
    run_id: i64
) {
    println!("[MM] Market-Maker Probe — Modul MM | HYPE-Optimized + Ghost-Direction");
    
    let out_path = format!("{out_dir}/mm_probe_results.csv");
    std::fs::create_dir_all(out_dir).unwrap();
    
    let file = File::create(&out_path)
        .unwrap_or_else(|e| panic!("mm_probe_results.csv: {e}"));
    let mut wtr = BufWriter::with_capacity(16 * 1024 * 1024, file);

    // CSV-Header: ghost_direction als neue Spalte hinzugefügt
    writeln!(wtr,
        "t0_ms,mid_price,\
        mrp,entropy,harmony,ghost_ratio,ghost_direction,vpin,vola_hz,z_nrg,vel,acc,\
        book_depth_bid,book_depth_ask,bid1_sz,ask1_sz,b2b1_ratio,a2a1_ratio,\
        spread_stability,ofi_delta,spread_bps,ofi,\
        bid1_queue_proxy,ask1_queue_proxy,spread_trend,\
        bid_ask_depth_ratio,l1_l5_ratio_bid,l1_l5_ratio_ask,\
        tick_gap_ms,\
        fill_prob_bid,fill_prob_ask,\
        adverse_bid_bps,adverse_ask_bps,\
        reversion_achieved,reversion_bps,\
        mm_edge_bid_bps,mm_edge_ask_bps,mm_viable"
    ).unwrap();

    println!("  [HYPE] lade Ticks …");
    let ticks = load_l2_ticks(conn);
    
    if ticks.len() < 20 {
        println!("  [HYPE] ⚠ zu wenig Ticks ({})", ticks.len()); 
        return;
    }

    let ts_min = ticks.first().map(|t| t.ts_ms).unwrap_or(0);
    let ts_max = ticks.last().map(|t| t.ts_ms).unwrap_or(0);
    let trades = load_trades(conn, ts_min, ts_max + MM_HOLD_MS + MM_ADVERSE_MS);
    
    println!("  [HYPE] {} L2-Ticks | {} Trades", ticks.len(), trades.len());
    let sampled = sample_ticks(&ticks, TARGET_TICKS_PER_ASSET);

    // ── Analyse-Tracker für Ghost-Direction → mm_viable Korrelation ─────────
    let mut ghost_viable_stats: std::collections::HashMap<String, (u64, u64)> = 
        std::collections::HashMap::new();  // "bid"/"ask"/"neutral" → (viable_count, total_count)

    let mut asset_rows = 0usize;
    let mut asset_viable = 0usize;
    let mut all_adverse_bps: Vec<f64> = Vec::new();

    for &src_idx in &sampled {
        let curr = &ticks[src_idx];
        
        // Filter: Spread-Bounds und Book-Validität
        if curr.spread_bps > SPREAD_BPS_MAX || curr.spread_bps < 0.01 { continue; }
        if curr.bids.is_empty() || curr.asks.is_empty() { continue; }
        if ts_max < curr.ts_ms + MM_HOLD_MS + MM_REVERSION_MS { continue; }

        let prev = if src_idx > 0 { Some(&ticks[src_idx - 1]) } else { None };
        let ctx = compute_tick_ctx(curr, prev, &ticks, src_idx);
        let tgt = compute_mm_targets(curr, &ticks, &trades, src_idx);

        // Track Ghost-Direction → mm_viable für spätere Analyse
        if tgt.mm_viable == 1 { 
            asset_viable += 1; 
            let entry = ghost_viable_stats.entry(ctx.ghost_direction.clone()).or_insert((0, 0));
            entry.0 += 1;  // viable_count
            entry.1 += 1;  // total_count
        } else {
            let entry = ghost_viable_stats.entry(ctx.ghost_direction.clone()).or_insert((0, 0));
            entry.1 += 1;  // nur total_count erhöhen
        }

        // Collect adverse selection samples for Kalman export
        let avg_adv = (tgt.adverse_bid_bps + tgt.adverse_ask_bps) / 2.0;
        all_adverse_bps.push(avg_adv);

        // CSV-Output: ghost_direction als String-Spalte
        writeln!(wtr,
            "{},{:.8},{:.6},{:.6},{:.6},{:.6},{},{:.6},{:.6},{:.6},{:.6},{:.6},\
            {:.4},{:.4},{:.4},{:.4},{:.4},{:.4},{:.6},{:.6},{:.4},{:.6},\
            {:.4},{:.4},{:.6},{:.6},{:.6},{:.6},{:.2},\
            {:.4},{:.4},{:.6},{:.6},{},{:.6},{:.6},{:.6},{}",
            curr.ts_ms, curr.mid,
            ctx.mrp, ctx.entropy, ctx.harmony, ctx.ghost_ratio, ctx.ghost_direction,
            ctx.vpin, ctx.vola_hz, ctx.z_nrg, ctx.vel, ctx.acc,
            ctx.book_depth_bid, ctx.book_depth_ask, ctx.bid1_sz, ctx.ask1_sz,
            ctx.b2b1_ratio, ctx.a2a1_ratio,
            ctx.spread_stability, ctx.ofi_delta, ctx.spread_bps, ctx.ofi,
            ctx.bid1_queue_proxy, ctx.ask1_queue_proxy, ctx.spread_trend,
            ctx.bid_ask_depth_ratio, ctx.l1_l5_ratio_bid, ctx.l1_l5_ratio_ask,
            ctx.tick_gap_ms,
            tgt.fill_prob_bid, tgt.fill_prob_ask,
            tgt.adverse_bid_bps, tgt.adverse_ask_bps,
            tgt.reversion_achieved, tgt.reversion_bps,
            tgt.mm_edge_bid_bps, tgt.mm_edge_ask_bps, tgt.mm_viable
        ).unwrap();

        asset_rows += 1;
    }

    // ── Ghost-Direction Analyse-Output ─────────────────────────────────────
    println!("\n  [MM] Ghost-Direction → mm_viable Analyse:");
    let mut ghost_dirs: Vec<_> = ghost_viable_stats.iter().collect();
    ghost_dirs.sort_by_key(|(dir, _)| *dir);
    
    for (dir, (viable, total)) in ghost_dirs {
        let rate = if *total > 0 { *viable as f64 / *total as f64 * 100.0 } else { 0.0 };
        println!("    {:>8}: {:>4}/{:<4} viable ({:>5.2}%)", 
            dir, viable, total, rate);
    }
    
    let overall_rate = if asset_rows > 0 { 
        asset_viable as f64 / asset_rows as f64 * 100.0 
    } else { 0.0 };
    
    println!("  [MM] ✓ {} Zeilen | viable={} ({:.1}%)",
        asset_rows, asset_viable, overall_rate);

    wtr.flush().ok();

    // ── Kalman Config Export ──────────────────────────────────────────────
    if !all_adverse_bps.is_empty() {
        let n = all_adverse_bps.len() as f64;
        let mean = all_adverse_bps.iter().sum::<f64>() / n;
        let variance = all_adverse_bps.iter()
            .map(|x| (x - mean).powi(2))
            .sum::<f64>() / n;

        let process_noise = (variance * 0.01).max(0.001);
        let sensor_noise = (variance * 4.0).max(0.5);

        let config = serde_json::json!({
            "baseline_bps": (mean * 1000.0).round() / 1000.0,
            "variance": (variance * 1000.0).round() / 1000.0,
            "process_noise": (process_noise * 10000.0).round() / 10000.0,
            "sensor_noise": (sensor_noise * 1000.0).round() / 1000.0,
        });
        let config_json = serde_json::to_string_pretty(&config).unwrap();

        // 1) Probe-Suite-Output (Archiv)
        let config_path = format!("{out_dir}/kalman_config_mm.json");
        std::fs::write(&config_path, &config_json)
            .unwrap_or_else(|e| eprintln!("⚠️ Kalman-Config schreiben fehlgeschlagen: {e}"));
        println!("  [KALMAN] Config exportiert → {config_path}");

        // 2) Live-Interface: data/probes/
        let live_cfg_path = std::path::PathBuf::from(out_dir)
            .parent()
            .and_then(|p| p.parent())
            .map(|p| p.join("probes").join("kalman_config_mm.json"));
            
        if let Some(ref lp) = live_cfg_path {
            if let Some(parent) = lp.parent() {
                std::fs::create_dir_all(parent).ok();
            }
            std::fs::write(lp, &config_json)
                .unwrap_or_else(|e| eprintln!("⚠️ Live-Interface schreiben fehlgeschlagen: {e}"));
            println!("  [KALMAN] Live-Interface  → {}", lp.display());
        }

        println!("           baseline={:.3} bps | variance={:.4} | Q={:.4} | R={:.3}",
            mean, variance, process_noise, sensor_noise);

        // probes.db schreiben
        if run_id > 0 {
            let prior_row = KalmanPriorRow {
                baseline_bps:  (mean * 1000.0).round() / 1000.0,
                variance:      (variance * 1000.0).round() / 1000.0,
                process_noise: (process_noise * 10000.0).round() / 10000.0,
                sensor_noise:  (sensor_noise * 1000.0).round() / 1000.0,
                n_samples:     all_adverse_bps.len() as i64,
            };
            match probe_store::write_kalman_prior(pconn, run_id, &prior_row) {
                Ok(_)  => println!("  [KALMAN] Priors → probes.db"),
                Err(e) => eprintln!("  [KALMAN] ⚠ probes.db Fehler: {}", e),
            }
        }
    }
    
    println!("[MM] abgeschlossen → {out_path}");
}

// ── MM-Zielgrößen [C1][C2][C3] ───────────────────────────────────────────────
fn compute_mm_targets(
    curr: &L2Tick, 
    ticks: &[L2Tick], 
    trades: &[RawTrade], 
    idx: usize
) -> MmTargets {
    let mid0 = curr.mid;
    let t0   = curr.ts_ms;
    
    if mid0 <= 0.0 || curr.bids.is_empty() || curr.asks.is_empty() { 
        return MmTargets::default(); 
    }

    let bid1_px = curr.bids[0].0;
    let bid1_sz = curr.bids[0].1;
    let ask1_px = curr.asks[0].0;
    let ask1_sz = curr.asks[0].1;

    let t_hold_end = t0 + MM_HOLD_MS;
    let t_adv_end  = t_hold_end + MM_ADVERSE_MS;
    let t_rev_end  = t_hold_end + MM_REVERSION_MS;

    // [C1] Fill probability
    let window = trades_in_window(trades, t0, t_hold_end);
    
    let fill_prob_bid = {
        let q_thr = (bid1_sz * QUEUE_DEPTH_FACTOR).max(1e-9);
        window.iter()
            .filter(|t| t.side == -1 && t.price <= bid1_px * 1.0001)
            .map(|t| t.size / q_thr)
            .sum::<f64>()
            .min(1.0)
    };
    
    let fill_prob_ask = {
        let q_thr = (ask1_sz * QUEUE_DEPTH_FACTOR).max(1e-9);
        window.iter()
            .filter(|t| t.side == 1 && t.price >= ask1_px * 0.9999)
            .map(|t| t.size / q_thr)
            .sum::<f64>()
            .min(1.0)
    };

    // [C2] Adverse selection
    let t_fill_fallback = t0 + MM_HOLD_MS / 2;
    
    let t_first_bid = window.iter()
        .find(|t| t.side == -1 && t.price <= bid1_px * 1.0001)
        .map(|t| t.ts_ms);
    let t_first_ask = window.iter()
        .find(|t| t.side == 1 && t.price >= ask1_px * 0.9999)
        .map(|t| t.ts_ms);

    let mid_fill_bid = find_mid_at(ticks, idx, t_first_bid.unwrap_or(t_fill_fallback))
        .unwrap_or(mid0);
    let mid_fill_ask = find_mid_at(ticks, idx, t_first_ask.unwrap_or(t_fill_fallback))
        .unwrap_or(mid0);
    let mid_after    = find_mid_at(ticks, idx, t_adv_end).unwrap_or(mid0);

    let adverse_bid_bps = if mid_fill_bid > 0.0 {
        ((mid_fill_bid - mid_after) / mid_fill_bid * 10_000.0).max(0.0)
    } else { 0.0 };
    
    let adverse_ask_bps = if mid_fill_ask > 0.0 {
        ((mid_after - mid_fill_ask) / mid_fill_ask * 10_000.0).max(0.0)
    } else { 0.0 };

    // [C3] Reversion
    let half_spread_abs = (curr.spread_bps / 2.0 / 10_000.0) * mid0;
    let rev_lo = mid0 - half_spread_abs;
    let rev_hi = mid0 + half_spread_abs;
    
    let t_rev_start = [t_first_bid, t_first_ask]
        .iter().filter_map(|x| *x).min()
        .unwrap_or(t_fill_fallback);

    let mut rev_achieved = false;
    let mut best_rev_bps = 0.0_f64;
    
    for t in &ticks[idx..] {
        if t.ts_ms <= t_rev_start { continue; }
        if t.ts_ms >  t_rev_end   { break;    }
        if t.mid >= rev_lo && t.mid <= rev_hi { rev_achieved = true; }
        
        let rev_bps = if t.mid > mid0 {
            (t.mid - mid0) / mid0 * 10_000.0
        } else {
            (mid0 - t.mid) / mid0 * 10_000.0
        };
        best_rev_bps = best_rev_bps.max(rev_bps);
    }

    // MM Edge calculation
    let close_cost      = if rev_achieved { 0.0 } else { TAKER_FEE_BPS };
    let mm_edge_bid_bps = REBATE_BPS - adverse_bid_bps - close_cost;
    let mm_edge_ask_bps = REBATE_BPS - adverse_ask_bps - close_cost;
    let mm_viable       = u8::from(mm_edge_bid_bps.max(mm_edge_ask_bps) > MM_VIABLE_THRESHOLD_BPS);

    MmTargets {
        fill_prob_bid,
        fill_prob_ask,
        adverse_bid_bps,
        adverse_ask_bps,
        reversion_achieved: u8::from(rev_achieved),
        reversion_bps: best_rev_bps,
        mm_edge_bid_bps,
        mm_edge_ask_bps,
        mm_viable,
    }
}

// ── Tick-Kontext mit Ghost-Direction ─────────────────────────────────────────
fn compute_tick_ctx(
    curr: &L2Tick, 
    prev: Option<&L2Tick>, 
    hist: &[L2Tick], 
    idx: usize
) -> TickCtx {
    let mid = curr.mid;
    
    let mrp         = compute_mrp(&curr.bids, &curr.asks);
    let entropy     = compute_entropy(&curr.bids, &curr.asks);
    let harmony     = compute_harmony(&curr.bids, &curr.asks);
    let ghost_ratio = compute_ghost_ratio(curr, prev);
    
    // ← NEU: Ghost-Direction berechnen
    let ghost_direction = compute_ghost_direction(curr, prev);
    
    let vpin        = compute_vpin(hist, idx);
    let vola_hz     = compute_vola_hz(hist, idx);
    let z_nrg       = vola_hz * vola_hz * (curr.spread_bps / 10_000.0 + 1.0);
    let (vel, acc)  = compute_vel_acc(hist, idx, mid);
    
    let book_depth_bid: f64 = curr.bids.iter().map(|(_, s)| s).sum();
    let book_depth_ask: f64 = curr.asks.iter().map(|(_, s)| s).sum();
    
    let bid1_sz = curr.bids.first().map(|(_, s)| *s).unwrap_or(0.0);
    let ask1_sz = curr.asks.first().map(|(_, s)| *s).unwrap_or(0.0);
    let bid2_sz = curr.bids.get(1).map(|(_, s)| *s).unwrap_or(0.0);
    let ask2_sz = curr.asks.get(1).map(|(_, s)| *s).unwrap_or(0.0);
    
    let b2b1_ratio = if bid1_sz > 1e-9 { (bid2_sz / bid1_sz).clamp(0.0, 10.0) } else { 0.0 };
    let a2a1_ratio = if ask1_sz > 1e-9 { (ask2_sz / ask1_sz).clamp(0.0, 10.0) } else { 0.0 };
    
    let spread_stability = prev.filter(|p| p.spread_bps > 0.01)
        .map(|p| ((curr.spread_bps - p.spread_bps).abs() / p.spread_bps).clamp(0.0, 5.0))
        .unwrap_or(0.0);
    
    let ofi_delta = prev.map(|p| (curr.ofi - p.ofi).clamp(-2.0, 2.0)).unwrap_or(0.0);
    
    let median_bid = median_size(&curr.bids);
    let median_ask = median_size(&curr.asks);
    
    let bid1_queue_proxy = if median_bid > 1e-9 { 
        (bid1_sz / median_bid).clamp(0.0, 20.0) 
    } else { 1.0 };
    
    let ask1_queue_proxy = if median_ask > 1e-9 { 
        (ask1_sz / median_ask).clamp(0.0, 20.0) 
    } else { 1.0 };
    
    let spread_trend = compute_spread_trend(hist, idx);
    
    let bid_ask_depth_ratio = if book_depth_ask > 1e-9 {
        (book_depth_bid / book_depth_ask).clamp(0.0, 10.0)
    } else { 1.0 };
    
    let bid_l5: f64 = curr.bids.iter().take(5).map(|(_, s)| s).sum();
    let ask_l5: f64 = curr.asks.iter().take(5).map(|(_, s)| s).sum();
    
    let l1_l5_ratio_bid = if bid_l5 > 1e-9 { 
        (bid1_sz / bid_l5).clamp(0.0, 1.0) 
    } else { 0.0 };
    
    let l1_l5_ratio_ask = if ask_l5 > 1e-9 { 
        (ask1_sz / ask_l5).clamp(0.0, 1.0) 
    } else { 0.0 };
    
    let tick_gap_ms = prev.map(|p| (curr.ts_ms - p.ts_ms).max(0) as f64).unwrap_or(0.0);

    TickCtx {
        mrp, entropy, harmony, ghost_ratio, ghost_direction,  // ← ghost_direction hinzugefügt
        vpin, vola_hz, z_nrg, vel, acc,
        book_depth_bid, book_depth_ask, bid1_sz, ask1_sz, b2b1_ratio, a2a1_ratio,
        spread_stability, ofi_delta, spread_bps: curr.spread_bps, ofi: curr.ofi,
        bid1_queue_proxy, ask1_queue_proxy, spread_trend,
        bid_ask_depth_ratio, l1_l5_ratio_bid, l1_l5_ratio_ask, tick_gap_ms,
    }
}

// ── NEU: Ghost-Direction Berechnung ──────────────────────────────────────────
// 
// Logik (konsistent mit h2_ghost_timing.rs):
// 1. Berechne "verschwundene" Liquidität auf Bid- und Ask-Seite
// 2. Wenn eine Seite > GHOST_DIR_RATIO (1.2×) dominanter → diese Richtung
// 3. Sonst → "neutral" (symmetrisches Ghost-Event oder kein klares Signal)
//
// Interpretation für MM-Strategie:
// - "bid": Bid-Liquidität verschwindet → potenzieller Aufwärtsdruck → Ask-Quote riskant
// - "ask": Ask-Liquidität verschwindet → potenzieller Abwärtsdruck → Bid-Quote riskant  
// - "neutral": Symmetrisches Ghost → MM-Edge weniger gestört → höhere viable-Rate erwartet
fn compute_ghost_direction(curr: &L2Tick, prev: Option<&L2Tick>) -> String {
    if let Some(p) = prev {
        // Bid-seitig verschwundene Liquidität
        let bid_gone: f64 = p.bids.iter()
            .zip(curr.bids.iter())
            .map(|(prev_lvl, curr_lvl)| {
                // Nur zählen, wenn Preis gleich (gleiche Level) und Size gesunken
                if (prev_lvl.0 - curr_lvl.0).abs() < 1e-8 {
                    (prev_lvl.1 - curr_lvl.1).max(0.0)
                } else {
                    0.0
                }
            })
            .sum();
        
        // Ask-seitig verschwundene Liquidität
        let ask_gone: f64 = p.asks.iter()
            .zip(curr.asks.iter())
            .map(|(prev_lvl, curr_lvl)| {
                if (prev_lvl.0 - curr_lvl.0).abs() < 1e-8 {
                    (prev_lvl.1 - curr_lvl.1).max(0.0)
                } else {
                    0.0
                }
            })
            .sum();
        
        // Richtungs-Klassifizierung mit Hysterese (GHOST_DIR_RATIO)
        if bid_gone > ask_gone * GHOST_DIR_RATIO {
            "bid".to_string()
        } else if ask_gone > bid_gone * GHOST_DIR_RATIO {
            "ask".to_string()
        } else {
            "neutral".to_string()
        }
    } else {
        "neutral".to_string()  // Kein Vorgänger → neutral als Default
    }
}

// ── Hilfsfunktionen (unverändert) ────────────────────────────────────────────
fn compute_mrp(bids: &[(f64,f64)], asks: &[(f64,f64)]) -> f64 {
    let bv: f64 = bids.iter().map(|(_, s)| s).sum();
    let av: f64 = asks.iter().map(|(_, s)| s).sum();
    let t = bv + av;
    if t < 1e-12 { return 0.0; }
    ((bv - av) / t).clamp(-1.0, 1.0)
}

fn compute_harmony(bids: &[(f64,f64)], asks: &[(f64,f64)]) -> f64 {
    let all: Vec<f64> = bids.iter().chain(asks.iter())
        .map(|(_, s)| *s).filter(|&s| s > 0.0).collect();
    let n = all.len() as f64; 
    if n < 2.0 { return 0.5; }
    
    let total: f64 = all.iter().sum(); 
    if total < 1e-12 { return 0.5; }
    
    let mut sorted = all.clone(); 
    sorted.sort_by(|a, b| a.partial_cmp(b).unwrap());
    
    let gs: f64 = sorted.iter().enumerate()
        .map(|(i, v)| (2.0*(i as f64+1.0)-n-1.0)*v).sum();
    
    (1.0 - gs / (n * total)).clamp(0.0, 1.0)
}

fn compute_entropy(bids: &[(f64,f64)], asks: &[(f64,f64)]) -> f64 {
    let sizes: Vec<f64> = bids.iter().chain(asks.iter())
        .map(|(_, s)| *s).filter(|&s| s > 0.0).collect();
    let total: f64 = sizes.iter().sum();
    
    if total < 1e-12 || sizes.len() < 2 { return 0.0; }
    
    let n = sizes.len() as f64;
    let h: f64 = sizes.iter().map(|s| { 
        let p = s/total; 
        if p > 0.0 { -p*p.ln() } else { 0.0 } 
    }).sum();
    
    (h / n.ln()).clamp(0.0, 1.0)
}

fn compute_ghost_ratio(curr: &L2Tick, prev: Option<&L2Tick>) -> f64 {
    if let Some(p) = prev {
        use std::collections::HashSet;
        let cs: HashSet<u64> = curr.bids.iter()
            .map(|(px,_)| (*px*1_000_000.0).round() as u64).collect();
        let ps: HashSet<u64> = p.bids.iter()
            .map(|(px,_)| (*px*1_000_000.0).round() as u64).collect();
        return (ps.difference(&cs).count() as f64 / ps.len().max(1) as f64)
            .clamp(0.0, 1.0);
    }
    0.0
}

fn compute_vpin(hist: &[L2Tick], idx: usize) -> f64 {
    let start = idx.saturating_sub(20);
    if idx == 0 { return 0.5; }
    
    let slice = &hist[start..=idx];
    if slice.len() < 2 { return 0.5; }
    
    let (mut pos, mut neg) = (0usize, 0usize);
    for w in slice.windows(2) {
        let r = w[1].mid - w[0].mid;
        if r > 0.0 { pos += 1 } else if r < 0.0 { neg += 1 }
    }
    ((pos as f64 / (pos+neg).max(1) as f64 - 0.5).abs() * 2.0).clamp(0.0, 1.0)
}

fn compute_vola_hz(hist: &[L2Tick], idx: usize) -> f64 {
    let start = idx.saturating_sub(20);
    let slice = &hist[start..=idx];
    if slice.len() < 3 { return 0.0; }
    
    let rets: Vec<f64> = slice.windows(2)
        .map(|w| if w[0].mid > 0.0 { 
            (w[1].mid - w[0].mid) / w[0].mid 
        } else { 0.0 })
        .collect();
    
    let mean = rets.iter().sum::<f64>() / rets.len() as f64;
    let var  = rets.iter().map(|r| (r-mean).powi(2)).sum::<f64>() / rets.len() as f64;
    
    let t_ms = slice.last().unwrap().ts_ms - slice.first().unwrap().ts_ms;
    let hz   = if t_ms > 0 { 
        (slice.len() as f64 - 1.0) / (t_ms as f64 / 1_000.0) 
    } else { 1.0 };
    
    (var.sqrt() * hz).clamp(0.0, 100.0)
}

fn compute_vel_acc(hist: &[L2Tick], idx: usize, mid: f64) -> (f64, f64) {
    if idx < 2 { return (0.0, 0.0); }
    
    let p1 = &hist[idx-1]; 
    let p2 = &hist[idx-2];
    
    let dt1 = (hist[idx].ts_ms - p1.ts_ms).max(1) as f64;
    let dt2 = (p1.ts_ms - p2.ts_ms).max(1) as f64;
    
    let vel = (mid - p1.mid) / p1.mid.max(1e-12) / dt1 * 1_000.0;
    let prev_vel = (p1.mid - p2.mid) / p2.mid.max(1e-12) / dt2 * 1_000.0;
    let acc = (vel - prev_vel) / ((dt1 + dt2) * 0.5) * 1_000.0;
    
    (vel.clamp(-1.0, 1.0), acc.clamp(-1.0, 1.0))
}

fn compute_spread_trend(hist: &[L2Tick], idx: usize) -> f64 {
    let n = SPREAD_TREND_WINDOW;
    if idx < n { return 0.0; }
    
    let slice = &hist[idx-n+1..=idx];
    let n_f = n as f64;
    let mean_x = (n_f - 1.0) / 2.0;
    let mean_y = slice.iter().map(|t| t.spread_bps).sum::<f64>() / n_f;
    
    let cov: f64 = slice.iter().enumerate()
        .map(|(i, t)| (i as f64 - mean_x) * (t.spread_bps - mean_y)).sum();
    let var_x: f64 = (0..n).map(|i| (i as f64 - mean_x).powi(2)).sum();
    
    if var_x < 1e-12 { return 0.0; }
    (cov / var_x).clamp(-10.0, 10.0)
}

fn median_size(levels: &[(f64, f64)]) -> f64 {
    if levels.is_empty() { return 0.0; }
    let mut sizes: Vec<f64> = levels.iter().map(|(_, s)| *s).collect();
    sizes.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    sizes[sizes.len() / 2]
}

fn trades_in_window(trades: &[RawTrade], t_start: i64, t_end: i64) -> &[RawTrade] {
    let lo = trades.partition_point(|t| t.ts_ms < t_start);
    let hi = trades.partition_point(|t| t.ts_ms <= t_end);
    &trades[lo..hi]
}

fn find_mid_at(ticks: &[L2Tick], from_idx: usize, target_ts: i64) -> Option<f64> {
    for t in &ticks[from_idx..] { 
        if t.ts_ms >= target_ts { return Some(t.mid); } 
    }
    None
}

fn sample_ticks(ticks: &[L2Tick], target: usize) -> Vec<usize> {
    let n = ticks.len();
    if n <= target { return (0..n).collect(); }
    let stride = n as f64 / target as f64;
    (0..target).map(|i| ((i as f64 * stride) as usize).min(n - 1)).collect()
}

// ── DB-Laden ─────────────────────────────────────────────────────────────────
fn load_l2_ticks(conn: &Connection) -> Vec<L2Tick> {
    common::load_ticks_raw(conn).into_iter().map(|t| {
        let mut bids = Vec::with_capacity(20);
        let mut asks = Vec::with_capacity(20);
        for i in 0..20 {
            if t.b_px[i] > 0.0 && t.b_sz[i] > 0.0 { 
                bids.push((t.b_px[i], t.b_sz[i])); 
            }
            if t.a_px[i] > 0.0 && t.a_sz[i] > 0.0 { 
                asks.push((t.a_px[i], t.a_sz[i])); 
            }
        }
        L2Tick {
            ts_ms: t.timestamp,
            mid: t.mid,
            spread_bps: t.spread,
            ofi: t.ofi,
            bids, asks
        }
    }).collect()
}

fn load_trades(conn: &Connection, ts_min: i64, ts_max: i64) -> Vec<RawTrade> {
    let sql = "SELECT timestamp, side, price, size FROM trades
        WHERE timestamp>=?1 AND timestamp<=?2 AND price>0 AND size>0
        ORDER BY timestamp ASC";
    
    let mut stmt = conn.prepare(sql).unwrap();
    stmt.query_map(params![ts_min, ts_max], |row| {
        let ts:     i64    = row.get(0)?;
        let side_s: String = row.get::<_,String>(1).unwrap_or_default();
        let price:  f64    = row.get::<_,f64>(2).unwrap_or(0.0);
        let size:   f64    = row.get::<_,f64>(3).unwrap_or(0.0);
        let side: i8 = if side_s == "B" { 1 } else { -1 };
        Ok(RawTrade { ts_ms: ts, price, size, side })
    }).unwrap().filter_map(|r| r.ok()).collect()
}