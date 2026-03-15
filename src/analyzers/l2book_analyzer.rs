// HYPE/src/analyzers/l2book_analyzer.rs
// HYPE-only — angepasst vom Researcher v5.7.1
//
// SQL-Anpassungen:
//   - Tabelle: l2_book_deep → l2_book
//   - WHERE symbol = ?1 entfernt (single-asset)
//   - is_heartbeat = 0 entfernt (kein Heartbeat-Feld in HYPE-Schema)
//   - Spaltenreihenfolge: timestamp(0), mid(1), spread_bps(2), ofi(3),
//     b1_px(4), b1_sz(5), ..., b20_px(42), b20_sz(43),
//     a1_px(44), a1_sz(45), ..., a20_px(82), a20_sz(83)
//
// Strukt-Änderungen:
//   - Alle Sub-Analyzer liefern jetzt eigene *Dna-Structs statt Tupel
//   - L2Dna ist das zusammengefasste Resultat für profile_builder (Phase 2)
//   - mlofi_exp aus trades_analyzer integriert (bestes Signal laut O5-Probe)
//   - hype_composite_z als kombinierter Score vorberechnet

use rusqlite::Connection;
use serde::{Deserialize, Serialize};
use anyhow::{bail, Result};

use super::adverse_selection;
use super::book_integrity;
use super::ctx_analyzer::CtxDna;
use super::exit_analyzer;
use super::jump_detector;
use super::quantum_heatmap;
use super::regime_analyzer;

/// Interne Darstellung einer L2-Zeile aus der DB.
/// bids/asks: [(size, price); 20] — identisch zum Researcher
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct L2Row {
    pub timestamp: i64,
    pub bids: [(f64, f64); 20],  // (size, price)
    pub asks: [(f64, f64); 20],  // (size, price)
}

/// Vollständige L2-Analyse für HYPE
#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct L2Dna {
    // Regime
    pub stationary_score:         f64,
    pub mean_reversion_pressure:  f64,
    pub oscillatory_probability:  f64,
    pub entropy_z:                f64,
    pub vola_relative:            f64,
    pub regime_label:             String,

    // Context (injiziert)
    pub funding_skew:             f64,
    pub funding_regime:           String,
    pub oi_velocity:              f64,
    pub market_gravity_score:     f64,

    // Execution
    pub whale_execution_style:    f64,
    pub sweep_velocity:           f64,
    pub tau_ms:                   u64,
    pub tau_long_ms:              u64,
    pub tau_short_ms:             u64,
    pub vol_threshold_exit:       f64,
    pub z_score_reversion:        f64,
    pub max_spread_mult:          f64,   // Spread-Gate: Quote nur bis max_spread_mult × avg_spread
    pub exhaustion_signal:        f64,
    pub reversion_delay_ms:       u64,

    // Micro-DNA
    pub avg_tick_gap_ms:          f64,
    pub battle_zone_density:      f64,
    pub usd_to_quantum_impact:    f64,
    pub effective_depth_limit:    i32,
    pub ghost_liquidity_ratio:    f64,
    pub ghost_direction:          String,
    pub ghost_z:                  f64,
    pub jump_intensity:           f64,
    pub jump_direction_bias:      f64,

    // Flow
    pub mlofi_current:            f64,  // gewichteter MLOFI aus letztem Snapshot
    pub micro_price_lead:         f64,
    pub inventory_risk_score:     f64,
    pub imbalance_flip_rate:      f64,
    pub informed_trade_pressure:  f64,

    // Composite
    pub hype_composite_z:         f64,  // gewichteter Score für MM-Gate

    pub transition_matrix: std::collections::HashMap<String, f64>,
}

impl L2Dna {
    pub fn default() -> Self {
        Self {
            stationary_score:        0.5,
            mean_reversion_pressure: 0.01,
            oscillatory_probability: 0.5,
            entropy_z:               0.1,
            vola_relative:           0.01,
            regime_label:            "Oscillatory".into(),
            funding_skew:            0.0,
            funding_regime:          "neutral".into(),
            oi_velocity:             0.0,
            market_gravity_score:    1.0,
            whale_execution_style:   0.0,
            sweep_velocity:          0.0,
            tau_ms:                  60_000,
            tau_long_ms:             225_000,
            tau_short_ms:            270_000,
            vol_threshold_exit:      0.001,
            z_score_reversion:       0.5,
            max_spread_mult:         2.5,
            exhaustion_signal:       0.0,
            reversion_delay_ms:      460,
            avg_tick_gap_ms:         234.0,
            battle_zone_density:     10.0,
            usd_to_quantum_impact:   0.0,
            effective_depth_limit:   20,
            ghost_liquidity_ratio:   0.057,
            ghost_direction:         "neutral".into(),
            ghost_z:                 1.0,
            jump_intensity:          0.01,
            jump_direction_bias:     0.0,
            mlofi_current:           0.0,
            micro_price_lead:        0.5,
            inventory_risk_score:    0.5,
            imbalance_flip_rate:     0.5,
            informed_trade_pressure: 0.5,
            hype_composite_z:        0.0,
            transition_matrix:       std::collections::HashMap::new(),
        }
    }
}

