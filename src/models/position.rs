// HYPE/src/models/position.rs
//! Position-Tracking und Risk-Metrics

use serde::{Serialize, Deserialize};
use super::order::FillResult;

/// Position-Zustand (Long/Short/Flat)
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum PositionState {
    Flat,
    Long,
    Short,
}

impl PositionState {
    pub fn from_size(size: f64) -> Self {
        if size > 0.01 {
            PositionState::Long
        } else if size < -0.01 {
            PositionState::Short
        } else {
            PositionState::Flat
        }
    }

    pub fn sign(&self) -> f64 {
        match self {
            PositionState::Long => 1.0,
            PositionState::Short => -1.0,
            PositionState::Flat => 0.0,
        }
    }
}

/// Aktuelle Position mit Entry-Tracking
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Position {
    pub size: f64,              // Positiv = Long, Negativ = Short
    pub entry_mid: f64,         // VWAP Entry-Preis (Mid bei erstem Fill)
    pub entry_ts: u64,          // Timestamp der Positionseröffnung
    pub state: PositionState,
    
    // Tracking für PnL
    pub unrealized_pnl_bps: f64,
    pub trade_max_unrealized: f64,  // Höchster unrealisierter Gewinn in diesem Trade
    pub current_mid: f64,           // Aktueller Mid-Preis (für Berechnungen)
}

impl Position {
    pub fn new() -> Self {
        Self {
            size: 0.0,
            entry_mid: 0.0,
            entry_ts: 0,
            state: PositionState::Flat,
            unrealized_pnl_bps: 0.0,
            trade_max_unrealized: 0.0,
            current_mid: 0.0,
        }
    }

    /// Aktualisiert unrealisierten PnL basierend auf aktuellem Mid
    pub fn update_unrealized(&mut self, current_mid: f64) {
        if self.state == PositionState::Flat || self.entry_mid < 1e-10 {
            self.unrealized_pnl_bps = 0.0;
            return;
        }

        self.current_mid = current_mid;
        let direction = self.state.sign();
        self.unrealized_pnl_bps = 
            (current_mid - self.entry_mid) / self.entry_mid * 10_000.0 * direction;

        // Track maximalen unrealisierten Gewinn
        if self.unrealized_pnl_bps > self.trade_max_unrealized {
            self.trade_max_unrealized = self.unrealized_pnl_bps;
        }
    }

    /// Verarbeitet einen Fill und aktualisiert die Position
    pub fn apply_fill(&mut self, fill: &FillResult, current_ts: u64) {
        let fill_direction = fill.order_side.sign();
        let fill_size = fill.fill_size * fill_direction;

        if self.state == PositionState::Flat {
            // Neue Position eröffnen
            self.size = fill_size;
            self.entry_mid = fill.fill_price;
            self.entry_ts = current_ts;
            self.state = PositionState::from_size(self.size);
        } else if (self.size > 0.0 && fill_direction < 0.0) 
               || (self.size < 0.0 && fill_direction > 0.0) {
            // Positionsreduktion oder Close
            let abs_fill = fill_size.abs();
            let abs_size = self.size.abs();
            
            if abs_fill >= abs_size {
                // Position geschlossen oder gedreht
                let _closing_size = abs_size.min(abs_fill);
                self.size += fill_size; // Rest ist neue Position
                self.state = PositionState::from_size(self.size);
                
                if self.state == PositionState::Flat {
                    self.entry_mid = 0.0;
                    self.entry_ts = 0;
                    self.trade_max_unrealized = 0.0;
                } else {
                    // Position gedreht → neuer Entry
                    self.entry_mid = fill.fill_price;
                    self.entry_ts = current_ts;
                    self.trade_max_unrealized = 0.0;
                }
            } else {
                // Nur Reduktion
                self.size += fill_size;
            }
        } else {
            // Position aufbauen (gleiche Richtung)
            let prev_size = self.size;
            self.size += fill_size;
            
            // VWAP Entry-Update
            if prev_size.abs() > 1e-10 {
                self.entry_mid = (self.entry_mid * prev_size.abs() 
                                + fill.fill_price * fill_size.abs()) 
                               / self.size.abs();
            }
            self.state = PositionState::from_size(self.size);
        }

        // Unrealized PnL sofort aktualisieren
        self.update_unrealized(self.current_mid);
    }

    /// Schließt die Position komplett (für Stop-Loss / Tau-Exit)
    pub fn close(&mut self, exit_price: f64, _current_ts: u64) -> f64 {
        if self.state == PositionState::Flat {
            return 0.0;
        }

        let realized_pnl = self.unrealized_pnl_bps;
        
        self.size = 0.0;
        self.entry_mid = 0.0;
        self.entry_ts = 0;
        self.state = PositionState::Flat;
        self.unrealized_pnl_bps = 0.0;
        self.trade_max_unrealized = 0.0;
        self.current_mid = exit_price;

        realized_pnl
    }

