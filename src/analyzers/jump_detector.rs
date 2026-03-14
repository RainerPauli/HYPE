// HYPE/src/analyzers/jump_detector.rs
// HYPE-only — identisch zum Researcher v1.0.0, kein SQL
//
// Gegenüber Researcher v1.0.0:
//   - Kein symbol-Parameter
//   - Zusätzlich: jump_direction_bias für Probe H3
//     (positive = mehr Aufwärts-Jumps, negative = mehr Abwärts-Jumps)
//   - Methode: Mancini (2009) Bipower Variation für Jump-Diffusion-Separation

use crate::analyzers::l2book_analyzer::L2Row;

#[derive(Debug, Clone)]
pub struct JumpDna {
    pub jump_intensity:      f64,  // [0, 1] — Wahrscheinlichkeit dass ein Tick ein Jump ist
    pub avg_jump_size:       f64,  // Ø Log-Return der Jump-Ticks
    pub jump_direction_bias: f64,  // [-1, 1] — positiv = Upside-Jumps dominieren
}

pub fn detect_jumps(rows: &[L2Row]) -> JumpDna {
    if rows.len() < 20 {
        return JumpDna { jump_intensity: 0.01, avg_jump_size: 0.0, jump_direction_bias: 0.0 };
    }

    // Mid-Preise extrahieren
    let mut mids: Vec<f64> = Vec::with_capacity(rows.len());
    for row in rows {
        let b1 = row.bids[0].1;
        let a1 = row.asks[0].1;
        if b1 > 0.0 && a1 > 0.0 {
            mids.push((b1 + a1) / 2.0);
        }
    }
    if mids.len() < 2 {
        return JumpDna { jump_intensity: 0.01, avg_jump_size: 0.0, jump_direction_bias: 0.0 };
    }

    // Log-Returns
    let returns: Vec<f64> = mids.windows(2)
        .map(|w| (w[1] / w[0]).ln())
        .collect();

    // Realized Bipower Variation (RBV): robuste Diffusions-Vola-Schätzung
    // Robust weil |ret_i| * |ret_{i-1}| durch Jumps wenig beeinflusst wird
    let mut rbv = 0.0f64;
    for i in 1..returns.len() {
        rbv += returns[i].abs() * returns[i - 1].abs();
    }
    rbv *= std::f64::consts::FRAC_PI_2 / (returns.len() as f64 - 1.0).max(1.0);
    let sigma_hat = rbv.sqrt();

    // Mancini-Threshold: 3σ (High-Frequency Approximation)
    let threshold = 3.0 * sigma_hat.max(0.0001);

    let mut jump_count         = 0usize;
    let mut jump_sizes_sum     = 0.0f64;
    let mut jump_up            = 0usize;
    let mut jump_down          = 0usize;

    for &ret in &returns {
        if ret.abs() > threshold {
            jump_count     += 1;
            jump_sizes_sum += ret.abs();
            if ret > 0.0 { jump_up += 1; } else { jump_down += 1; }
        }
    }

    let jump_intensity = (jump_count as f64 / returns.len() as f64).clamp(0.0, 1.0);
    let avg_jump_size  = if jump_count > 0 { jump_sizes_sum / jump_count as f64 } else { 0.0 };
    let jump_dir_bias  = if jump_count > 0 {
        ((jump_up as f64 - jump_down as f64) / jump_count as f64).clamp(-1.0, 1.0)
    } else { 0.0 };

    JumpDna {
        jump_intensity,
        avg_jump_size,
        jump_direction_bias: jump_dir_bias,
    }
}