pub fn run(
    conn:      &Connection,
    ctx:       Option<&CtxDna>,
    tick_gap:  f64,   // aus trades_analyzer.avg_tick_gap_ms
    mlofi_exp: f64,   // aus trades_analyzer.mlofi_exp (bestes Signal O5)
) -> Result<L2Dna> {
    // Dynamisches LIMIT: ~10 Sekunden Daten basierend auf tick_gap
    // Min: 200 Rows, Max: 2000 Rows
    let limit = (10_000_000.0 / tick_gap.max(100.0)).clamp(200.0, 2000.0) as i64;

    // Spaltenreihenfolge HYPE l2_book:
    // 0: timestamp
    // 1: mid        (vorberechnet — nicht genutzt in L2Row)
    // 2: spread_bps (vorberechnet — nicht genutzt in L2Row)
    // 3: ofi        (vorberechnet — nicht genutzt in L2Row)
    // 4..43: b1_px, b1_sz, b2_px, b2_sz, ...
    // 44..83: a1_px, a1_sz, ...
    let mut stmt = conn.prepare(&format!(
        "SELECT timestamp,
                b1_px, b1_sz, b2_px, b2_sz, b3_px, b3_sz, b4_px, b4_sz, b5_px, b5_sz,
                b6_px, b6_sz, b7_px, b7_sz, b8_px, b8_sz, b9_px, b9_sz, b10_px, b10_sz,
                b11_px, b11_sz, b12_px, b12_sz, b13_px, b13_sz, b14_px, b14_sz, b15_px, b15_sz,
                b16_px, b16_sz, b17_px, b17_sz, b18_px, b18_sz, b19_px, b19_sz, b20_px, b20_sz,
                a1_px, a1_sz, a2_px, a2_sz, a3_px, a3_sz, a4_px, a4_sz, a5_px, a5_sz,
                a6_px, a6_sz, a7_px, a7_sz, a8_px, a8_sz, a9_px, a9_sz, a10_px, a10_sz,
                a11_px, a11_sz, a12_px, a12_sz, a13_px, a13_sz, a14_px, a14_sz, a15_px, a15_sz,
                a16_px, a16_sz, a17_px, a17_sz, a18_px, a18_sz, a19_px, a19_sz, a20_px, a20_sz
         FROM l2_book
         WHERE b1_px IS NOT NULL
         ORDER BY timestamp DESC LIMIT {}",
        limit
    ))?;

    let rows: Vec<L2Row> = stmt
        .query_map([], |row| {
            let ts: i64 = row.get(0)?;
            let mut bids = [(0.0f64, 0.0f64); 20];
            let mut asks = [(0.0f64, 0.0f64); 20];

            for i in 0..20 {
                // b_base: col 1 + i*2 = b{i+1}_px, col 2 + i*2 = b{i+1}_sz
                let b_base = 1 + i * 2;
                // a_base: col 41 + i*2 = a{i+1}_px, col 42 + i*2 = a{i+1}_sz
                let a_base = 41 + i * 2;
                // L2Row.bids[i] = (size, price) — identisch Researcher-Konvention
                bids[i] = (
                    row.get::<_, f64>(b_base + 1).unwrap_or(0.0), // sz
                    row.get::<_, f64>(b_base).unwrap_or(0.0),     // px
                );
                asks[i] = (
                    row.get::<_, f64>(a_base + 1).unwrap_or(0.0), // sz
                    row.get::<_, f64>(a_base).unwrap_or(0.0),     // px
                );
            }
            Ok(L2Row { timestamp: ts, bids, asks })
        })?
        .filter_map(|r| r.ok())
        .collect();

    if rows.is_empty() {
        bail!("Keine validen L2-Daten in der DB — noch zu wenige Rows?");
    }

    // ── MLOFI aus letztem Snapshot ─────────────────────────────────────────
    // Exponentiell gewichteter MLOFI über 20 Levels (mlofi_decay=0.1 für HYPE)
    let latest     = &rows[0];
    let mut mlofi_sum  = 0.0f64;
    let mut weight_sum = 0.0f64;
    for i in 0..20 {
        let weight = 1.0 / (i + 1) as f64;
        let b_sz   = latest.bids[i].0;
        let a_sz   = latest.asks[i].0;
        if b_sz + a_sz > 0.0 {
            mlofi_sum  += (b_sz - a_sz) / (b_sz + a_sz) * weight;
            weight_sum += weight;
        }
    }
    let mlofi_current = if weight_sum > 0.0 { mlofi_sum / weight_sum } else { 0.0 };

    // Ø-Spread aus allen Rows (für exit_analyzer)
    let avg_spread_bps = rows.iter().filter_map(|r| {
        let b = r.bids[0].1;
        let a = r.asks[0].1;
        let m = (b + a) / 2.0;
        if m > 0.0 { Some((a - b) / m * 10_000.0) } else { None }
    }).sum::<f64>() / rows.len().max(1) as f64;

    // ── Sub-Analyzer ──────────────────────────────────────────────────────
    let regime   = regime_analyzer::analyze(&rows);
    let integrity = book_integrity::analyze(&rows);
    let heatmap  = quantum_heatmap::analyze(&rows);

    // normalized_impact: USD-Impact pro 10k — fließt in Logging und composite_z ein
    let normalized_impact = heatmap.normalized_impact;
    let exit     = exit_analyzer::analyze(&rows, avg_spread_bps, tick_gap);
    let jump     = jump_detector::detect_jumps(&rows);
    let adverse  = adverse_selection::analyze(&rows);

    // ── Context injizieren ────────────────────────────────────────────────
    let funding_skew         = ctx.map(|c| c.funding_skew).unwrap_or(0.0);
    let funding_regime       = ctx.map(|c| c.funding_regime.clone()).unwrap_or("neutral".into());
    let oi_velocity          = ctx.map(|c| c.oi_velocity).unwrap_or(0.0);
    let market_gravity_score = ctx.map(|c| c.market_gravity_score).unwrap_or(1.0);

    // ── Composite-Score für MM-Gate ────────────────────────────────────────
    // normalized_impact dämpft bei hohem USD-Impact (illiquidere Phasen → vorsichtiger)
    // avg_jump_size: große Jumps erhöhen das Risiko → reduzieren composite_z
    let impact_penalty  = (normalized_impact * 2.0).clamp(0.0, 0.15);
    let jump_penalty    = (jump.avg_jump_size * 10.0).clamp(0.0, 0.10);
    let ghost_z_norm    = (integrity.ghost_z / 10.0).clamp(0.0, 1.0);
    let entropy_inv     = 1.0 - regime.entropy_z;
    let hype_composite_z = (
        0.40 * mlofi_exp.clamp(-1.0, 1.0).abs()
      + 0.25 * ghost_z_norm
      + 0.20 * entropy_inv
      + 0.15 * regime.mean_reversion_pressure
      - impact_penalty
      - jump_penalty
    ).clamp(0.0, 1.0);

    Ok(L2Dna {
        stationary_score:        regime.stationary_score,
        mean_reversion_pressure: regime.mean_reversion_pressure,
        oscillatory_probability: regime.oscillatory_probability,
        entropy_z:               regime.entropy_z.max(0.05),
        vola_relative:           regime.vola_relative.max(0.01),
        regime_label:            regime.regime_label,
        transition_matrix:       regime.transition_matrix,

        funding_skew,
        funding_regime,
        oi_velocity,
        market_gravity_score,

        whale_execution_style:   heatmap.whale_execution_style,
        sweep_velocity:          heatmap.sweep_velocity,
        tau_ms:                  exit.tau_ms,
        tau_long_ms:             exit.tau_long_ms,
        tau_short_ms:            exit.tau_short_ms,
        vol_threshold_exit:      exit.vol_threshold_exit,
        z_score_reversion:       exit.z_score_reversion,
        max_spread_mult:         exit.max_spread_mult,
        exhaustion_signal:       exit.exhaustion_signal,
        reversion_delay_ms:      exit.reversion_delay_ms,

        avg_tick_gap_ms:         tick_gap,
        battle_zone_density:     integrity.battle_zone_density,
        usd_to_quantum_impact:   heatmap.usd_to_quantum_impact,
        effective_depth_limit:   integrity.effective_depth_limit,
        ghost_liquidity_ratio:   integrity.ghost_liquidity_ratio,
        ghost_direction:         integrity.ghost_direction,
        ghost_z:                 integrity.ghost_z,
        jump_intensity:          jump.jump_intensity,
        jump_direction_bias:     jump.jump_direction_bias,

        mlofi_current,
        micro_price_lead:        adverse.micro_price_lead,
        inventory_risk_score:    adverse.inventory_risk_score,
        imbalance_flip_rate:     adverse.imbalance_flip_rate,
        informed_trade_pressure: adverse.informed_trade_pressure,

        hype_composite_z,
    })
}