    /// Prüft ob Position existiert
    pub fn is_open(&self) -> bool {
        self.state != PositionState::Flat
    }

    /// Größe der Position (absolut)
    pub fn abs_size(&self) -> f64 {
        self.size.abs()
    }

    /// Alter der Position in Millisekunden
    pub fn age_ms(&self, current_ts: u64) -> u64 {
        if self.entry_ts > 0 {
            current_ts.saturating_sub(self.entry_ts)
        } else {
            0
        }
    }
}

impl Default for Position {
    fn default() -> Self {
        Self::new()
    }
}

/// PnL-Metriken für Session-Tracking
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct PnLMetrics {
    pub realized_pnl_bps: f64,
    pub unrealized_pnl_bps: f64,
    pub total_pnl_bps: f64,
    pub session_high_water: f64,
    pub session_drawdown: f64,
    pub consecutive_losses: u32,
    pub total_trades: u64,
    pub winning_trades: u64,
    pub win_rate: f64,
}

impl PnLMetrics {
    pub fn new() -> Self {
        Self::default()
    }

    /// Aktualisiert Metriken nach einem Trade
    pub fn record_trade(&mut self, pnl_bps: f64) {
        self.realized_pnl_bps += pnl_bps;
        self.total_pnl_bps = self.realized_pnl_bps + self.unrealized_pnl_bps;
        self.total_trades += 1;

        if pnl_bps > 0.0 {
            self.winning_trades += 1;
            self.consecutive_losses = 0;
        } else {
            self.consecutive_losses += 1;
        }

        self.win_rate = if self.total_trades > 0 {
            self.winning_trades as f64 / self.total_trades as f64
        } else {
            0.0
        };

        // High-Water und Drawdown
        if self.realized_pnl_bps > self.session_high_water {
            self.session_high_water = self.realized_pnl_bps;
            self.session_drawdown = 0.0;
        } else {
            self.session_drawdown = self.session_high_water - self.realized_pnl_bps;
        }
    }

    /// Setzt unrealisierten PnL (nach Close)
    pub fn set_unrealized(&mut self, pnl_bps: f64) {
        self.unrealized_pnl_bps = pnl_bps;
        self.total_pnl_bps = self.realized_pnl_bps + pnl_bps;
    }

    /// Prüft Drawdown-Limit
    pub fn is_drawdown_exceeded(&self, max_drawdown_bps: f64) -> bool {
        self.session_drawdown > max_drawdown_bps
    }
}

/// Risk-Metriken für Position-Management
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct RiskMetrics {
    pub inventory_risk_score: f64,
    pub exposure_usd: f64,
    pub leverage_used: f64,
    pub margin_used: f64,
    pub margin_available: f64,
    pub liquidation_distance_bps: f64,
}

impl RiskMetrics {
    pub fn new() -> Self {
        Self::default()
    }

    /// Berechnet Risk-Metriken basierend auf Position und Balance
    pub fn calculate(
        position: &Position,
        balance_usd: f64,
        leverage: f64,
        current_price: f64,
    ) -> Self {
        let exposure_usd = position.abs_size() * current_price;
        let margin_used = exposure_usd / leverage;
        let margin_available = balance_usd - margin_used;
        let leverage_used = if balance_usd > 0.0 {
            exposure_usd / balance_usd
        } else {
            0.0
        };

        // Liquidation-Distance (vereinfacht)
        let liquidation_distance_bps = if leverage_used > 0.0 {
            (1.0 / leverage_used) * 10_000.0
        } else {
            10_000.0
        };

        // Inventory-Risk (0.0 = kein Risiko, 1.0 = maximales Risiko)
        let inventory_risk_score = (leverage_used / leverage).clamp(0.0, 1.0);

        Self {
            inventory_risk_score,
            exposure_usd,
            leverage_used,
            margin_used,
            margin_available,
            liquidation_distance_bps,
        }
    }

    /// Prüft ob Margin-Limit erreicht ist
    pub fn is_margin_exceeded(&self, max_margin_usage: f64) -> bool {
        self.margin_available < 0.0 || self.leverage_used > max_margin_usage
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_position_open_close() {
        let mut pos = Position::new();
        assert_eq!(pos.state, PositionState::Flat);
        assert!(!pos.is_open());

        // Simulierter Fill
        pos.size = 1.0;
        pos.entry_mid = 40.0;
        pos.state = PositionState::Long;
        assert!(pos.is_open());

        // Close
        let pnl = pos.close(40.5, 1000);
        assert!(!pos.is_open());
        assert!(pnl > 0.0); // Profitabler Close
    }

    #[test]
    fn test_pnl_metrics() {
        let mut metrics = PnLMetrics::new();
        metrics.record_trade(10.0); // Win
        metrics.record_trade(-5.0); // Loss
        
        assert_eq!(metrics.total_trades, 2);
        assert_eq!(metrics.winning_trades, 1);
        assert!((metrics.win_rate - 0.5).abs() < 0.01);
    }
}