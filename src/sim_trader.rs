use serde::{Serialize, Deserialize};
use tracing::{info, warn};

// ─── Config ──────────────────────────────────────────────────────────────────

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SimConfig {
    #[serde(default)]
    pub sim_size: f64,              // HYPE pro Fill
    #[serde(default)]
    pub spread_multiplier: f64,     // half_spread = adv_sel * multiplier
    #[serde(default)]
    pub min_half_spread_bps: f64,   // Mindest-Half-Spread
    #[serde(default)]
    pub adv_sel_hard_cap: f64,      // bps — über diesem Wert kein Quote
    #[serde(default)]
    pub max_position: f64,          // max ±5 HYPE
    #[serde(default)]
    pub order_refresh_ms: u64,      // neu quotieren alle 468ms
    #[serde(default)]
    pub ghost_z_threshold: f64,     // ghost_z Threshold für den Gate-Filter
    #[serde(default)]
    pub max_loss_bps_session: f64,  // Session-Verlustbegrenzung (Circuit Breaker)
    // --- Phase 18: Alliance Priors ---
    #[serde(default = "default_per_trade_stop")]
    pub per_trade_stop_bps: f64,    // 8.9 bps für HYPE
    #[serde(default = "default_tau_long")]
    pub tau_ms_long: u64,           // 225s
    #[serde(default = "default_tau_short")]
    pub tau_ms_short: u64,          // 270s
    #[serde(default = "default_hard_stop_cap")]
    pub per_trade_stop_hard_cap_bps: f64, // z.B. 22.25 bps (2.5x base)
    #[serde(default = "default_tp_threshold")]
    pub tp_threshold_bps: f64,      // 3.0 bps
    #[serde(default = "default_tp_gravity")]
    pub tp_gravity_threshold: f64,  // 0.3
    #[serde(default = "default_leverage")]
    pub leverage: f64,              // 10.0
    #[serde(default = "default_boost")]
    pub boost_factor: f64,          // 3.0
    #[serde(default = "default_ofi_min")]
    pub ofi_min: f64,               // 0.523
    #[serde(default = "default_vel_min")]
    pub vel_min: f64,               // 1.658
}

