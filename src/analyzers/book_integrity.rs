// HYPE/src/analyzers/book_integrity.rs
// HYPE-only — identisch zum Researcher v3.8.0, kein SQL
//
// Gegenüber Researcher v3.8.0:
//   - Kein symbol-Parameter
//   - Zusätzlich: ghost_direction ("bid" | "ask" | "neutral") für Probe H2
//     Zeigt auf welcher Seite Ghost-Liquidität dominiert
//   - Zusätzlich: ghost_z (normierter Ghost-Score, 0.0 = kein Ghost, 1.0 = extrem)
//   - HYPE-Fingerprint: ghost_liquidity_ratio ~ 0.057, aber ghost>0.60 → +19.25x Lift

use crate::analyzers::l2book_analyzer::L2Row;

const LIQUIDITY_THRESHOLD_USD: f64 = 1000.0;

#[derive(Debug, Clone)]
pub struct IntegrityDna {
    pub effective_depth_limit:   i32,
    pub ghost_liquidity_ratio:   f64,   // [0.001, 1.0]
    pub ghost_direction:         String, // "bid" | "ask" | "neutral"
    pub ghost_z:                 f64,   // normiert: ghost_ratio / 0.057 (HYPE-Baseline)
    pub battle_zone_density:     f64,   // Ø USD in Top-5-Levels
}

/// HYPE-Baseline für Ghost-Normierung (aus HYPE_profile.json)
const HYPE_GHOST_BASELINE: f64 = 0.057;

pub fn analyze(rows: &[L2Row]) -> IntegrityDna {
    if rows.is_empty() {
        return IntegrityDna {
            effective_depth_limit: 20,
            ghost_liquidity_ratio: 0.001,
            ghost_direction:       "neutral".into(),
            ghost_z:               0.0,
            battle_zone_density:   10.0,
        };
    }

    // Effektive Tiefe: wie viele Levels bis 1.000 USD kumuliert sind
    let mut depth_samples: Vec<i32> = Vec::new();
    for row in rows.iter().take(50) {
        let mut cumulative = 0.0f64;
        let mut depth      = 20i32;
        for i in 0..20 {
            let val = row.bids[i].0 * row.bids[i].1;
            if val > 0.0 { cumulative += val; }
            if cumulative >= LIQUIDITY_THRESHOLD_USD {
                depth = (i + 1) as i32;
                break;
            }
        }
        depth_samples.push(depth);
    }
    let effective_depth = if !depth_samples.is_empty() {
        depth_samples.sort_unstable();
        depth_samples[depth_samples.len() / 2]
    } else { 20 };

    let n = rows.len().max(1);
    let mut total_bz_vol        = 0.0f64;
    let mut ghost_hits_bid      = 0usize;
    let mut ghost_hits_ask      = 0usize;
    let mut structural_instab   = 0.0f64;

    for (idx, row) in rows.iter().enumerate() {
        // Battle-Zone-Volumen: Top-5-Levels beider Seiten
        let bz_bid: f64 = (0..5).map(|i| row.bids[i].0 * row.bids[i].1).sum();
        let bz_ask: f64 = (0..5).map(|i| row.asks[i].0 * row.asks[i].1).sum();
        total_bz_vol += (bz_bid + bz_ask) / 2.0;

        if idx > 0 {
            let prev = &rows[idx - 1];

            // Ghost-Check BID: Preis gleich, Größe halbiert
            if row.bids[0].1 == prev.bids[0].1 && row.bids[0].0 < prev.bids[0].0 * 0.5 {
                ghost_hits_bid += 1;
            }
            // Ghost-Check ASK: Preis gleich, Größe halbiert
            if row.asks[0].1 == prev.asks[0].1 && row.asks[0].0 < prev.asks[0].0 * 0.5 {
                ghost_hits_ask += 1;
            }

            // Strukturelle Instabilität: abnormaler Preis-Gap zwischen L1 und L2
            let b1 = row.bids[0].1;
            let b2 = row.bids[1].1;
            let a1 = row.asks[0].1;
            let a2 = row.asks[1].1;
            if b1 > 0.0 && b2 > 0.0 && (b1 - b2).abs() / b1 > 0.001 {
                structural_instab += 1.0;
            }
            if a1 > 0.0 && a2 > 0.0 && (a2 - a1).abs() / a1 > 0.001 {
                structural_instab += 1.0;
            }
        }
    }

    let ghost_hits_total    = ghost_hits_bid + ghost_hits_ask;
    let ghost_ratio         = (ghost_hits_total as f64 / (n * 2) as f64).max(0.001);
    let ghost_direction     = if ghost_hits_bid > ghost_hits_ask * 2 {
        "bid".into()
    } else if ghost_hits_ask > ghost_hits_bid * 2 {
        "ask".into()
    } else {
        "neutral".into()
    };
    // ghost_z: wie weit über der HYPE-Baseline?
    // ghost_z > 10 entspricht dem +19.25x Lift aus HYPE_profile
    let ghost_z             = (ghost_ratio / HYPE_GHOST_BASELINE).clamp(0.0, 20.0);

    let instab_factor       = 1.0 - (structural_instab / n as f64).min(1.0);
    let bz_density          = (total_bz_vol / n as f64 * instab_factor).max(10.0);

    IntegrityDna {
        effective_depth_limit: effective_depth,
        ghost_liquidity_ratio: ghost_ratio,
        ghost_direction,
        ghost_z,
        battle_zone_density:  bz_density,
    }
}
