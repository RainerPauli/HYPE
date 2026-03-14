// HYPE/src/types.rs

use rust_decimal::Decimal;

#[derive(Debug, Clone)]
pub struct L2Level {
    pub price: Decimal,
    pub size:  Decimal,
}

#[derive(Debug, Clone)]
pub struct L2Snapshot {
    // symbol entfernt — HYPE-only, implizit
    pub timestamp: u64,
    pub bids:      Vec<L2Level>,
    pub asks:      Vec<L2Level>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum TradeSide {
    Buy,
    Sell,
}

impl TradeSide {
    pub fn as_str(&self) -> &'static str {
        match self {
            TradeSide::Buy  => "B",
            TradeSide::Sell => "S",
        }
    }
}
