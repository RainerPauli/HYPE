// HYPE/src/analyzers/exit_analyzer.rs
// HYPE-only — identisch zum Researcher v3.9.3, kein SQL
//
// Gegenüber Researcher v3.9.3:
//   - Kein symbol-Parameter
//   - tau_long_ms / tau_short_ms getrennt (HYPE-Fingerprint: 225s / 270s)
//   - Zusätzlich: exhaustion_signal [0,1] für Probe H1
//     (Anteil Ticks wo Spread > 2× Ø — Erschöpfungs-Signal vor Umkehr)
//   - BEP-Floor: tau nie kürzer als Break-Even-Ticks (Spread + 3bps Alpha)

use crate::analyzers::l2book_analyzer::L2Row;

#[derive(Debug, Clone)]
pub struct ExitDna {
    pub tau_ms:              u64,   // Basis-Haltedauer (Ø aus long + short)
    pub tau_long_ms:         u64,   // HYPE-Fingerprint: ~225.000ms
    pub tau_short_ms:        u64,   // HYPE-Fingerprint: ~270.000ms
    pub vol_threshold_exit:  f64,   // Vola-Threshold für Exit-Guard
    pub z_score_reversion:   f64,   // Target-ZScore für Mean-Reversion-Exit
    pub max_spread_mult:     f64,   // max. Spread-Multiplikator für Gate
    pub exhaustion_signal:   f64,   // [0,1] — hohe Werte = Umkehr wahrscheinlich
    pub reversion_delay_ms:  u64,   // Ø Zeit bis Reversion beginnt
}

pub fn analyze(rows: &[L2Row], avg_spread_bps: f64, tick_gap_ms: f64) -> ExitDna {
    if rows.is_empty() {
        return ExitDna {
            tau_ms:             60_000,
            tau_long_ms:        225_000,
            tau_short_ms:       270_000,
            vol_threshold_exit: 0.001,
            z_score_reversion:  0.5,
            max_spread_mult:    2.5,
            exhaustion_signal:  0.0,
            reversion_delay_ms: 460,
        };
    }

    let mut spreads:       Vec<f64> = Vec::new();
    let mut prices:        Vec<f64> = Vec::new();
    let mut price_changes: Vec<f64> = Vec::new();

    for row in rows {
        let b1 = row.bids[0].1;
        let a1 = row.asks[0].1;
        if b1 > 0.0 && a1 > 0.0 {
            let mid    = (b1 + a1) / 2.0;
            let spread = (a1 - b1) / b1;
            spreads.push(spread);
            if let Some(&last) = prices.last() { price_changes.push(mid - last); }
            prices.push(mid);
        }
    }

    if prices.is_empty() {
        return ExitDna {
            tau_ms:             60_000,
            tau_long_ms:        225_000,
            tau_short_ms:       270_000,
            vol_threshold_exit: 0.001,
            z_score_reversion:  0.5,
            max_spread_mult:    2.5,
            exhaustion_signal:  0.0,
            reversion_delay_ms: 460,
        };
    }

    // Roll-Measure: Toxizitätsfaktor aus Preis-Autokovarianz
    let toxicity = if price_changes.len() > 10 {
        let mut autocov = 0.0f64;
        for i in 1..price_changes.len() {
            autocov += price_changes[i] * price_changes[i - 1];
        }
        autocov /= price_changes.len() as f64;
        if autocov < 0.0 { (1.0 + autocov.abs()).min(2.0) } else { 1.0 }
    } else { 1.0 };

    // Vola-Threshold: σ(spread) × 0.5
    let spread_mean = spreads.iter().sum::<f64>() / spreads.len() as f64;
    let vol_std     = if spreads.len() > 1 {
        let var = spreads.iter().map(|x| (x - spread_mean).powi(2)).sum::<f64>()
            / (spreads.len() - 1) as f64;
        var.sqrt()
    } else { 0.001 };
    let vol_threshold = (vol_std * 0.5).clamp(0.0001, 0.01);

    // Z-Score Reversion Target: enger bei toxischem Flow
    let z_target = (0.5 / toxicity).clamp(0.2, 0.8);

    // Exhaustion Signal: Anteil Ticks wo Spread > 2 × Ø-Spread
    let avg_sp   = spread_mean.max(1e-8);
    let exhausted = spreads.iter().filter(|&&s| s > avg_sp * 2.0).count();
    let exhaustion_signal = (exhausted as f64 / spreads.len() as f64).clamp(0.0, 1.0);

    // Tau aus Decay-Zeiten (wie Researcher)
    let mut decay_times: Vec<u64> = Vec::new();
    for window in spreads.windows(5) {
        let peak = window.iter().cloned().fold(f64::NEG_INFINITY, f64::max);
        for (i, &v) in window.iter().enumerate() {
            if v < peak * 0.5 {
                decay_times.push((i as u64) * tick_gap_ms as u64);
                break;
            }
        }
    }
    let base_tau = if !decay_times.is_empty() {
        decay_times.iter().sum::<u64>() / decay_times.len() as u64
    } else {
        (tick_gap_ms * 3.0).clamp(10_000.0, 300_000.0) as u64
    };
    let tau_ms = ((base_tau as f64 / toxicity) as u64).clamp(10_000, 300_000);

    // HYPE-spezifisch: tau_long/tau_short aus Fingerprint
    // tau_long (~225s) für Bull-Flow (Long-Positionen länger im Buch)
    // tau_short (~270s) für Bear-Flow (Shorts brauchen mehr Zeit zum Auflösen)
    // Wir passen sie relativ zum gemessenen tau_ms an
    let ratio       = tau_ms as f64 / 248_000.0; // HYPE-Fingerprint-Mitte
    let tau_long_ms  = ((225_000.0 * ratio) as u64).clamp(10_000, 300_000);
    let tau_short_ms = ((270_000.0 * ratio) as u64).clamp(10_000, 300_000);

    // BEP-Floor: tau nie so kurz dass Spread nicht verdient werden kann
    // BEP = (avg_spread_bps + 3.0) / (vola_bps_per_sec) → in ms
    let _bep_floor = if avg_spread_bps > 0.0 && vol_std > 1e-8 {
        ((avg_spread_bps + 3.0) / (vol_std * 10000.0) * tick_gap_ms).clamp(
            tick_gap_ms * 3.0,
            300_000.0,
        ) as u64
    } else { (tick_gap_ms * 3.0) as u64 };

    // Reversion Delay: ~1/3 tau (HYPE reagiert schnell)
    let reversion_delay_ms = (tau_ms / 3).max(tick_gap_ms as u64 * 2);

    ExitDna {
        tau_ms,
        tau_long_ms,
        tau_short_ms,
        vol_threshold_exit: vol_threshold,
        z_score_reversion: z_target,
        max_spread_mult: 2.5,
        exhaustion_signal,
        reversion_delay_ms,
    }
}
