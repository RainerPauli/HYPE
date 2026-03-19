// HYPE/src/types.rs
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct L2Level { pub price: Decimal, pub size: Decimal }

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct L2Snapshot {
    pub timestamp: u64,
    pub bids: Vec<L2Level>,
    pub asks: Vec<L2Level>,
}

/// Behebt E0609: Vollständige DNA für l2book_analyzer & sim_trader
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct L2Dna {
    pub mid: f64,
    pub spread_bps: f64,
    pub ofi: f64,
    pub avg_spread_bps: f64,
    pub spread_volatility: f64,
    pub order_flow_imbalance_std: f64,
    pub absorption_efficiency: f64,
    pub orderbook_elasticity: f64,
    pub mlofi_exp: f64,
    pub z_velocity: f64,
    pub price_impact_kyle: f64,
    pub avg_trade_size_usd: f64,
    pub battle_zone_density: f64,
    pub ghost_liquidity_ratio: f64,
    pub effective_depth_limit: f64,
    pub ghost_z: f64,
    pub market_gravity_score: f64,
    pub inventory_risk_score: f64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct TradeDna {
    pub avg_tick_gap_ms: f64,
    pub quantum_step_prob: f64,
    pub side_bias: f64,
    pub avg_trade_size_usd: f64,
    pub vpin: f64,
    pub price_impact_kyle: f64,
    pub mlofi_exp: f64,
    pub informed_trade_pressure: f64,
    pub velocity: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum TradeSide { Buy, Sell }

impl TradeSide {
    pub fn as_str(&self) -> &'static str {
        match self { TradeSide::Buy => "B", TradeSide::Sell => "S" }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TradeEvent {
    pub timestamp: u64,
    pub price: Decimal,
    pub size: Decimal,
    pub side: TradeSide,
    pub trade_id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CtxEvent {
    pub timestamp: u64,
    pub mark_px: Decimal,
    pub funding_rate: Decimal,
    pub open_interest: Decimal,
    pub day_volume: Decimal,
}