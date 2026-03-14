use serde::{Serialize, Deserialize};
use tracing::info;

// ─── Config ──────────────────────────────────────────────────────────────────

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SimConfig {
    pub sim_size: f64,              // HYPE pro Fill
    pub spread_multiplier: f64,     // half_spread = adv_sel * multiplier
    pub min_half_spread_bps: f64,   // Mindest-Half-Spread
    pub adv_sel_hard_cap: f64,      // bps — über diesem Wert kein Quote
    pub max_position: f64,          // max ±5 HYPE
    pub order_refresh_ms: u64,      // neu quotieren alle 468ms
    pub ghost_z_threshold: f64,     // ghost_z Threshold für den Gate-Filter
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SimPersistence {
    pub config: SimConfig,
    pub state:  SimState,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct SimState {
    pub position: f64,
    pub entry_mid: f64,
    pub realized_pnl: f64,
    pub total_fills: u64,
    pub fills_bid: u64,
    pub fills_ask: u64,
}

impl Default for SimConfig {
    fn default() -> Self {
        Self {
            sim_size: 1.0,
            spread_multiplier: 1.5,
            min_half_spread_bps: 0.5,
            adv_sel_hard_cap: 3.0,
            max_position: 5.0,
            order_refresh_ms: 468,
            ghost_z_threshold: 1.5,
        }
    }
}

// ─── Types ───────────────────────────────────────────────────────────────────

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum GhostDirection {
    Bid,
    Ask,
    Neutral,
}

#[derive(Debug, Clone, Default)]
pub struct ParameterDelta {
    pub ghost_z_adj:         Option<f64>,
    pub half_spread_adj:     Option<f64>,
    pub spread_mult_adj:     Option<f64>,
    pub max_pos_adj:         Option<f64>,
}

#[derive(Debug, Clone)]
pub struct VirtualOrder {
    pub price: f64,
    pub size: f64,
}

// ─── SimTrader ────────────────────────────────────────────────────────────────

#[derive(Debug)]
pub struct SimTrader {
    pub config: SimConfig,
    pub position: f64,           // long > 0, short < 0
    pub entry_mid: f64,          // VWAP Entry-Preis (mid bei Fill)
    pub realized_pnl: f64,       // kumulierter PnL in bps
    pub unrealized_pnl: f64,     // aktueller unrealized (bei offener Position)
    pub total_fills: u64,
    pub fills_bid: u64,
    pub fills_ask: u64,
    pub ticks_quoted: u64,
    pub ticks_skipped_gate: u64,
    pub ticks_skipped_cap: u64,
    bid_order: Option<VirtualOrder>,
    ask_order: Option<VirtualOrder>,
    last_quote_ts: u64,
}

impl SimTrader {
    pub fn new(config: SimConfig, state: SimState) -> Self {
        SimTrader {
            config,
            position: state.position,
            entry_mid: state.entry_mid,
            realized_pnl: state.realized_pnl,
            unrealized_pnl: 0.0,
            total_fills: state.total_fills,
            fills_bid: state.fills_bid,
            fills_ask: state.fills_ask,
            ticks_quoted: 0,
            ticks_skipped_gate: 0,
            ticks_skipped_cap: 0,
            bid_order: None,
            ask_order: None,
            last_quote_ts: 0,
        }
    }

    pub fn get_state(&self) -> SimState {
        SimState {
            position: self.position,
            entry_mid: self.entry_mid,
            realized_pnl: self.realized_pnl,
            total_fills: self.total_fills,
            fills_bid: self.fills_bid,
            fills_ask: self.fills_ask,
        }
    }

    /// Haupteinsprungpunkt — einmal pro L2-Tick aufrufen.
    ///
    /// `trade_prices`: alle Trades seit dem letzten Tick, als (price, side).
    /// side: "B" = Taker-Buy (Aggressor kauft → Ask wird gefüllt),
    ///       "S" = Taker-Sell (Aggressor verkauft → Bid wird gefüllt).
    pub fn on_tick(
        &mut self,
        mid: f64,
        spread_bps: f64,
        filtered_adv_sel: f64,
        ghost_dir: GhostDirection,
        trade_prices: &[(f64, String)],
        ts: u64,
    ) {
        // 1. Fill-Check gegen bestehende virtuelle Orders
        self.check_fills(mid, trade_prices);

        // 2. Unrealized PnL aktualisieren
        self.update_unrealized(mid);

        // 3. Order-Refresh wenn Zeitfenster abgelaufen
        if ts.saturating_sub(self.last_quote_ts) >= self.config.order_refresh_ms {
            self.refresh_orders(mid, spread_bps, filtered_adv_sel, ghost_dir, ts);
        }
    }

    pub fn reset_counters(&mut self) {
        self.ticks_quoted = 0;
        self.ticks_skipped_gate = 0;
        self.ticks_skipped_cap = 0;
    }

    pub fn apply_delta(&mut self, delta: ParameterDelta) {
        if let Some(adj) = delta.ghost_z_adj {
            self.config.ghost_z_threshold = (self.config.ghost_z_threshold + adj).clamp(0.5, 5.0);
            info!("[Sim] ghost_z_threshold → {:.2}", self.config.ghost_z_threshold);
        }
        if let Some(adj) = delta.half_spread_adj {
            self.config.min_half_spread_bps = (self.config.min_half_spread_bps + adj).clamp(0.1, 5.0);
            info!("[Sim] min_half_spread_bps → {:.2}", self.config.min_half_spread_bps);
        }
        if let Some(adj) = delta.spread_mult_adj {
            self.config.spread_multiplier = (self.config.spread_multiplier + adj).clamp(1.0, 3.0);
            info!("[Sim] spread_multiplier → {:.2}", self.config.spread_multiplier);
        }
        if let Some(adj) = delta.max_pos_adj {
            self.config.max_position = (self.config.max_position + adj).clamp(1.0, 20.0);
            info!("[Sim] max_position → {:.1}", self.config.max_position);
        }
    }

    /// Log-Summary — alle 500 L2-Ticks aufrufen.
    pub fn log_summary(&self) {
        info!(
            "[Sim] pos={:.2} | real={:+.3}bps unreal={:+.3}bps | fills={} (B:{} A:{}) | quoted={} skip_gate={} skip_cap={}",
            self.position,
            self.realized_pnl,
            self.unrealized_pnl,
            self.total_fills,
            self.fills_bid,
            self.fills_ask,
            self.ticks_quoted,
            self.ticks_skipped_gate,
            self.ticks_skipped_cap,
        );
    }

    // ─── Private ─────────────────────────────────────────────────────────────

    fn check_fills(&mut self, mid: f64, trade_prices: &[(f64, String)]) {
        for (trade_px, side) in trade_prices {
            // Bid-Fill: Taker verkauft (side="S"), Preis trifft unsere Bid-Order
            if let Some(ref bid) = self.bid_order.clone() {
                if side == "S" && *trade_px <= bid.price {
                    let size = bid.size;
                    self.apply_bid_fill(mid, size);
                    self.bid_order = None;
                }
            }

            // Ask-Fill: Taker kauft (side="B"), Preis trifft unsere Ask-Order
            if let Some(ref ask) = self.ask_order.clone() {
                if side == "B" && *trade_px >= ask.price {
                    let size = ask.size;
                    self.apply_ask_fill(mid, size);
                    self.ask_order = None;
                }
            }
        }
    }

    fn apply_bid_fill(&mut self, mid: f64, size: f64) {
        self.fills_bid += 1;
        self.total_fills += 1;

        if self.position < 0.0 {
            // Short wird reduziert / geschlossen → realized PnL
            let closing_size = size.min(self.position.abs());
            if self.entry_mid > 0.0 {
                // Short: wir haben zu entry_mid verkauft, schließen jetzt bei mid
                // Profit wenn mid < entry_mid
                let pnl_bps = (self.entry_mid - mid) / self.entry_mid * 10_000.0;
                self.realized_pnl += pnl_bps * (closing_size / size);
            }
            self.position += size;
            if self.position >= 0.0 {
                self.entry_mid = if self.position > 0.0 { mid } else { 0.0 };
            }
        } else {
            // Long aufbauen / erweitern → VWAP Entry-Update
            let prev_size = self.position;
            let new_size = prev_size + size;
            if prev_size == 0.0 {
                self.entry_mid = mid;
            } else {
                self.entry_mid = (self.entry_mid * prev_size + mid * size) / new_size;
            }
            self.position = new_size;
        }
    }

    fn apply_ask_fill(&mut self, mid: f64, size: f64) {
        self.fills_ask += 1;
        self.total_fills += 1;

        if self.position > 0.0 {
            // Long wird reduziert / geschlossen → realized PnL
            let closing_size = size.min(self.position);
            if self.entry_mid > 0.0 {
                // Long: wir haben zu entry_mid gekauft, schließen jetzt bei mid
                // Profit wenn mid > entry_mid
                let pnl_bps = (mid - self.entry_mid) / self.entry_mid * 10_000.0;
                self.realized_pnl += pnl_bps * (closing_size / size);
            }
            self.position -= size;
            if self.position <= 0.0 {
                self.entry_mid = if self.position < 0.0 { mid } else { 0.0 };
            }
        } else {
            // Short aufbauen / erweitern → VWAP Entry-Update
            let prev_size = self.position.abs();
            let new_size = prev_size + size;
            if prev_size == 0.0 {
                self.entry_mid = mid;
            } else {
                self.entry_mid = (self.entry_mid * prev_size + mid * size) / new_size;
            }
            self.position -= size;
        }
    }

    fn update_unrealized(&mut self, mid: f64) {
        if self.position == 0.0 || self.entry_mid == 0.0 {
            self.unrealized_pnl = 0.0;
            return;
        }
        let direction = self.position.signum();
        self.unrealized_pnl = (mid - self.entry_mid) / self.entry_mid * 10_000.0 * direction;
    }

    fn refresh_orders(
        &mut self,
        mid: f64,
        _spread_bps: f64,
        filtered_adv_sel: f64,
        ghost_dir: GhostDirection,
        ts: u64,
    ) {
        self.bid_order = None;
        self.ask_order = None;
        self.last_quote_ts = ts;

        // Gate 1: Ghost-Direction-Filter (H3-Kernbefund)
        if ghost_dir != GhostDirection::Neutral {
            self.ticks_skipped_gate += 1;
            return;
        }

        // Gate 2: Hard Cap auf Adverse Selection
        if filtered_adv_sel > self.config.adv_sel_hard_cap {
            self.ticks_skipped_cap += 1;
            return;
        }

        // Quote-Breite: Kalman-gefilterter Adverse-Selection-Wert × Multiplier
        let half_spread =
            (filtered_adv_sel * self.config.spread_multiplier).max(self.config.min_half_spread_bps);

        let bid_px = mid * (1.0 - half_spread / 10_000.0);
        let ask_px = mid * (1.0 + half_spread / 10_000.0);

        self.ticks_quoted += 1;

        // Position-Cap: Bid-Seite skippen wenn bereits MAX_POSITION long
        if self.position < self.config.max_position {
            self.bid_order = Some(VirtualOrder {
                price: bid_px,
                size: self.config.sim_size,
            });
        }

        // Position-Cap: Ask-Seite skippen wenn bereits MAX_POSITION short
        if self.position > -self.config.max_position {
            self.ask_order = Some(VirtualOrder {
                price: ask_px,
                size: self.config.sim_size,
            });
        }
    }
}
