// HYPE/src/analyzers/trades_analyzer.rs
// HYPE-only — kein symbol-Filter, Tabelle: trades
//
// Gegenüber Researcher v3.8.0:
//   - Tabelle: trades_raw → trades
//   - WHERE symbol = ?1 entfernt (single-asset)
//   - Spalten: side(TEXT 'B'/'S'), size REAL, price REAL
//   - bot_executions entfernt → measured_fill_rate = 0.0 bis Phase 2
//   - Zusätzlich: mlofi_exp (exponentiell gewichteter OFI) für Probe H1
//   - Zusätzlich: buy_size_usd / sell_size_usd Trennung für Flow-Asymmetrie

use rusqlite::Connection;
use serde::{Deserialize, Serialize};
use anyhow::Result;

#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct TradeDna {
    pub avg_tick_gap_ms:    f64,
    pub quantum_step_prob:  f64,  // Anteil Moves die exakt 1 min_tick groß sind
    pub side_bias:          f64,  // (buy_vol - sell_vol) / total_vol ∈ [-1, 1]
    pub avg_trade_size_usd: f64,
    pub vpin:               f64,  // Volume-Synchronised Probability of Informed Trading
    pub price_impact_kyle:  f64,  // Kyle's Lambda: Δprice / Δvolume
    pub mlofi_exp:          f64,  // Exponentiell gewichteter Multi-Level OFI-Proxy aus Trades
    pub measured_fill_rate: f64,  // 0.0 bis bot_executions in Phase 2
}

impl TradeDna {
    pub fn default() -> Self {
        Self {
            avg_tick_gap_ms:    234.0,  // HYPE-Fingerprint
            quantum_step_prob:  0.0,
            side_bias:          0.0,
            avg_trade_size_usd: 0.0,
            vpin:               0.0,
            price_impact_kyle:  0.0,
            mlofi_exp:          0.0,
            measured_fill_rate: 0.0,
        }
    }
}

/// HYPE-Decay für mlofi_exp: schneller Decay weil avg_tick_gap ~234ms
const MLOFI_DECAY: f64 = 0.1;

pub fn run(conn: &Connection) -> Result<TradeDna> {
    // Neueste 20.000 Trades — DESC, dann reverse für chronologische Reihenfolge
    let mut stmt = conn.prepare(
        "SELECT timestamp, side, size, price
         FROM trades
         ORDER BY timestamp DESC LIMIT 20000"
    )?;

    let mut rows: Vec<(i64, String, f64, f64)> = stmt
        .query_map([], |row| {
            Ok((
                row.get::<_, i64>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, f64>(2)?,
                row.get::<_, f64>(3)?,
            ))
        })?
        .filter_map(|r| r.ok())
        .collect();

    rows.reverse(); // chronologisch aufsteigend

    if rows.is_empty() {
        return Ok(TradeDna::default());
    }

    let mut total_usd       = 0.0f64;
    let mut buy_usd         = 0.0f64;
    let mut sell_usd        = 0.0f64;
    let mut tick_gaps       = Vec::<f64>::new();
    let mut quantum_steps   = 0usize;
    let mut last_ts:  i64   = 0;
    let mut last_px:  f64   = 0.0;

    // VPIN-Buckets: 50 gleichgroße Volumen-Segmente
    let total_observed: f64 = rows.iter().map(|r| r.2 * r.3).sum();
    let bucket_size         = (total_observed / 50.0).max(100.0);
    let mut bucket_buy      = 0.0f64;
    let mut bucket_sell     = 0.0f64;
    let mut bucket_imb      = Vec::<f64>::new();

    // Kyle's Lambda: price_end - price_start / total_volume
    let price_start = rows.first().map(|r| r.3).unwrap_or(0.0);
    let price_end   = rows.last().map(|r| r.3).unwrap_or(0.0);

    // min_tick relativ zum Preis (1e-4 = ~0.01% — kleinster sinnvoller Schritt auf HL)
    let first_price = rows[0].3;
    let min_tick    = first_price * 1e-4;

    // mlofi_exp: exponentieller Decay-Akkumulator
    // Positiv = Netto-Kauf-Druck, Negativ = Netto-Verkauf-Druck
    let mut mlofi_acc = 0.0f64;

    for (ts, side, size, price) in &rows {
        let size_usd = size * price;
        let is_buy   = matches!(side.as_str(), "B");

        // Tick-Gap
        if last_ts != 0 {
            let gap = (ts - last_ts) as f64;
            if gap > 0.0 { tick_gaps.push(gap); }
        }

        // Volumen nach Seite
        if is_buy {
            buy_usd      += size_usd;
            bucket_buy   += size_usd;
        } else {
            sell_usd     += size_usd;
            bucket_sell  += size_usd;
        }

        // VPIN-Bucket füllen
        if bucket_buy + bucket_sell >= bucket_size {
            let tot = bucket_buy + bucket_sell;
            bucket_imb.push((bucket_buy - bucket_sell).abs() / tot);
            bucket_buy  = 0.0;
            bucket_sell = 0.0;
        }

        // Quantum-Step: Preisbewegung exakt 1 min_tick
        if last_px > 0.0 {
            let mv = (price - last_px).abs();
            if (mv - min_tick).abs() < min_tick * 0.5 {
                quantum_steps += 1;
            }
        }

        // mlofi_exp: Decay + neuer Flow-Impuls
        // Positiver Kauf → +size_usd, Verkauf → -size_usd, normiert auf bucket_size
        let flow_signal = if is_buy { size_usd } else { -size_usd } / bucket_size.max(1.0);
        mlofi_acc = mlofi_acc * (1.0 - MLOFI_DECAY) + flow_signal * MLOFI_DECAY;

        total_usd += size_usd;
        last_ts    = *ts;
        last_px    = *price;
    }

    let n         = rows.len().max(1);
    let n_gaps    = tick_gaps.len().max(1);
    let avg_gap   = tick_gaps.iter().sum::<f64>() / n_gaps as f64;
    let vpin      = if !bucket_imb.is_empty() {
        bucket_imb.iter().sum::<f64>() / bucket_imb.len() as f64
    } else { 0.0 };
    let side_bias = if total_usd > 0.0 {
        (buy_usd - sell_usd) / total_usd
    } else { 0.0 };
    let kyle_lambda = if total_usd > 0.0 {
        (price_end - price_start).abs() / total_usd
    } else { 0.0 };

    Ok(TradeDna {
        avg_tick_gap_ms:    avg_gap,
        quantum_step_prob:  quantum_steps as f64 / n_gaps as f64,
        side_bias,
        avg_trade_size_usd: total_usd / n as f64,
        vpin,
        price_impact_kyle:  kyle_lambda,
        mlofi_exp:          mlofi_acc.clamp(-1.0, 1.0),
        measured_fill_rate: 0.0,  // Phase 2: bot_executions
    })
}
