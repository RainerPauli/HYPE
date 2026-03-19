// HYPE/src/execution/sim_orders.rs
//! Virtuelle Orders und Fill-Monitoring
//!
//! - VirtualOrder: Limit-Order für Simulation
//! - BlockedQuote: Durch Gate blockierte Quote (für OC-Tracking)
//! - VirtualFillMonitor: Opportunity Cost Monitoring
//! - EntryDecision: Ergebnis einer Entry-Entscheidung (aus entry.rs migriert)
//! - calculate_quote_prices: Quote-Preisberechnung mit Inventory Skew

use super::sim_state::{GhostDirection, SimConfig};
use crate::config::static_config::HypeProfile;
use tracing::debug;

// ── VirtualOrder — Limit-Order für Simulation ────────────────────────────────
#[derive(Debug, Clone)]
pub struct VirtualOrder {
    pub price: f64,
    pub size: f64,
}

// ── BlockedQuote — Durch Gate blockierte Quote ───────────────────────────────
#[derive(Debug, Clone)]
pub struct BlockedQuote {
    pub price: f64,
    pub side: String,  // "B" oder "S"
    pub ts: u64,
}

// ── VirtualFillMonitor — Opportunity Cost Monitoring ─────────────────────────
#[derive(Debug, Default)]
pub struct VirtualFillMonitor {
    pub blocked_quotes: Vec<BlockedQuote>,
    pub successful_virtual_fills: u64,
    pub total_skips: u64,
    pub last_adjustment_ts: u64,
    pub last_adjustment_tick: u64,
}

impl VirtualFillMonitor {
    /// Prüft ob blockierte Quotes innerhalb von 10s gehandelt wurden
    pub fn check_fills(&mut self, trade_prices: &[(f64, String)], current_ts: u64) {
        // Window: 10 Sekunden für Opportunity Cost
        let window_ms = 10_000;

        // Alte blockierte Quotes entfernen
        self.blocked_quotes.retain(|q| current_ts.saturating_sub(q.ts) < window_ms);

        for (trade_px, side) in trade_prices {
            let mut filled_indices = Vec::new();

            for (idx, q) in self.blocked_quotes.iter().enumerate() {
                if q.side == *side {
                    let is_fill = if side == "S" {
                        *trade_px <= q.price  // Bid-Fill
                    } else {
                        *trade_px >= q.price  // Ask-Fill
                    };

                    if is_fill {
                        self.successful_virtual_fills += 1;
                        filled_indices.push(idx);
                    }
                }
            }

            // Gefüllte Quotes entfernen (Doppelzählung vermeiden)
            for idx in filled_indices.into_iter().rev() {
                self.blocked_quotes.remove(idx);
            }
        }
    }

    /// Opportunity Cost Ratio = successful_fills / total_skips
    pub fn oc_ratio(&self) -> f64 {
        if self.total_skips == 0 {
            return 0.0;
        }
        self.successful_virtual_fills as f64 / self.total_skips as f64
    }

    /// Fügt blockierte Quote hinzu (für OC-Tracking)
    pub fn add_blocked(&mut self, price: f64, side: String, ts: u64) {
        self.blocked_quotes.push(BlockedQuote { price, side, ts });
        self.total_skips += 1;
    }

    /// Reset für nächstes Fenster
    pub fn reset_window(&mut self) {
        self.successful_virtual_fills = 0;
        self.total_skips = 0;
    }

    /// Total Pulse Memory Flush (v3.0.9)
    pub fn hard_reset(&mut self) {
        self.blocked_quotes.clear();
        self.successful_virtual_fills = 0;
        self.total_skips = 0;
    }
}

// ── EntryDecision — Ergebnis einer Entry-Entscheidung (aus entry.rs) ─────────
#[derive(Debug, Clone, Copy)]
pub struct EntryDecision {
    pub should_quote: bool,
    pub effective_size: f64,
    pub effective_spread_bps: f64,
    pub ghost_dir: GhostDirection,
    pub confidence_boost: f64,
    pub effective_threshold: f64,
    pub z_floor: f64,
}

impl Default for EntryDecision {
    fn default() -> Self {
        Self {
            should_quote: false,
            effective_size: 1.0,
            effective_spread_bps: 1.5,
            ghost_dir: GhostDirection::Neutral,
            confidence_boost: 0.0,
            effective_threshold: 0.8,
            z_floor: 0.25,
        }
    }
}

