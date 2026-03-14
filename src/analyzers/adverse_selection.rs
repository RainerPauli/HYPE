// HYPE/src/analyzers/adverse_selection.rs
// HYPE-only — identisch zum Researcher v1.0.0, kein SQL
//
// Gegenüber Researcher v1.0.0:
//   - Kein symbol-Parameter
//   - Zusätzlich: imbalance_flip_rate für Probe H1
//     (Anteil Ticks wo L1-Imbalance die Seite wechselt — HYPE hat hohen Flip-Rate)
//   - Zusätzlich: informed_trade_pressure [0,1]
//     (kombiniert micro_price_lead + inventory_risk_score)

use crate::analyzers::l2book_analyzer::L2Row;

#[derive(Debug, Clone)]
pub struct AdverseDna {
    pub micro_price_lead:      f64,  // [0,1] — Vorhersagekraft des Micro-Price
    pub inventory_risk_score:  f64,  // [0,1] — Imbalance-Volatilität
    pub imbalance_flip_rate:   f64,  // [0,1] — Anteil Ticks mit Seiten-Wechsel
    pub informed_trade_pressure: f64, // kombiniert: (lead + risk) / 2
}

pub fn analyze(rows: &[L2Row]) -> AdverseDna {
    if rows.len() < 10 {
        return AdverseDna {
            micro_price_lead:       0.5,
            inventory_risk_score:   0.5,
            imbalance_flip_rate:    0.5,
            informed_trade_pressure: 0.5,
        };
    }

    let mut micro_prices: Vec<f64> = Vec::with_capacity(rows.len());
    let mut mid_prices:   Vec<f64> = Vec::with_capacity(rows.len());
    let mut imbalances:   Vec<f64> = Vec::with_capacity(rows.len());

    for row in rows {
        let b1_px = row.bids[0].1;
        let b1_sz = row.bids[0].0;
        let a1_px = row.asks[0].1;
        let a1_sz = row.asks[0].0;

        if b1_px > 0.0 && a1_px > 0.0 && (b1_sz + a1_sz) > 0.0 {
            let mid   = (b1_px + a1_px) / 2.0;
            // Micro-Price: liquiditätsgewichteter Preis (Lee-Ready Proxy)
            let micro = (b1_px * a1_sz + a1_px * b1_sz) / (b1_sz + a1_sz);
            mid_prices.push(mid);
            micro_prices.push(micro);

            let imb = (b1_sz - a1_sz) / (b1_sz + a1_sz);
            imbalances.push(imb);
        }
    }

    if mid_prices.len() < 2 {
        return AdverseDna {
            micro_price_lead:       0.5,
            inventory_risk_score:   0.5,
            imbalance_flip_rate:    0.5,
            informed_trade_pressure: 0.5,
        };
    }

    // 1. Micro-Price Lead: Korrelation (micro_diff → next mid_move)
    let mut lead_hits = 0usize;
    let mut lead_obs  = 0usize;
    for i in 0..mid_prices.len() - 1 {
        let micro_diff    = micro_prices[i] - mid_prices[i];
        let next_mid_move = mid_prices[i + 1] - mid_prices[i];
        if micro_diff.abs() > 1e-9 {
            if (micro_diff > 0.0 && next_mid_move > 0.0)
                || (micro_diff < 0.0 && next_mid_move < 0.0)
            {
                lead_hits += 1;
            }
            lead_obs += 1;
        }
    }
    let micro_price_lead = if lead_obs > 0 {
        (lead_hits as f64 / lead_obs as f64).clamp(0.0, 1.0)
    } else { 0.5 };

    // 2. Inventory Risk Score: Volatilität der L1-Imbalance
    let imb_changes: Vec<f64> = imbalances.windows(2)
        .map(|w| (w[1] - w[0]).abs())
        .collect();
    let avg_imb_change = if !imb_changes.is_empty() {
        imb_changes.iter().sum::<f64>() / imb_changes.len() as f64
    } else { 0.0 };
    let inventory_risk = (avg_imb_change * 10.0).clamp(0.0, 1.0);

    // 3. Imbalance Flip Rate: Anteil Ticks wo Vorzeichen wechselt
    // HYPE hat institutionellen Flow → erwarteter Flip-Rate hoch
    let mut flips = 0usize;
    for i in 1..imbalances.len() {
        if imbalances[i - 1] * imbalances[i] < 0.0 {
            flips += 1;
        }
    }
    let flip_rate = flips as f64 / (imbalances.len() - 1).max(1) as f64;

    // 4. Informed Trade Pressure: kombinierter Score
    let informed = ((micro_price_lead + inventory_risk) / 2.0).clamp(0.0, 1.0);

    AdverseDna {
        micro_price_lead,
        inventory_risk_score:   inventory_risk,
        imbalance_flip_rate:    flip_rate,
        informed_trade_pressure: informed,
    }
}
