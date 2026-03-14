// HYPE/src/analyzers/ctx_analyzer.rs
// HYPE-only — kein symbol-Filter, Tabelle: context
//
// Gegenüber Researcher v3.2.0:
//   - Tabelle: context_raw → context
//   - WHERE symbol = ? entfernt
//   - Spalte: funding → funding_rate
//   - Median-Sliding-Window [C2] beibehalten
//   - Zusätzlich: funding_regime ("positive"/"negative"/"neutral") für Probe H3

use rusqlite::Connection;
use serde::{Deserialize, Serialize};
use anyhow::Result;

const MEDIAN_WINDOW: usize = 50;

#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct CtxDna {
    pub avg_funding_rate:     f64,
    pub funding_skew:         f64,   // (latest - avg) / |avg|
    pub funding_regime:       String, // "positive" | "negative" | "neutral"
    pub oi_velocity:          f64,   // % OI-Änderung pro Sekunde (gleitender Median)
    pub market_gravity_score: f64,   // 1.0 = OI stabil, 0.0 = OI chaotisch
}

fn median(values: &[f64]) -> f64 {
    if values.is_empty() { return 0.0; }
    let mut s = values.to_vec();
    s.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let m = s.len() / 2;
    if s.len() % 2 == 0 { (s[m - 1] + s[m]) / 2.0 } else { s[m] }
}

pub fn run(conn: &Connection) -> Result<CtxDna> {
    // DESC LIMIT 500 → reverse für chronologische Reihenfolge
    let mut stmt = conn.prepare(
        "SELECT funding_rate, open_interest, timestamp
         FROM context
         ORDER BY timestamp DESC LIMIT 500"
    )?;

    let mut rows: Vec<(f64, f64, i64)> = stmt
        .query_map([], |row| {
            Ok((
                row.get::<_, f64>(0)?,  // funding_rate
                row.get::<_, f64>(1)?,  // open_interest
                row.get::<_, i64>(2)?,  // timestamp
            ))
        })?
        .filter_map(|r| r.ok())
        .collect();

    rows.reverse(); // chronologisch

    if rows.len() < 2 {
        return Ok(CtxDna {
            avg_funding_rate:     0.0,
            funding_skew:         0.0,
            funding_regime:       "neutral".into(),
            oi_velocity:          0.0,
            market_gravity_score: 1.0,
        });
    }

    let funding_rates: Vec<f64> = rows.iter().map(|(f, _, _)| *f).collect();
    let oi_values:     Vec<f64> = rows.iter().map(|(_, o, _)| *o).collect();
    let timestamps:    Vec<i64> = rows.iter().map(|(_, _, t)| *t).collect();

    // Durchschnittliche Funding Rate
    let avg_funding_rate = funding_rates.iter().sum::<f64>() / funding_rates.len() as f64;

    // Funding Skew: relative Abweichung der letzten Rate
    let latest_funding = *funding_rates.last().unwrap_or(&0.0);
    let funding_skew = if avg_funding_rate.abs() > 1e-10 {
        (latest_funding - avg_funding_rate) / avg_funding_rate.abs()
    } else { 0.0 };

    // Funding Regime: HYPE-spezifisch relevant für MM-Bias
    // Positives Funding → Long-Bias im Markt → Short-MM-Seite bevorzugen
    let funding_regime = if avg_funding_rate > 1e-5 {
        "positive".into()
    } else if avg_funding_rate < -1e-5 {
        "negative".into()
    } else {
        "neutral".into()
    };

    // OI-Velocity via gleitendem Median (Researcher [C2] beibehalten)
    let oi_velocity = {
        let n            = oi_values.len();
        let window_end   = n.saturating_sub(1);
        let window_start = window_end.saturating_sub(MEDIAN_WINDOW);
        let window       = &oi_values[window_start..window_end];
        let median_oi    = median(window);
        let oi_last      = *oi_values.last().unwrap_or(&0.0);
        let time_delta   = (timestamps.last().unwrap_or(&0)
            - timestamps.get(window_start).unwrap_or(&0)) as f64 / 1000.0;

        if time_delta > 0.0 && median_oi.abs() > 1e-10 {
            ((oi_last - median_oi) / median_oi / time_delta).clamp(-10.0, 10.0)
        } else { 0.0 }
    };

    // Market Gravity Score: 1.0 = stabiles OI
    let oi_mean = oi_values.iter().sum::<f64>() / oi_values.len() as f64;
    let market_gravity_score = if oi_values.len() > 1 && oi_mean > 0.0 {
        let var = oi_values.iter().map(|x| (x - oi_mean).powi(2)).sum::<f64>()
            / (oi_values.len() - 1) as f64;
        (1.0 - (var.sqrt() / oi_mean).min(1.0)).clamp(0.0, 1.0)
    } else { 1.0 };

    Ok(CtxDna {
        avg_funding_rate,
        funding_skew,
        funding_regime,
        oi_velocity,
        market_gravity_score,
    })
}