/// Berechnet Entry-Entscheidung basierend auf Profil + Config + Markt-Integrität
/// 
/// Nutzt die Signale aus signals::confirmation und signals::structure
pub fn decide_entry(
    _mid: f64,
    _spread_bps: f64,
    filtered_adv_sel: f64,
    ghost_z: f64,
    ghost_dir: GhostDirection,
    config: &SimConfig,
    profile: Option<&HypeProfile>,
) -> EntryDecision {
    let mut decision = EntryDecision::default();
    
    // ── 1. CONFIDENCE BRIDGE: Profil-Metriken senken effektiven Threshold ──
    let mut confidence_boost = 0.0_f64;

    if let Some(p) = profile {
        // Stationarität belohnen (fast-perfektes Gleichgewicht = geringeres Risiko)
        if p.stationary_score > 0.95_f64 {
            confidence_boost += 0.25_f64;
        }
        // Execution-Erfolg nutzen (hoher MEE = Strategie harmoniert mit Mikrostruktur)
        if p.mee_score > 80.0_f64 {
            confidence_boost += 0.15_f64;
        }
        // Market Gravity als Sicherheitsnetz (starke Mean-Reversion = Trades drehen schnell)
        if p.market_gravity_score > 0.95_f64 {
            confidence_boost += 0.10_f64;
        }
    }

    // Effektiven Threshold berechnen: 0.8 - 0.5 = 0.3 (statt starrer 0.8!)
    decision.effective_threshold = (config.ghost_z_threshold - confidence_boost).max(0.25_f64);
    decision.confidence_boost = confidence_boost;

    // ── 2. Z-FLOOR: Garantiert Mindestaktivität bei hoher Stationarität ─────
    decision.z_floor = if let Some(p) = profile {
        if p.stationary_score > 0.99_f64 {
            0.35_f64 // Bei fast-perfekter Stationarität immer aktiv
        } else if p.market_gravity_score > 0.95_f64 {
            0.30_f64 // Bei starker Mean-Reversion
        } else {
            0.25_f64 // Default-Minimum
        }
    } else {
        0.25_f64
    };

    // Ghost-Z mit Floor anwenden
    let final_ghost_z = ghost_z.max(decision.z_floor);

    // ── 3. GATE-ENTSCHEIDUNG mit dynamischem Threshold ─────────────────────
    decision.should_quote = final_ghost_z >= decision.effective_threshold;
    decision.ghost_dir = if decision.should_quote {
        ghost_dir
    } else {
        GhostDirection::Neutral
    };

    // ── 4. DYNAMIC SIZING: mee_score skaliert Positionsgröße ───────────────
    let size_multiplier = if let Some(p) = profile {
        // Convex Scaling: mee_score > 80 → bis zu 2.5x Size
        let raw_mult = p.mee_score / 100.0_f64;
        raw_mult.clamp(0.5_f64, 2.5_f64)
    } else {
        1.0_f64
    };
    decision.effective_size = (config.sim_size * size_multiplier).max(0.1_f64);

    // ── 5. ASYMMETRIC PRICING: VPIN + Oracle-Spread weiten Spread bei Risiko ─
    let vpin_buffer = if let Some(p) = profile {
        // Höherer VPIN = toxischer Flow = weiterer Spread als Schutz
        (p.vpin * 2.0_f64).clamp(0.0_f64, 1.0_f64)
    } else {
        0.0_f64
    };

    let oracle_skew = if let Some(p) = profile {
        // Oracle-Spread-Bias: Wenn Perp vom Oracle abweicht, Spread weiten
        (p.oracle_spread_filtered.abs() - 0.5_f64).max(0.0_f64) * 0.1_f64
    } else {
        0.0_f64
    };

    let base_spread = filtered_adv_sel * config.spread_multiplier;
    decision.effective_spread_bps = base_spread * (1.0_f64 + vpin_buffer + oracle_skew);
    decision.effective_spread_bps = decision.effective_spread_bps.max(config.min_half_spread_bps);

    // ── 6. HARD CAPS: Absolute Limits einhalten ────────────────────────────
    if filtered_adv_sel > config.adv_sel_hard_cap {
        decision.should_quote = false;
        decision.ghost_dir = GhostDirection::Neutral;
    }

    // Debug-Log nur bei Änderungen (vermeidet Log-Spam)
    if decision.should_quote {
        debug!(
            "🟢 Entry: z={:.3}≥{:.2} (boost:+{:.2}, floor:{:.2}) | size:{:.2}x | spread:{:.2}bps ",
            final_ghost_z,
            decision.effective_threshold,
            confidence_boost,
            decision.z_floor,
            size_multiplier,
            decision.effective_spread_bps
        );
    }

    decision
}