// Serde Default-Helfer
fn default_per_trade_stop() -> f64 { 8.9 }
fn default_tau_long() -> u64 { 225_000 }
fn default_tau_short() -> u64 { 270_000 }
fn default_hard_stop_cap() -> f64 { 8.9 * 2.5 }
fn default_tp_threshold() -> f64 { 3.0 }
fn default_tp_gravity() -> f64 { 0.3 }
fn default_leverage() -> f64 { 10.0 }
fn default_boost() -> f64 { 3.0 }
fn default_ofi_min() -> f64 { 0.01 }
fn default_vel_min() -> f64 { 0.01 }

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SimPersistence {
    #[serde(default)]
    pub config: SimConfig,
    #[serde(default)]
    pub state:  SimState,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct SimState {
    #[serde(default)]
    pub position: f64,
    #[serde(default)]
    pub entry_mid: f64,
    #[serde(default)]
    pub entry_ts: u64,              // Wann wurde die Position eröffnet?
    #[serde(default = "default_balance")]
    pub balance: f64,
    #[serde(default)]
    pub realized_pnl: f64,
    #[serde(default)]
    pub total_fills: u64,
    #[serde(default)]
    pub fills_bid: u64,
    #[serde(default)]
    pub fills_ask: u64,
    #[serde(default)]
    pub l2_update_count: u64,
    #[serde(default)]
    pub tick_count: u64,
    #[serde(default)]
    pub virtual_stop_avoidance_count: u64,
    #[serde(default)]
    pub avoided_loss_sum: f64,
    #[serde(default)]
    pub tp_damping_count: u64,
    #[serde(default)]
    pub tp_extra_alpha_bps: f64,
    #[serde(default)]
    pub cumulative_max_unrealized: f64,
    #[serde(default)]
    pub total_time_saved_ms: u64,
}

fn default_balance() -> f64 { 200.0 }

impl Default for SimConfig {
    fn default() -> Self {
        Self {
            sim_size: 1.0,
            spread_multiplier: 1.0,
            min_half_spread_bps: 0.1,
            adv_sel_hard_cap: 1.5,
            max_position: 5.0,
            order_refresh_ms: 468,
            ghost_z_threshold: 0.8,
            max_loss_bps_session: 500.0,
            per_trade_stop_bps: default_per_trade_stop(),
            per_trade_stop_hard_cap_bps: default_hard_stop_cap(),
            tp_threshold_bps: default_tp_threshold(),
            tp_gravity_threshold: default_tp_gravity(),
            leverage: default_leverage(),
            boost_factor: default_boost(),
            tau_ms_long: default_tau_long(),
            tau_ms_short: default_tau_short(),
            ofi_min: default_ofi_min(),
            vel_min: default_vel_min(),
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

#[derive(Debug, Clone)]
pub struct BlockedQuote {
    pub price: f64,
    pub side: String, // "B" or "S"
    pub ts: u64,
}

#[derive(Debug, Default)]
pub struct VirtualFillMonitor {
    pub blocked_quotes: Vec<BlockedQuote>,
    pub successful_virtual_fills: u64,
    pub total_skips: u64,
    pub last_adjustment_ts: u64,
    pub last_adjustment_tick: u64,
}

impl VirtualFillMonitor {
    pub fn check_fills(&mut self, trade_prices: &[(f64, String)], current_ts: u64) {
        // Window: 10 seconds for Opportunity Cost
        let window_ms = 10_000;
        
        // Remove old blocked quotes
        self.blocked_quotes.retain(|q| current_ts.saturating_sub(q.ts) < window_ms);

        for (trade_px, side) in trade_prices {
            let mut filled_indices = Vec::new();
            for (idx, q) in self.blocked_quotes.iter().enumerate() {
                if q.side == *side {
                    let is_fill = if side == "S" {
                        *trade_px <= q.price // Bid-Fill
                    } else {
                        *trade_px >= q.price // Ask-Fill
                    };

                    if is_fill {
                        self.successful_virtual_fills += 1;
                        filled_indices.push(idx);
                    }
                }
            }
            // Remove filled quotes to avoid double counting
            for idx in filled_indices.into_iter().rev() {
                self.blocked_quotes.remove(idx);
            }
        }
    }

    pub fn oc_ratio(&self) -> f64 {
        if self.total_skips == 0 { return 0.0; }
        self.successful_virtual_fills as f64 / self.total_skips as f64
    }
}

// ─── SimTrader ────────────────────────────────────────────────────────────────

#[derive(Debug)]
pub struct SimTrader {
    pub config: SimConfig,
    pub position: f64,           // long > 0, short < 0
    pub entry_mid: f64,          // VWAP Entry-Preis (mid bei Fill)
    pub entry_ts: u64,           // Zeitstempel der ersten Positionseröffnung
    pub balance: f64,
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
    pub ticks_since_fill: u64,    // Zähler für Anti-Paralyse
    pub virtual_stop_avoidance_count: u64,
    pub avoided_loss_sum: f64,
    pub tp_damping_count: u64,
    pub tp_extra_alpha_bps: f64,
    pub cumulative_max_unrealized: f64,
    pub trade_max_unrealized: f64,
    pub total_time_saved_ms: u64,
    pub current_trade_multiplier: f64, // Track for exit logic
    pub oc_monitor: VirtualFillMonitor,
    pub last_adj_tick: u64, // For loop damping (Inertia)
}

impl SimTrader {
    pub fn new(mut config: SimConfig, state: SimState) -> Self {
        // Sanity-Check: Tau/Stop-Loss dürfen niemals 0 sein (verhindert 0ms Paralyse)
        if config.tau_ms_long == 0 { config.tau_ms_long = default_tau_long(); }
        if config.tau_ms_short == 0 { config.tau_ms_short = default_tau_short(); }
        if config.per_trade_stop_bps <= 0.0 { config.per_trade_stop_bps = default_per_trade_stop(); }
    
        config.ghost_z_threshold = config.ghost_z_threshold.max(crate::sim_feedback::GHOST_Z_MIN);

        Self {
            config,
            position:       state.position,
            entry_mid:     state.entry_mid,
            entry_ts:      state.entry_ts,
            balance:       state.balance,
            realized_pnl:  state.realized_pnl,
            unrealized_pnl: 0.0,
            total_fills:   state.total_fills,
            fills_bid:     state.fills_bid,
            fills_ask:     state.fills_ask,
            ticks_quoted:  0,
            ticks_skipped_gate: 0,
            ticks_skipped_cap : 0,
            bid_order: None,
            ask_order: None,
            last_quote_ts: 0,
            ticks_since_fill: 0,
            virtual_stop_avoidance_count: state.virtual_stop_avoidance_count,
            avoided_loss_sum: state.avoided_loss_sum,
            tp_damping_count: state.tp_damping_count,
            tp_extra_alpha_bps: state.tp_extra_alpha_bps,
            cumulative_max_unrealized: state.cumulative_max_unrealized,
            trade_max_unrealized: 0.0,
            total_time_saved_ms: state.total_time_saved_ms,
            current_trade_multiplier: 1.0,
            oc_monitor: VirtualFillMonitor::default(),
            last_adj_tick: 0,
        }
    }


    pub fn get_state(&self, l2_count: u64, tick_count: u64) -> SimState {
        SimState {
            position: self.position,
            entry_mid: self.entry_mid,
            entry_ts: self.entry_ts,
            balance: self.balance,
            realized_pnl: self.realized_pnl,
            total_fills: self.total_fills,
            fills_bid: self.fills_bid,
            fills_ask: self.fills_ask,
            l2_update_count: l2_count,
            tick_count: tick_count,
            virtual_stop_avoidance_count: self.virtual_stop_avoidance_count,
            avoided_loss_sum: self.avoided_loss_sum,
            tp_damping_count: self.tp_damping_count,
            tp_extra_alpha_bps: self.tp_extra_alpha_bps,
            cumulative_max_unrealized: self.cumulative_max_unrealized,
            total_time_saved_ms: self.total_time_saved_ms,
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
        sim_ghost_dir: GhostDirection,
        trade_prices: &[(f64, String)],
        ts: u64,
        slope: f64,
        profile: Option<&crate::profile_builder::HypeProfile>,
    ) {
        // 1. Fill-Check gegen bestehende virtuelle Orders
        self.check_fills(mid, trade_prices, ts);
        
        // 1.b Opportunity Cost Monitor
        self.oc_monitor.check_fills(trade_prices, ts);

        // 1.c OC Feedback Loop: 5-Minuten Fenster für Selbstanpassung
        if ts.saturating_sub(self.oc_monitor.last_adjustment_ts) >= 300_000 {
            let ratio = self.oc_monitor.oc_ratio();
            if ratio > 0.60 {
                let old = self.config.ghost_z_threshold;
                self.config.ghost_z_threshold = (old - 0.05).max(crate::sim_feedback::GHOST_Z_MIN);
                info!("[Sim] 🧠 OC-Healing: ratio={:.2} -> Reducing ghost_z_threshold: {:.2} -> {:.2}", ratio, old, self.config.ghost_z_threshold);
            }
            // Reset counters for next window
            self.oc_monitor.successful_virtual_fills = 0;
            self.oc_monitor.total_skips = 0;
            self.oc_monitor.last_adjustment_ts = ts;
        }

        // 1.d Tau-Adjustment: Wenn OC_Ratio extrem hoch, tau temporär senken
        let oc_ratio = self.oc_monitor.oc_ratio();
        if oc_ratio > 0.70 {
            // Wir verpassen zu viele Ticks -> Aggressiverer Exit um Liquidität zu finden
            self.config.tau_ms_long = (self.config.tau_ms_long as f64 * 0.9) as u64;
            self.config.tau_ms_short = (self.config.tau_ms_short as f64 * 0.9) as u64;
            info!("[Sim] ⚡ High-OC Blast: Reducing Tau by 10% to capture missed ticks.");
        }

        // 2. Unrealized PnL aktualisieren
        self.update_unrealized(mid);

        // 2.2 Phase 18: Alliance Stop-Loss & Tau-Exit
        if self.position != 0.0 {
            self.check_empirical_exits(mid, ts, profile);
            self.check_dynamic_tp(mid, ts, profile);
        }

        // 2.5 Anti-Paralyse Zähler
        self.ticks_since_fill += 1;

        // 3. Order-Refresh wenn Zeitfenster abgelaufen
        if ts.saturating_sub(self.last_quote_ts) >= self.config.order_refresh_ms {
            self.refresh_orders(mid, spread_bps, filtered_adv_sel, sim_ghost_dir, ts, slope, profile);
        }
    }

    pub fn apply_delta(&mut self, delta: ParameterDelta) {
        if let Some(adj) = delta.ghost_z_adj {
            // Hardening: Floor 0.80 statt 0.10 (H2-Probe validiert)
            self.config.ghost_z_threshold = (self.config.ghost_z_threshold + adj)
                .clamp(crate::sim_feedback::GHOST_Z_MIN, crate::sim_feedback::GHOST_Z_MAX);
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

    /// Synchronisiert Alliance-Priors aus einem frischen HypeProfile
    pub fn update_from_profile(&mut self, p: &crate::profile_builder::HypeProfile) {
        // Tau-Werte: nur aktualisieren wenn > 1s (verhindert 0ms Paralyse)
        if p.tau_long_ms >= 1000 {
            if self.config.tau_ms_long != p.tau_long_ms {
                info!("[Sim] Tau-Long Sync: {}ms → {}ms", self.config.tau_ms_long, p.tau_long_ms);
                self.config.tau_ms_long = p.tau_long_ms;
            }
        }
        if p.tau_short_ms >= 1000 {
            if self.config.tau_ms_short != p.tau_short_ms {
                info!("[Sim] Tau-Short Sync: {}ms → {}ms", self.config.tau_ms_short, p.tau_short_ms);
                self.config.tau_ms_short = p.tau_short_ms;
            }
        }
    }

    pub fn reset_all(&mut self) {
        info!("[Sim] ♻️ Nuclear Reset: PnL, Position und Fills gelöscht.");
        self.realized_pnl = 0.0;
        self.unrealized_pnl = 0.0;
        self.balance = 200.0;
        self.position = 0.0;
        self.entry_mid = 0.0;
        self.entry_ts = 0;
        self.total_fills = 0;
        self.fills_bid = 0;
        self.fills_ask = 0;
        self.ticks_since_fill = 0;
        self.virtual_stop_avoidance_count = 0;
        self.avoided_loss_sum = 0.0;
        self.tp_damping_count = 0;
        self.tp_extra_alpha_bps = 0.0;
        self.cumulative_max_unrealized = 0.0;
        self.trade_max_unrealized = 0.0;
        self.total_time_saved_ms = 0;
        self.current_trade_multiplier = 1.0;
        self.bid_order = None;
        self.ask_order = None;
    }

    /// Log-Summary — alle 500 L2-Ticks aufrufen.
    pub fn log_summary(&self) {
        info!(
            "[Sim] pos={:.2} | bal={:.1}USD real={:+.3}bps unreal={:+.3}bps | fills={} (B:{} A:{}) | OC_Ratio={:.2}",
            self.position,
            self.balance,
            self.realized_pnl,
            self.unrealized_pnl,
            self.total_fills,
            self.fills_bid,
            self.fills_ask,
            self.oc_monitor.oc_ratio(),
        );

        if self.virtual_stop_avoidance_count > 0 {
            info!(
                "[Sim] 🛡️ Gravity-Stop: avoided_count={} avoided_loss={:.2}bps",
                self.virtual_stop_avoidance_count, self.avoided_loss_sum
            );
        }

        if self.tp_damping_count > 0 {
            info!(
                "[Sim] 🎯 TP-Damping: count={} alpha={:.2}bps time_saved={}ms | efficiency={:.1}%",
                self.tp_damping_count, 
                self.tp_extra_alpha_bps, 
                self.total_time_saved_ms,
                if self.cumulative_max_unrealized > 0.0 { self.realized_pnl / self.cumulative_max_unrealized * 100.0 } else { 0.0 }
            );
        }

        // Fill-Imbalance Check (Adverse Selection Monitor)
        let total = self.fills_bid + self.fills_ask;
        if total >= 20 {
            let imbalance = (self.fills_bid as i64 - self.fills_ask as i64).abs() as f64 / total as f64;
            if imbalance > 0.15 {
                warn!("⚠️ Fill-Imbalance: {:.1}% (B:{} A:{}) - Risk of Toxic Flow!", imbalance * 100.0, self.fills_bid, self.fills_ask);
            }
        }
    }

    fn check_empirical_exits(&mut self, mid: f64, ts: u64, profile: Option<&crate::profile_builder::HypeProfile>) {
        if self.position == 0.0 { return; }

        let base_stop = self.config.per_trade_stop_bps;
        let mut dynamic_stop = base_stop;

        // --- Phase 20: Adaptive Cyber-Stop (Gravity-Stop) ---
        if let Some(p) = profile {
            // 1. Directional Gravity Damping
            // Wir weiten den Puffer nur, wenn die Gravity zur Mean Reversion einlädt.
            let is_underwater = if self.position > 0.0 { mid < self.entry_mid } else { mid > self.entry_mid };
            
            let mut adaptive_buffer = 0.0;
            if is_underwater {
                // Gravity-Damping: bis zu 75% Weitung bei hoher Gravity
                let gravity_damping = base_stop * (p.market_gravity_score * 0.75);
                
                // Volatility-Adaptive Stretch: Stop muss bei Rauschen "atmen"
                let vola_stretch = base_stop * (p.vpin * 0.5 + p.spread_volatility * 50.0);
                
                adaptive_buffer = gravity_damping + vola_stretch;

            // --- Phase 23: Sensitive Exit for Large Positions ---
            if self.current_trade_multiplier > 1.5 {
                // Bei großen Positionen dämpfen wir den Atmen-Puffer
                adaptive_buffer *= 0.5;
            }

                // 2. Ghost-Override (Veto)
                // Wenn der Trend-Indikator massiv gegen uns schlägt, Puffer sofort terminieren.
                let ghost_veto = match p.ghost_direction.as_str() {
                    "Bid" => self.position > 0.0, // Long-Gefahr: Bids verschwinden
                    "Ask" => self.position < 0.0, // Short-Gefahr: Asks verschwinden
                    _ => false,
                };
                if ghost_veto && p.ghost_z > 2.0 {
                    adaptive_buffer = 0.0;
                }
            }

            // 3. Exponential Time-Decay
            // Je länger wir "hoffen", desto enger wird der Stop wieder.
            if self.entry_ts > 0 {
                let duration_ms = ts.saturating_sub(self.entry_ts);
                let tau_limit = if self.position > 0.0 { p.tau_long_ms } else { p.tau_short_ms };
                let tau_eff = tau_limit.max(60_000) as f64; // min 60s für den Decay-Scale
                
                let decay_factor = (-(duration_ms as f64) / tau_eff).exp();
                dynamic_stop = base_stop + (adaptive_buffer * decay_factor);
            }
        }

        // 4. Sicherheits-Schranke (Hard-Cap)
        let hard_cap = self.config.per_trade_stop_hard_cap_bps;
        dynamic_stop = dynamic_stop.min(hard_cap);

        // --- Phase 22: Risk-Free-Profit Trailing (Break-Even Shield) ---
        if self.unrealized_pnl > 3.0 {
            // Stop-Loss auf Entry + 0.5 bps hochziehen
            // Wir simulieren das, indem wir dynamic_stop auf einen Wert setzen, 
            // der bei unrealized_pnl < 0.5 bps triggert.
            // Formel: unrealized_pnl < -dynamic_stop -> liquidation.
            // Wir wollen Trigger bei unrealized_pnl < 0.5. Das ist -dynamic_stop = 0.5 => dynamic_stop = -0.5.
            dynamic_stop = -0.5; 
        }

        // 5. Execution Check
        if self.unrealized_pnl < -dynamic_stop {
            info!(
                "[Sim] 🛑 Stop-Loss ausgelöst ({:.2} bps < -{:.2} bps) | base={:.2}", 
                self.unrealized_pnl, dynamic_stop, base_stop
            );
            self.liquidate_position(mid);
            return;
        }

        // Audit: Tracking der Stop-Loss Vermeidung
        if self.unrealized_pnl < -base_stop {
            self.virtual_stop_avoidance_count += 1;
            self.avoided_loss_sum += self.unrealized_pnl.abs() - base_stop;
        }

        // 6. Klassischer Tau-Exit check
        if self.entry_ts == 0 { return; }
        let duration_ms = ts.saturating_sub(self.entry_ts);
        let tau_limit = if self.position > 0.0 { self.config.tau_ms_long } else { self.config.tau_ms_short };
        let effective_tau = tau_limit.max(1000); 

        if duration_ms >= effective_tau {
            info!("[Sim] ⏳ Tau-Zeit abgelaufen ({}ms >= {}ms, pos={:.2})", duration_ms, effective_tau, self.position);
            self.liquidate_position(mid);
        }
    }

    fn check_dynamic_tp(&mut self, mid: f64, ts: u64, profile: Option<&crate::profile_builder::HypeProfile>) {
        if self.position == 0.0 { return; }
        
        // --- Phase 22: Take-Profit-Damping (TPD) ---
        if let Some(p) = profile {
            let mut effective_tp_threshold = self.config.tp_threshold_bps;
            
            // --- Phase 23: Hard-Exit for Large Positions ---
            if self.current_trade_multiplier > 1.5 {
                effective_tp_threshold = 1.0; // Sofort sichern bei 1.0 bps
            }

            if self.unrealized_pnl > effective_tp_threshold { 
                // 1. Momentum-Sättigungs Weiche
                // Gravity-Exit nur, wenn auch das Momentum stagniert.
                let gravity_fade = p.market_gravity_score < self.config.tp_gravity_threshold && p.mlofi_exp.abs() < 0.10;
                
                // 2. OFI-Veto (Trend-Umkehr)
                let ofi_reversal = if self.position > 0.0 { p.mlofi_exp < -0.05 } else { p.mlofi_exp > 0.05 };
                
                if gravity_fade || ofi_reversal {
                    let reason = if ofi_reversal { "OFI-Reversal" } else { "Gravity-Fade" };
                    
                    self.tp_damping_count += 1;
                    
                    // Tracking: Zeit-Delta & Alpha
                    let duration_ms = ts.saturating_sub(self.entry_ts);
                    let tau_limit = if self.position > 0.0 { self.config.tau_ms_long } else { self.config.tau_ms_short };
                    if tau_limit > duration_ms {
                        self.total_time_saved_ms += tau_limit - duration_ms;
                    }
                    self.tp_extra_alpha_bps += self.unrealized_pnl;

                    info!("[Sim] 🎯 TP-Damping Exit ({}) | pnl={:.2}bps", reason, self.unrealized_pnl);
                    self.liquidate_position(mid);
                }
            }
        }
    }

    fn liquidate_position(&mut self, _mid: f64) {
        // Einfache Liquidierung zum Mid-Preis (konservativ, simuliert Taker-Exit)
        self.realized_pnl += self.unrealized_pnl;
        
        // Cumulative max profit update
        self.cumulative_max_unrealized += self.trade_max_unrealized;
        
        // Balance Update (PnL ist in bps)
        let pnl_factor = self.unrealized_pnl / 10_000.0;
        self.balance *= 1.0 + pnl_factor;

        self.trade_max_unrealized = 0.0;
        self.current_trade_multiplier = 1.0;

        self.position = 0.0;
        self.entry_mid = 0.0;
        self.entry_ts = 0;
        self.unrealized_pnl = 0.0;
    }

    // ─── Private ─────────────────────────────────────────────────────────────

    fn check_fills(&mut self, mid: f64, trade_prices: &[(f64, String)], ts: u64) {
        for (trade_px, side) in trade_prices {
            // Bid-Fill: Taker verkauft (side="S"), Preis trifft unsere Bid-Order
            if let Some(ref bid) = self.bid_order.clone() {
                if side == "S" && *trade_px <= bid.price {
                    let size = bid.size;
                    self.apply_bid_fill(mid, size, ts);
                    self.bid_order = None;
                }
            }

            // Ask-Fill: Taker kauft (side="B"), Preis trifft unsere Ask-Order
            if let Some(ref ask) = self.ask_order.clone() {
                if side == "B" && *trade_px >= ask.price {
                    let size = ask.size;
                    self.apply_ask_fill(mid, size, ts);
                    self.ask_order = None;
                }
            }
        }
    }

    fn apply_bid_fill(&mut self, mid: f64, size: f64, ts: u64) {
        self.fills_bid += 1;
        self.total_fills += 1;
        self.ticks_since_fill = 0; // Reset bei Aktivität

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
                self.entry_ts = ts; // Entry-TS setzen
            } else {
                self.entry_mid = (self.entry_mid * prev_size + mid * size) / new_size;
            }
            self.position = new_size;
        }
    }

    fn apply_ask_fill(&mut self, mid: f64, size: f64, ts: u64) {
        self.fills_ask += 1;
        self.total_fills += 1;
        self.ticks_since_fill = 0; // Reset bei Aktivität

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
                self.entry_ts = ts; // Entry-TS setzen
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
        
        // Trade-spezifisches Max tracken
        if self.unrealized_pnl > self.trade_max_unrealized {
            self.trade_max_unrealized = self.unrealized_pnl;
        }
    }

    fn refresh_orders(
        &mut self,
        mid: f64,
        _spread_bps: f64,
        filtered_adv_sel: f64,
        ghost_dir: GhostDirection,
        ts: u64,
        slope: f64,
        profile: Option<&crate::profile_builder::HypeProfile>,
    ) {
        self.bid_order = None;
        self.ask_order = None;
        self.last_quote_ts = ts;

        // 0. Confidence Bridge & Z-Floor logic
        let mut confidence_boost = 0.0;
        let mut z_floor = 0.0;
        if let Some(p) = profile {
            if p.stationary_score > 0.90 { confidence_boost += 0.3; }
            if p.mee_score > 80.0 { confidence_boost += 0.25; }
            
            // Stationary & Gravity suggest a floor for activity
            if p.stationary_score > 0.95 || p.market_gravity_score > 0.95 {
                z_floor = 0.15; // Hardened floor (was 0.35) to prevent quiet noise-trading
            }
        }
        
        let mut effective_ghost_z_threshold = (self.config.ghost_z_threshold - confidence_boost).max(0.25); // Hard floor 0.25

        // --- Phase 24.2: H4 Pre-Opening Weighting (Asia Open) ---
        if let Some(p) = profile {
            if p.utc_hour == 0 {
                effective_ghost_z_threshold = (effective_ghost_z_threshold - 0.1).max(0.1);
            }
        }

        // --- Phase 24.1: OC Feedback Loop (Cybernetic Autonomy) ---
        // Every 1000 ticks, we evaluate if we are missing too many quotes
        let total_ticks = self.ticks_quoted + self.ticks_skipped_gate + self.ticks_skipped_cap;
        if total_ticks.saturating_sub(self.last_adj_tick) >= 1000 {
            let oc_ratio = self.oc_monitor.oc_ratio();
            if oc_ratio > 0.60 {
                let old_th = self.config.ghost_z_threshold;
                self.config.ghost_z_threshold = (old_th - 0.05).max(0.1);
                info!("🧠 OC-Feedback: High Opportunity Cost ({:.2}) -> ghost_z_threshold decreased: {:.2} -> {:.2}", 
                    oc_ratio, old_th, self.config.ghost_z_threshold);
                
                // Tau-Adjustment: Aggressively seek liquidity if OC is massive
                if oc_ratio > 0.70 {
                    self.config.tau_ms_long = (self.config.tau_ms_long as f64 * 0.9) as u64;
                    self.config.tau_ms_short = (self.config.tau_ms_short as f64 * 0.9) as u64;
                    info!("🧠 OC-Feedback: Massive Opportunity Cost ({:.2}) -> Tau decreased by 10%", oc_ratio);
                }
            }
            self.last_adj_tick = total_ticks;
        }

        // ── Phase 12: Cybernetic Acceleration ──
        // 1. Momentum Scaling: Spread bei steilen Kurven exponentiell weiten
        // Slope ist Preisänderung pro Tick. Wenn > 0.1% des Preises pro Tick -> Spread-Schock
        let slope_impact = (slope.abs() / mid * 10_000.0).powf(1.5); // bps-Steigung gewichtet
        let momentum_mult = 1.0 + slope_impact.min(5.0); // max 6x Spread

        // 2. Inventory Skew: Zieht die gefährdete Seite weg
        // pos_ratio: 1.0 (max long), -1.0 (max short)
        let pos_ratio = self.position / self.config.max_position;
        let bid_skew = if pos_ratio > 0.0 { (1.0 + pos_ratio).powi(2) } else { 1.0 };
        let ask_skew = if pos_ratio < 0.0 { (1.0 + pos_ratio.abs()).powi(2) } else { 1.0 };

        // Gate 0: Hard Cap on Adverse Selection (Priority 1)
        if filtered_adv_sel > self.config.adv_sel_hard_cap {
            self.ticks_skipped_cap += 1;
            return;
        }

        // Gate 1: Ghost-Direction-Filter
        if ghost_dir != GhostDirection::Neutral {
            // Apply Z-Floor: if floor > 0, we might still quote despite ghost_dir
            if z_floor == 0.0 {
                self.ticks_skipped_gate += 1;
                let side = if ghost_dir == GhostDirection::Bid { "B" } else { "S" };
                let price = if side == "B" { mid * (1.0 - 0.0005) } else { mid * (1.0 + 0.0005) };
                self.oc_monitor.blocked_quotes.push(BlockedQuote { price, side: side.to_string(), ts });
                self.oc_monitor.total_skips += 1;
                return;
            }
        }

        // --- Phase 18: Alliance Entry Guards ---
        if let Some(p) = profile {
            // Regime-Specific Weighting for Composite Z (Phase 20)
            // Goal: Match weights to market context (Oscillatory, Trending, Volatile)
            let z_calc = match p.regime_label.as_str() {
                "Oscillatory" => {
                    // MRP (40%), Entropy (30%), Ghost (15%), MLOFI (15%)
                    // Original weights: MLOFI(40), Ghost(25), Entropy(20), MRP(15)
                    (p.z_mrp_contrib * 2.66 + p.z_entropy_contrib * 1.5 + p.z_ghost_contrib * 0.6 + p.z_mlofi_contrib * 0.375).min(1.0)
                },
                "Expansive" => { // Trending
                    // MLOFI (50%), Ghost (30%), MRP (10%), Entropy (10%)
                    (p.z_mlofi_contrib * 1.25 + p.z_ghost_contrib * 1.2 + p.z_mrp_contrib * 0.66 + p.z_entropy_contrib * 0.5).min(1.0)
                },
                "Fragmented" => { // Volatile
                    // Ghost (40%), MRP (20%), Entropy (20%), MLOFI (20%)
                    (p.z_ghost_contrib * 1.6 + p.z_mrp_contrib * 1.33 + p.z_entropy_contrib * 1.0 + p.z_mlofi_contrib * 0.5).min(1.0)
                },
                _ => p.hype_composite_z,
            };
            
            let z_final = z_floor + (1.0 - z_floor) * z_calc;
            
            if z_final < effective_ghost_z_threshold {
                self.ticks_skipped_gate += 1;
                // OC tracking for low Z
                let side = if p.mlofi_current > 0.0 { "B" } else { "S" };
                let price = if side == "B" { mid * (1.0 - 0.0005) } else { mid * (1.0 + 0.0005) };
                self.oc_monitor.blocked_quotes.push(BlockedQuote { price, side: side.to_string(), ts });
                self.oc_monitor.total_skips += 1;
                return;
            }

            if p.mlofi_current.abs() < self.config.ofi_min && z_floor == 0.0 {
                self.ticks_skipped_gate += 1;
                // ... (OC tracking already updated in previous tool call, keeping it efficient)
                self.oc_monitor.total_skips += 1;
                return;
            }
        }

        // Quote-Breite: Kalman-gefilterter Adverse-Selection-Wert × Multiplier
        let base_half_spread =
            (filtered_adv_sel * self.config.spread_multiplier).max(self.config.min_half_spread_bps);

        // --- Phase 15 & 16: Profile-Aware & Anti-Paralysis ---
    let mut size_mult = 1.0;
    let mut oracle_bias_bid = 1.0;
    let mut oracle_bias_ask = 1.0;
    let mut profile_spread_mult = 1.0;

    if let Some(p) = profile {
        // --- Phase 23: Convex Scaling Engine ---
        let confidence_boost = (p.confidence_score - 0.5).max(0.0) * self.config.boost_factor;
        let mut final_boost = confidence_boost;

        // House Money Amplification (v2.3.1)
        if self.realized_pnl > 0.0 {
            // "Hausgeld-Strategie": Verstärkter Turbo (1.7x)
            final_boost *= 1.7;
        } else if p.confidence_score > 0.85 {
            // Auch bei leichtem Minus erlauben wir Boost, wenn Confidence überragend ist
            final_boost *= 0.8; 
        } else {
            // Standard-Bremse bei Minus
            final_boost *= 0.5;
        }

        size_mult = (1.0 + final_boost).min(2.5);
        self.current_trade_multiplier = size_mult;

        // 1. MRP Scaling: Hoher MRP (Reversion) -> Engere Spreads
            let mrp_scale = (1.2 - p.mean_reversion_pressure).clamp(0.7, 1.3);
            profile_spread_mult *= mrp_scale;

            // 2. Asymmetric Toxicity: Trend-aware VPIN scaling
            let toxicity_base = p.vpin + p.jump_intensity * 10.0;
            let (mut toxicity_mult_bid, mut toxicity_mult_ask) = if p.mlofi_exp > 0.02 { 
                // Trend UP: Kaufdruck ist "toxisch" für Market Maker
                (1.0 + toxicity_base * 1.5, 1.0 + toxicity_base * 0.5) // Aggressiver Schutz unten, Weniger Weitung oben (Gier)
            } else if p.mlofi_exp < -0.02 {
                // Trend DOWN: Verkaufsdruck ist toxisch
                (1.0 + toxicity_base * 0.5, 1.0 + toxicity_base * 1.5) // Gier unten, Schutz oben
            } else {
                // Neutral: Symmetrischer Schutz
                let sym_mult = 1.0 + toxicity_base;
                (sym_mult, sym_mult)
            };

            if p.entropy_z > 0.5 {
                let entropy_impact = 1.0 + (p.entropy_z - 0.5) * 0.5; // max 1.25 bei z=1.0
                toxicity_mult_bid *= entropy_impact;
                toxicity_mult_ask *= entropy_impact;
            }
            
            // Apply to overall profile mult (split later)
            // profile_spread_mult will be used as a base, we'll override it with side-specific toxicity

            // 3. MEE Dynamic Size & Leverage Safety Belt
            // Base leverage boost from confidence
            // let leverage_boost = 1.0 + confidence_boost * 2.0; // max 1.7x boost
            // let effective_leverage = (1.0 - p.inventory_risk_score).max(0.1) * leverage_boost;
            
            // size_mult is now set by Phase 23, so we adjust it here
            // size_mult = (p.mee_score / 100.0).clamp(0.1, 1.0) * effective_leverage;
            // if p.mee_score > 85.0 { size_mult *= 1.5; } // Extra boost from user spec

            // 4. Oracle Inventory Bias
            if p.oracle_spread_filtered > 0.5 {
                oracle_bias_bid = 0.8;
                oracle_bias_ask = 1.2;
            } else if p.oracle_spread_filtered < -0.5 {
                oracle_bias_ask = 0.8;
                oracle_bias_bid = 1.2;
            }

            // 5. Side-specific toxicity application
            // This replaces the symmetrical toxicity_mult
            oracle_bias_bid *= toxicity_mult_bid;
            oracle_bias_ask *= toxicity_mult_ask;
        }

        // --- Phase 16: Participation Decay (Liquidity Search) ---
        // Wenn wir lange nichts gefüllt haben, werden wir aggressiver
        let activity_mult = if self.ticks_since_fill > 1000 {
            // Langsame Verengung alle 100 Ticks um 5%
            let decay_steps = (self.ticks_since_fill - 1000) / 100;
            (0.95_f64).powf(decay_steps as f64).max(0.5) // max 50% Rabatt
        } else {
            1.0
        };

        // --- Phase 16: Cumulative Cap (Regularization) & Asymmetry ---
        let mut size_mult_bid = size_mult;
        let mut size_mult_ask = size_mult;
        let mut total_mult_bid = momentum_mult * profile_spread_mult * activity_mult;
        let mut total_mult_ask = momentum_mult * profile_spread_mult * activity_mult;

        if let Some(p) = profile {
            // Asymmetric Pricing & Leverage: Follow the trend (mlofi_exp)
            if p.mlofi_exp > 0.05 { // Trend UP
                total_mult_bid *= 0.8;  // Enger auf der Kaufseite
                size_mult_bid *= 1.3;   // Mehr Volumen beim Mitreiten
                total_mult_ask *= 1.2;  // Weiter auf der Verkaufsseite (Fade)
                size_mult_ask *= 0.8;   // Weniger Volumen gegen den Trend
            } else if p.mlofi_exp < -0.05 { // Trend DOWN
                total_mult_ask *= 0.8;
                size_mult_ask *= 1.3;
                total_mult_bid *= 1.2;
                size_mult_bid *= 0.8;
            }

            // --- Phase 20+: Asymmetric Inventory Sizing (Mean-Reversion-Magnet) ---
            let inv_risk = p.inventory_risk_score;
            let gravity = p.market_gravity_score;
            
            if self.position > 1.0 && inv_risk > 0.6 {
                // Wir sind LONG und das Risiko steigt -> Verkauf forcieren
                // Gedämpft durch Gravity: Wenn Reversion sicher, weniger panisch verkaufen
                let sell_boost = if gravity > 0.9 { 1.2 } else { 1.5 };
                size_mult_ask *= sell_boost;
                size_mult_bid *= 0.5; 
            } else if self.position < -1.0 && inv_risk > 0.6 {
                // Wir sind SHORT -> Kauf forcieren
                let buy_boost = if gravity > 0.9 { 1.2 } else { 1.5 };
                size_mult_bid *= buy_boost;
                size_mult_ask *= 0.5;
            }
        }

        let half_spread_bid = base_half_spread * total_mult_bid.clamp(0.5, 5.0);
        let half_spread_ask = base_half_spread * total_mult_ask.clamp(0.5, 5.0);

        let bid_px = mid * (1.0 - (half_spread_bid * bid_skew * oracle_bias_bid) / 10_000.0);
        let ask_px = mid * (1.0 + (half_spread_ask * ask_skew * oracle_bias_ask) / 10_000.0);

        self.ticks_quoted += 1;
        let current_size_bid = (self.config.sim_size * size_mult_bid).max(0.1);
        let current_size_ask = (self.config.sim_size * size_mult_ask).max(0.1);

     let mut final_bid_sz = current_size_bid;
    let mut final_ask_sz = current_size_ask;

    // Margin Safety Check (90% Cap)
    let buying_power = self.balance * self.config.leverage * 0.9;
    let max_sz = (buying_power / mid).max(0.01);
    
    if final_bid_sz > max_sz {
        // warn!("[Sim] ⚠️ Margin Cap Bid: {:.2} -> {:.2}", final_bid_sz, max_sz); // Commented out to avoid excessive logging
        final_bid_sz = max_sz;
    }
    if final_ask_sz > max_sz {
        // warn!("[Sim] ⚠️ Margin Cap Ask: {:.2} -> {:.2}", final_ask_sz, max_sz); // Commented out to avoid excessive logging
        final_ask_sz = max_sz;
    }

        // Position-Cap
        if self.position < self.config.max_position {
            self.bid_order = Some(VirtualOrder {
                price: bid_px,
                size: final_bid_sz,
            });
        }

        if self.position > -self.config.max_position {
            self.ask_order = Some(VirtualOrder {
                price: ask_px,
                size: final_ask_sz,
            });
        }
    }
}
