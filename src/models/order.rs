// HYPE/src/models/order.rs
//! Order-Typen für Sim-Trading und Opportunity-Cost-Monitoring

use serde::{Serialize, Deserialize};

/// Order-Seite (Kauf/Verkauf)
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Side {
    Buy,   // Bid-Seite (Long aufbauen)
    Sell,  // Ask-Seite (Short aufbauen)
}

impl Side {
    pub fn from_str(s: &str) -> Self {
        match s.to_uppercase().as_str() {
            "B" | "BUY" | "BID" => Side::Buy,
            "S" | "SELL" | "ASK" => Side::Sell,
            _ => Side::Buy, // Default
        }
    }

    pub fn as_str(&self) -> &'static str {
        match self {
            Side::Buy => "B",
            Side::Sell => "S",
        }
    }

    pub fn opposite(&self) -> Side {
        match self {
            Side::Buy => Side::Sell,
            Side::Sell => Side::Buy,
        }
    }

    pub fn sign(&self) -> f64 {
        match self {
            Side::Buy => 1.0,
            Side::Sell => -1.0,
        }
    }
}

/// Order-Typ (Limit/Market für Simulation)
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum OrderType {
    Limit,   // Virtuelle Limit-Order (Sim-Trading)
    Market,  // Sofortige Ausführung (Referenz)
}

/// Virtuelle Order für Sim-Trading
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VirtualOrder {
    pub side: Side,
    pub price: f64,
    pub size: f64,
    pub placed_at_ts: u64,      // Timestamp der Order-Platzierung
    pub order_type: OrderType,
    pub filled: bool,           // Wurde diese Order ausgeführt?
    pub fill_price: Option<f64>, // Tatsächlicher Fill-Preis (falls ausgeführt)
    pub fill_ts: Option<u64>,   // Timestamp des Fills
}

impl VirtualOrder {
    pub fn new_limit(side: Side, price: f64, size: f64, ts: u64) -> Self {
        Self {
            side,
            price,
            size,
            placed_at_ts: ts,
            order_type: OrderType::Limit,
            filled: false,
            fill_price: None,
            fill_ts: None,
        }
    }

    pub fn is_bid(&self) -> bool {
        self.side == Side::Buy
    }

    pub fn is_ask(&self) -> bool {
        self.side == Side::Sell
    }

    /// Prüft ob diese Order von einem Trade getroffen wurde
    pub fn check_fill(&self, trade_price: f64, trade_side: Side) -> bool {
        match self.side {
            Side::Buy => {
                // Bid-Fill: Taker verkauft (Side::Sell) zum Bid-Preis oder darunter
                trade_side == Side::Sell && trade_price <= self.price
            }
            Side::Sell => {
                // Ask-Fill: Taker kauft (Side::Buy) zum Ask-Preis oder darüber
                trade_side == Side::Buy && trade_price >= self.price
            }
        }
    }

    /// Markiert Order als ausgeführt
    pub fn mark_filled(&mut self, fill_price: f64, fill_ts: u64) {
        self.filled = true;
        self.fill_price = Some(fill_price);
        self.fill_ts = Some(fill_ts);
    }

    /// Alter der Order in Millisekunden
    pub fn age_ms(&self, current_ts: u64) -> u64 {
        current_ts.saturating_sub(self.placed_at_ts)
    }
}

/// Blockierte Quote für Opportunity-Cost-Monitoring
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BlockedQuote {
    pub price: f64,
    pub side: Side,
    pub ts: u64,
    pub reason: BlockReason,
}

/// Grund warum eine Quote blockiert wurde
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum BlockReason {
    GhostDirection,      // Ghost-Direction-Filter (bid/ask statt neutral)
    AdvSelCap,           // Adverse-Selection-Hard-Cap überschritten
    LowConfidence,       // Confidence-Score unter Threshold
    InventoryRisk,       // Inventar-Risiko zu hoch
    SessionDrawdown,     // Session-Drawdown-Limit erreicht
}

impl BlockedQuote {
    pub fn new(price: f64, side: Side, ts: u64, reason: BlockReason) -> Self {
        Self { price, side, ts, reason }
    }

    pub fn is_bid(&self) -> bool {
        self.side == Side::Buy
    }

    pub fn is_ask(&self) -> bool {
        self.side == Side::Sell
    }

    /// Alter der blockierten Quote in Millisekunden
    pub fn age_ms(&self, current_ts: u64) -> u64 {
        current_ts.saturating_sub(self.ts)
    }
}

/// Fill-Ergebnis für Tracking und Logging
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FillResult {
    pub order_side: Side,
    pub fill_price: f64,
    pub fill_size: f64,
    pub fill_ts: u64,
    pub entry_mid: f64,       // Mid-Preis bei Entry (für PnL)
    pub pnl_bps: f64,         // Realisierter PnL in bps
    pub was_reduction: bool,  // War dies eine Positionsreduktion?
}

impl FillResult {
    pub fn new(
        order_side: Side,
        fill_price: f64,
        fill_size: f64,
        fill_ts: u64,
        entry_mid: f64,
        was_reduction: bool,
    ) -> Self {
        // PnL-Berechnung: (exit - entry) / entry * 10_000 * direction
        let direction = order_side.sign();
        let pnl_bps = (fill_price - entry_mid) / entry_mid * 10_000.0 * direction;

        Self {
            order_side,
            fill_price,
            fill_size,
            fill_ts,
            entry_mid,
            pnl_bps,
            was_reduction,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_side_conversion() {
        assert_eq!(Side::from_str("B"), Side::Buy);
        assert_eq!(Side::from_str("SELL"), Side::Sell);
        assert_eq!(Side::Buy.opposite(), Side::Sell);
        assert_eq!(Side::Sell.sign(), -1.0);
    }

    #[test]
    fn test_virtual_order_fill() {
        let bid = VirtualOrder::new_limit(Side::Buy, 40.0, 1.0, 1000);
        assert!(bid.check_fill(39.99, Side::Sell)); // Fill bei 39.99
        assert!(!bid.check_fill(40.01, Side::Sell)); // Kein Fill bei 40.01
    }
}