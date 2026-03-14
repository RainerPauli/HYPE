// HYPE/src/analyzers/quantum_heatmap.rs
// HYPE-only — angepasst vom Researcher v3.6.0
//
// Gegenüber Researcher v3.6.0:
//   - QuantumAnalyzer::absorption_density() nimmt jetzt &[L2Row] statt &L2Snapshot
//     (kein ws_types-Dependency mehr, einheitlich mit anderen Sub-Analyzern)
//   - analyze() liefert zusätzlich: sweep_velocity (Sweep-Rate pro Sekunde)
//   - HYPE-Fingerprint: mlofi_decay = 0.1 (flache Buchgewichtung optimal)

use crate::analyzers::l2book_analyzer::L2Row;

/// Stationäres Energie-Modell für OFI und Absorptions-Dichte.
pub struct QuantumAnalyzer {
    window_size_ms: f64,
}

impl QuantumAnalyzer {
    pub fn new(window_size_ms: f64) -> Self {
        Self { window_size_ms }
    }

    /// OFI als normiertes Energieniveau mit zeitlichem Decay.
    /// b1_sz: Bid L1 Size, a1_sz: Ask L1 Size, dt: ms seit letztem Update
    /// Gibt: OFI ∈ [-1.0, 1.0]
    pub fn calculate_energy_state(&self, b1_sz: f64, a1_sz: f64, dt: f64) -> f64 {
        let total = b1_sz + a1_sz;
        if total < 1e-12 { return 0.0; }
        let imbalance = (b1_sz - a1_sz) / total;
        let decay     = (-dt / self.window_size_ms.max(1.0)).exp();
        (imbalance * decay).clamp(-1.0, 1.0)
    }

    /// Absorptionsdichte aus vorberechneten f64-Slices (direkt aus main.rs nutzbar).
    /// bids/asks: &[(price, size)] — Top-N-Levels
    pub fn absorption_from_levels(bids: &[(f64, f64)], asks: &[(f64, f64)]) -> f64 {
        let (b1_px, _) = bids.first().copied().unwrap_or((0.0, 0.0));
        let (a1_px, _) = asks.first().copied().unwrap_or((0.0, 0.0));
        if b1_px <= 0.0 || a1_px <= 0.0 { return 0.0; }

        let mid    = (b1_px + a1_px) / 2.0;
        let spread = (a1_px - b1_px) / mid;
        if spread < 1e-12 { return 0.0; }

        let bid_vol: f64 = bids.iter().take(5).map(|(p, s)| p * s).sum();
        let ask_vol: f64 = asks.iter().take(5).map(|(p, s)| p * s).sum();
        let total = bid_vol + ask_vol;
        if total < 1e-12 { return 0.0; }

        (bid_vol.min(ask_vol) / total / spread.max(1e-6)).clamp(0.0, 1.0)
    }
}

#[derive(Debug, Clone)]
pub struct HeatmapDna {
    pub usd_to_quantum_impact: f64,  // Ø USD-Volumen pro Preisbewegung
    pub whale_execution_style: f64,  // [0,1] — 1.0 = vollständig institutionell
    pub sweep_velocity:        f64,  // Sweep-Events pro Sekunde
    pub normalized_impact:     f64,  // quantum_impact / 10000
}

/// Analysiert L2-Zeilen auf Impact und Whale-Verhalten.
pub fn analyze(rows: &[L2Row]) -> HeatmapDna {
    if rows.len() < 2 {
        return HeatmapDna {
            usd_to_quantum_impact: 0.0,
            whale_execution_style: 0.0,
            sweep_velocity:        0.0,
            normalized_impact:     0.0,
        };
    }

    let mut impact_bid   = 0.0f64;
    let mut impact_ask   = 0.0f64;
    let mut sweep_scores: Vec<f64> = Vec::new();
    let mut sweep_ts: Vec<i64>    = Vec::new();
    let mut sweep_hits = 0usize;

    for idx in 1..rows.len() {
        let row  = &rows[idx];
        let prev = &rows[idx - 1];

        let dt = (row.timestamp - prev.timestamp).abs() as f64 / 1000.0;
        if dt < 0.01 { continue; }

        // Impact-Berechnung: Top-5-Levels, Threshold 0.09% des Mids
        for i in 0..5_usize {
            let b_px = row.bids[i].1;
            let b_sz = row.bids[i].0;
            let a_px = row.asks[i].1;
            let a_sz = row.asks[i].0;

            if b_px > 0.0 && a_px > 0.0 {
                let mid = (b_px + a_px) / 2.0;
                let thr = mid * 0.0009;
                if b_sz * b_px >= thr { impact_bid += b_sz * b_px; }
                if a_sz * a_px >= thr { impact_ask += a_sz * a_px; }
            }
        }

        // Sweep: L1-Größe halbiert sich innerhalb eines Ticks
        let denom = prev.bids[0].0 + prev.asks[0].0 + 1e-10;
        let score = ((prev.bids[0].0 - row.bids[0].0).abs()
            + (prev.asks[0].0 - row.asks[0].0).abs())
            / denom;
        sweep_scores.push(score);

        // Sweep-Event: score > 0.5 (starker Liquiditätsentzug)
        if score > 0.5 {
            sweep_hits += 1;
            sweep_ts.push(row.timestamp);
        }
    }

    let n           = (rows.len() - 1).max(1) as f64;
    let avg_impact  = (impact_bid + impact_ask) / (2.0 * n);
    let avg_sweep   = sweep_scores.iter().sum::<f64>() / sweep_scores.len().max(1) as f64;

    // Sweep-Velocity: Events pro Sekunde über den Beobachtungszeitraum
    let time_span_s = if rows.len() >= 2 {
        (rows.last().unwrap().timestamp - rows[0].timestamp).abs() as f64 / 1000.0
    } else { 1.0 };
    let sweep_velocity = sweep_hits as f64 / time_span_s.max(1.0);

    HeatmapDna {
        usd_to_quantum_impact: avg_impact,
        whale_execution_style: avg_sweep.clamp(0.0, 1.0),
        sweep_velocity,
        normalized_impact: avg_impact / 10000.0,
    }
}
