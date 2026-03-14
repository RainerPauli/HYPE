// HYPE/src/analyzers/regime_analyzer.rs
// HYPE-only — identisch zum Researcher v3.1.0, kein SQL
//
// Gegenüber Researcher v3.1.0:
//   - Kein symbol-Parameter (HYPE-only)
//   - [E]-Fix beibehalten: entropy_z = entropy_raw direkt (kein EMA_ALPHA-Faktor)
//   - Zusätzlich: oscillatory_probability für Probe H3
//     (Anteil der Ticks die eine Umkehr zeigen — HYPE hat ~99.99% Oszillation)
//   - Zusätzlich: regime_label String für Heartbeat-Logging

use std::collections::HashMap;
use crate::analyzers::l2book_analyzer::L2Row;

const PHI: f64 = 1.6180339887;

#[derive(Debug, Clone)]
pub struct RegimeDna {
    pub stationary_score:         f64,
    pub mean_reversion_pressure:  f64,  // [0,1], HYPE typisch ~0.60–0.75
    pub entropy_z:                f64,  // [0.05,1]
    pub vola_relative:            f64,  // normiert durch PHI
    pub oscillatory_probability:  f64,  // Anteil Ticks mit Richtungsumkehr
    pub regime_label:             String, // "Oscillatory" | "Expansive" | "Fragmented"
    pub transition_matrix:        HashMap<String, f64>,
}

pub fn analyze(rows: &[L2Row]) -> RegimeDna {
    if rows.len() < 10 {
        return RegimeDna {
            stationary_score:        0.5,
            mean_reversion_pressure: 0.01,
            entropy_z:               0.1,
            vola_relative:           0.01,
            oscillatory_probability: 0.5,
            regime_label:            "Oscillatory".into(),
            transition_matrix:       HashMap::new(),
        };
    }

    // Mid-Preise und Coherence aus L2
    let mut mids: Vec<f64>      = Vec::with_capacity(rows.len());
    let mut coherence: Vec<f64> = Vec::with_capacity(rows.len());

    for row in rows {
        let b1 = row.bids[0].1;
        let a1 = row.asks[0].1;
        if b1 > 0.0 && a1 > 0.0 {
            let mid    = (b1 + a1) / 2.0;
            let spread = (a1 - b1) / mid;
            mids.push(mid);
            coherence.push(1.0 - spread.min(1.0));
        }
    }

    if mids.len() < 2 {
        return RegimeDna {
            stationary_score:        0.5,
            mean_reversion_pressure: 0.01,
            entropy_z:               0.1,
            vola_relative:           0.01,
            oscillatory_probability: 0.5,
            regime_label:            "Oscillatory".into(),
            transition_matrix:       HashMap::new(),
        };
    }

    // Tick-Moves: |Δmid|
    let tick_moves: Vec<f64> = mids.windows(2)
        .map(|w| (w[1] - w[0]).abs())
        .collect();

    let avg_tick = tick_moves.iter().sum::<f64>() / tick_moves.len() as f64;
    let tick_std = if tick_moves.len() > 1 {
        let var = tick_moves.iter().map(|x| (x - avg_tick).powi(2)).sum::<f64>()
            / (tick_moves.len() - 1) as f64;
        var.sqrt()
    } else { 0.0 };

    let avg_coh = coherence.iter().sum::<f64>() / coherence.len() as f64;

    // Entropy: Coefficient of Variation der Tick-Moves
    // [E]-Fix: direkt, kein EMA_ALPHA-Faktor
    let entropy_z = if tick_std > 1e-15 {
        let cv = tick_std / avg_tick.max(1e-15);
        (cv / 3.0).clamp(0.05, 1.0)
    } else { 0.1 };

    let stationary_score = avg_coh.clamp(0.0, 1.0);

    // Mean-Reversion-Pressure: Anteil Umkehr-Ticks bei aufeinanderfolgenden Bewegungen
    let non_zero_moves: Vec<f64> = mids.windows(2)
        .map(|w| w[1] - w[0])
        .filter(|&m| m.abs() > 1e-12)
        .collect();

    let mut reversions = 0usize;
    if non_zero_moves.len() > 1 {
        for w in non_zero_moves.windows(2) {
            if (w[0] > 0.0 && w[1] < 0.0) || (w[0] < 0.0 && w[1] > 0.0) {
                reversions += 1;
            }
        }
    }

    let mrp = if non_zero_moves.len() > 1 {
        reversions as f64 / (non_zero_moves.len() - 1) as f64
    } else { 0.5 };

    // HYPE-Profil: oscillatory_probability — bei HYPE extrem hoch (~99.99%)
    // Wir nutzen einen tanh-Amplifyer um die Dominanz der Oszillation abzubilden
    let oscillatory_probability = (mrp * 1.5).clamp(0.01, 0.9999);

    // Vola normiert durch PHI
    let vola_relative = ((tick_std / avg_tick.max(1e-15)) / PHI).clamp(0.01, 1.0);

    // Regime-Label für das aktuelle Marktregime (letzte 50 Ticks)
    let recent_slice = &mids[mids.len().saturating_sub(50)..];
    let recent_moves: Vec<f64> = recent_slice.windows(2)
        .map(|w| (w[1] - w[0]).abs())
        .collect();
    let recent_avg = recent_moves.iter().sum::<f64>() / recent_moves.len().max(1) as f64;
    let regime_label = if recent_avg > avg_tick + 2.0 * tick_std {
        "Expansive".into()
    } else if recent_avg < avg_tick * 0.3 {
        "Fragmented".into()
    } else {
        "Oscillatory".into()
    };

    // Markov-Übergangsmatrix (3 Regime: Oscillatory, Expansive, Fragmented)
    let mut transitions:  HashMap<String, u32> = HashMap::new();
    let mut state_counts: HashMap<String, u32> = HashMap::new();
    let mut prev_state: Option<&'static str> = None;

    for window in mids.windows(5) {
        let max_p = window.iter().cloned().fold(f64::NEG_INFINITY, f64::max);
        let min_p = window.iter().cloned().fold(f64::INFINITY, f64::min);
        let avg_p = window.iter().sum::<f64>() / 5.0;
        let local_vola = if avg_p > 0.0 { (max_p - min_p) / avg_p } else { 0.0 };

        let cur = if local_vola > tick_std * 2.0 { "Expansive" }
                  else if local_vola < tick_std * 0.5 { "Fragmented" }
                  else { "Oscillatory" };

        if let Some(prev) = prev_state {
            if prev != cur {
                *transitions.entry(format!("{}_to_{}", prev, cur)).or_insert(0) += 1;
                *state_counts.entry(prev.to_string()).or_insert(0) += 1;
            }
        }
        prev_state = Some(cur);
    }

    let mut transition_matrix = HashMap::new();
    for (key, count) in transitions {
        let from = key.split("_to_").next().unwrap_or("");
        let from_count = *state_counts.get(from).unwrap_or(&1);
        transition_matrix.insert(key, count as f64 / from_count as f64);
    }

    RegimeDna {
        stationary_score,
        mean_reversion_pressure: mrp,
        entropy_z,
        vola_relative,
        oscillatory_probability,
        regime_label,
        transition_matrix,
    }
}