/// Berechnet Quote-Preise basierend auf Entry-Entscheidung
pub fn calculate_quote_prices(
    mid: f64,
    decision: &EntryDecision,
    inventory_risk: f64, // 0.0 = neutral, 1.0 = max risk
) -> (Option<f64>, Option<f64>) {
    if !decision.should_quote {
        return (None, None);
    }
    
    let half_spread = decision.effective_spread_bps / 10_000.0_f64 * mid;

    // Inventory Skew: Quotes weg von der gefährdeten Seite ziehen
    let pos_ratio = inventory_risk.clamp(0.0_f64, 1.0_f64);
    let bid_skew = (1.0_f64 + pos_ratio).powi(2);
    let ask_skew = (1.0_f64 + (1.0_f64 - pos_ratio)).powi(2);

    let bid_px = match decision.ghost_dir {
        GhostDirection::Bid | GhostDirection::Neutral => {
            Some(mid * (1.0_f64 - half_spread / mid * bid_skew))
        }
        GhostDirection::Ask => None, // Skip Bid bei Ask-OFI (Adverse Selection Guard)
    };

    let ask_px = match decision.ghost_dir {
        GhostDirection::Ask | GhostDirection::Neutral => {
            Some(mid * (1.0_f64 + half_spread / mid * ask_skew))
        }
        GhostDirection::Bid => None, // Skip Ask bei Bid-OFI (Adverse Selection Guard)
    };

    (bid_px, ask_px)
}

// ── Tests ────────────────────────────────────────────────────────────────────
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_oc_ratio() {
        let mut monitor = VirtualFillMonitor::default();
        assert_eq!(monitor.oc_ratio(), 0.0);

        monitor.total_skips = 10;
        monitor.successful_virtual_fills = 6;
        assert!((monitor.oc_ratio() - 0.6).abs() < 1e-10);
    }

    #[test]
    fn test_check_fills() {
        let mut monitor = VirtualFillMonitor::default();
        let ts = 1000u64;

        // Blockierte Bid-Quote hinzufügen
        monitor.add_blocked(40.0, "S".to_string(), ts);

        // Trade kommt bei 39.99 → sollte füllen
        let trades = vec![(39.99, "S".to_string())];
        monitor.check_fills(&trades, ts + 100);

        assert_eq!(monitor.successful_virtual_fills, 1);
        assert!(monitor.blocked_quotes.is_empty());
    }

    #[test]
    fn test_check_fills_no_fill() {
        let mut monitor = VirtualFillMonitor::default();
        let ts = 1000u64;

        // Blockierte Bid-Quote hinzufügen
        monitor.add_blocked(40.0, "S".to_string(), ts);

        // Trade kommt bei 40.01 → sollte NICHT füllen
        let trades = vec![(40.01, "S".to_string())];
        monitor.check_fills(&trades, ts + 100);

        assert_eq!(monitor.successful_virtual_fills, 0);
        assert_eq!(monitor.blocked_quotes.len(), 1);
    }

    #[test]
    fn test_window_cleanup() {
        let mut monitor = VirtualFillMonitor::default();
        let ts = 1000u64;

        // Blockierte Quote hinzufügen
        monitor.add_blocked(40.0, "S".to_string(), ts);

        // 11 Sekunden später → sollte entfernt werden
        monitor.check_fills(&[], ts + 11_000);

        assert!(monitor.blocked_quotes.is_empty());
    }

    #[test]
    fn test_entry_decision_default() {
        let decision = EntryDecision::default();
        assert!(!decision.should_quote);
        assert_eq!(decision.effective_size, 1.0);
        assert_eq!(decision.effective_spread_bps, 1.5);
        assert_eq!(decision.ghost_dir, GhostDirection::Neutral);
    }

    #[test]
    fn test_calculate_quote_prices_no_quote() {
        let decision = EntryDecision {
            should_quote: false,
            ..Default::default()
        };
        let (bid, ask) = calculate_quote_prices(100.0, &decision, 0.5);
        assert!(bid.is_none());
        assert!(ask.is_none());
    }

    #[test]
    fn test_calculate_quote_prices_neutral() {
        let decision = EntryDecision {
            should_quote: true,
            effective_spread_bps: 2.0,
            ghost_dir: GhostDirection::Neutral,
            ..Default::default()
        };
        let mid = 100.0;
        let (bid, ask) = calculate_quote_prices(mid, &decision, 0.0);
        
        let expected_half_spread = 2.0 / 10_000.0 * mid;
        assert!(bid.is_some());
        assert!(ask.is_some());
        assert!((bid.unwrap() - (mid - expected_half_spread)).abs() < 1e-6);
        assert!((ask.unwrap() - (mid + expected_half_spread)).abs() < 1e-6);
    }
}