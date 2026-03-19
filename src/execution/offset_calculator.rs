// HYPE/src/execution/offset_calculator.rs
//! Optimaler Order-Offset — Formel aus MM-Probe
//!
//! Berechnet den optimalen Abstand vom Mid-Preis für Maker-Orders.
//! Formel: offset = (liq_component + spread_component + impact_component) × 1.5 + rebate


/// Parameter für Offset-Berechnung
#[derive(Debug, Clone, Copy)]
pub struct OffsetParams {
    pub liquidity_density: f64,      // battle_zone_density aus hype_profile.json
    pub spread_bps: f64,             // avg_spread_bps
    pub price_impact_kyle: f64,      // Kyle-Lambda
    pub avg_trade_size_usd: f64,     // Durchschnitts-Trade-Größe
    pub maker_rebate_bps: f64,       // Hyperliquid Maker-Rebate (~2.0 bps)
}

impl Default for OffsetParams {
    fn default() -> Self {
        Self {
            // HYPE-Fingerprint aus hype_profile.json
            liquidity_density: 27392.09,
            spread_bps: 0.816,
            price_impact_kyle: 1.206e-9,
            avg_trade_size_usd: 704.49,
            maker_rebate_bps: 2.0,
        }
    }
}

impl OffsetParams {
    /// Erstellt Parameter aus HypeProfile
    pub fn from_profile(
        battle_zone_density: f64,
        avg_spread_bps: f64,
        price_impact_kyle: f64,
        avg_trade_size_usd: f64,
        maker_rebate_bps: f64,
    ) -> Self {
        Self {
            liquidity_density: battle_zone_density,
            spread_bps: avg_spread_bps,
            price_impact_kyle,
            avg_trade_size_usd,
            maker_rebate_bps,
        }
    }
}

/// Berechnet optimalen Offset in Basispunkten (bps)
///
/// Formel:
/// ```text
/// liq_component = 10.0 / sqrt(liquidity_density)
/// spread_component = spread_bps × 0.3
/// impact_component = price_impact_kyle × avg_trade_usd × 10_000
/// base_slippage = liq + spread + impact
/// optimal_offset = base_slippage × 1.5 + maker_rebate
/// ```
///
/// Clamp: [0.5, 10.0] bps für HYPE
pub fn calculate_optimal_offset(params: &OffsetParams) -> f64 {
    // Liquiditäts-Komponente (höhere Dichte = engerer Spread möglich)
    let liq_component = 10.0_f64 / params.liquidity_density.sqrt();

    // Spread-Komponente (Effizienz-Faktor)
    let spread_component = params.spread_bps * 0.3_f64;

    // Impact-Komponente (Kyle-Lambda × Trade-Size)
    let impact_component = params.price_impact_kyle
        * params.avg_trade_size_usd
        * 10_000.0_f64;

    // Basis-Slippage
    let base_slippage = liq_component + spread_component + impact_component;

    // Optimaler Offset mit Sicherheitsmarge + Rebate-Optimierung
    let optimal_offset = base_slippage * 1.5_f64 + params.maker_rebate_bps;

    // Hard-Limits für HYPE
    optimal_offset.clamp(0.5, 10.0)
}

/// Berechnet Quote-Preise basierend auf optimalem Offset
///
/// Returns: (bid_price, ask_price)
pub fn calculate_quote_prices(mid: f64, offset_bps: f64) -> (f64, f64) {
    let half_spread = mid * (offset_bps / 10_000.0_f64);
    let bid = mid - half_spread;
    let ask = mid + half_spread;
    (bid, ask)
}

/// Berechnet Maker-Edge (Rebate − Adverse Selection − Close Cost)
///
/// MM-Probe Formel:
/// ```text
/// edge_bps = rebate_bps - adverse_bps - (reversion_achieved ? 0.0 : taker_fee_bps)
/// ```
pub fn calculate_maker_edge(
    rebate_bps: f64,
    adverse_bps: f64,
    reversion_achieved: bool,
    taker_fee_bps: f64,
) -> f64 {
    let close_cost = if reversion_achieved { 0.0 } else { taker_fee_bps };
    rebate_bps - adverse_bps - close_cost
}

// ── Tests ────────────────────────────────────────────────────────────────────
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_default_offset() {
        let params = OffsetParams::default();
        let offset = calculate_optimal_offset(&params);

        // Erwartet: ~3.2 bps basierend auf HYPE-Fingerprint
        assert!(offset >= 0.5 && offset <= 10.0, "Offset outside clamp range");
        assert!(offset >= 2.0 && offset <= 5.0, "Offset outside expected range for HYPE");
    }

    #[test]
    fn test_quote_prices() {
        let mid = 40.0_f64;
        let offset_bps = 3.0_f64;
        let (bid, ask) = calculate_quote_prices(mid, offset_bps);

        assert!(bid < mid && ask > mid, "Bid/Ask inversion");
        assert!((ask - bid).abs() < 0.1, "Spread too wide");
    }

    #[test]
    fn test_maker_edge() {
        // Reversion achieved → no close cost
        let edge_with_rev = calculate_maker_edge(2.0, 0.5, true, 3.5);
        assert!((edge_with_rev - 1.5).abs() < 0.01, "Edge calculation error with reversion");

        // No reversion → taker fee applies
        let edge_without_rev = calculate_maker_edge(2.0, 0.5, false, 3.5);
        assert!((edge_without_rev - (-2.0)).abs() < 0.01, "Edge calculation error without reversion");
    }
}