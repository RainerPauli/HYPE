// HYPE/src/execution/sim_trader.rs
//! SimTrader — Haupt-Engine für virtuelle Order-Simulation
//!
//! Verwendet Typen aus:
//! - sim_state.rs (SimConfig, SimState, SimPersistence)
//! - sim_orders.rs (VirtualOrder, BlockedQuote, VirtualFillMonitor)
//! - sim_feedback.rs (FeedbackCollector, ParameterDelta)
//! - mod.rs (empirische Konstanten)

use super::sim_state::{SimConfig, SimState, GhostDirection};
use super::sim_orders::{VirtualOrder, VirtualFillMonitor};
use super::sim_feedback::ParameterDelta;
use super::{
    TAU_LONG_MS, TAU_SHORT_MS, STOP_LOSS_BPS, OFI_MIN_ENTRY,
    GHOST_Z_THRESHOLD, LEVERAGE, START_CAPITAL_USD, ASIA_OPEN_OFFSET,
};
use tracing::{info, warn};
use serde_json;
use chrono;

// ─── SimTrader Struktur ──────────────────────────────────────────────────────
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
    pub current_trade_multiplier: f64, // Track für Convex Scaling
    pub oc_monitor: VirtualFillMonitor,
    pub last_adj_tick: u64, // Für Loop-Dämpfung (Inertia)
    pub last_oc_blast_ts: u64, // Cooldown für High-OC Blast
    pub last_toxic_event_ts: u64, // Phase 28: Toxicity-Memory-Latch
    pub session_max_realized_pnl: f64, // Phase 28: Equity-Peak
    pub drawdown_locked: bool, // Phase 28: Peak-Trailing Lockdown
    // --- Phase 30: Cybernetic Kickstart v3.0.8/3.0.9 ---
    pub is_slippage_locked: bool,
    pub ghost_z_reset_ticks: u32,
    pub ghost_z_softened_side: Option<String>,
    pub is_probing: bool,
    pub probing_pnl_start: f64,
    pub kickstart_backoff_until: u64,
    pub last_kickstart_ts: u64,
}

impl SimTrader {
    // ─── Konstruktor ─────────────────────────────────────────────────────────
    pub fn new(mut config: SimConfig, state: SimState) -> Self {
        // Sanity-Check: Tau/Stop-Loss dürfen niemals 0 sein (verhindert 0ms-Paralyse)
        if config.tau_ms_long == 0 { config.tau_ms_long = TAU_LONG_MS; }
        if config.tau_ms_short == 0 { config.tau_ms_short = TAU_SHORT_MS; }
        if config.per_trade_stop_bps <= 0.0 { config.per_trade_stop_bps = STOP_LOSS_BPS; }
        config.ghost_z_threshold = config.ghost_z_threshold.max(GHOST_Z_THRESHOLD);
        
        Self {
            config,
            position: state.position,
            entry_mid: state.entry_mid,
            entry_ts: state.entry_ts,
            balance: state.balance,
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
            last_oc_blast_ts: 0,
            last_toxic_event_ts: state.last_toxic_event_ts,
            session_max_realized_pnl: state.session_max_realized_pnl,
            drawdown_locked: state.drawdown_locked,
            is_slippage_locked: state.is_slippage_locked,
            ghost_z_reset_ticks: state.ghost_z_reset_ticks,
            ghost_z_softened_side: None,
            is_probing: state.is_probing,
            probing_pnl_start: state.realized_pnl,
            kickstart_backoff_until: 0,
            last_kickstart_ts: 0,
        }
    }

    // ─── State-Export für Persistenz ─────────────────────────────────────────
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
            tick_count,
            virtual_stop_avoidance_count: self.virtual_stop_avoidance_count,
            avoided_loss_sum: self.avoided_loss_sum,
            tp_damping_count: self.tp_damping_count,
            tp_extra_alpha_bps: self.tp_extra_alpha_bps,
            cumulative_max_unrealized: self.cumulative_max_unrealized,
            total_time_saved_ms: self.total_time_saved_ms,
            last_toxic_event_ts: self.last_toxic_event_ts,
            session_max_realized_pnl: self.session_max_realized_pnl,
            drawdown_locked: self.drawdown_locked,
            is_slippage_locked: self.is_slippage_locked,
            ghost_z_reset_ticks: self.ghost_z_reset_ticks,
            is_probing: self.is_probing,
        }
    }
 
    // --- Phase 29: Market-Pulse Catalyst (v3.0.7) ---
    pub fn handle_recovery(&mut self, profile: Option<&crate::config::static_config::HypeProfile>) {
        if !self.drawdown_locked { return; }
        
        if let Some(p) = profile {
            let oc_ratio = self.oc_monitor.oc_ratio();
            
            // "Luft ist da": Niedrige OC UND Marktstabilität (Stationarity)
            let air_is_there = oc_ratio < 0.05 && p.stationary_score > 0.80;
            
            if air_is_there {
                info!("🔄 MARKET-PULSE RECOVERY: Luft erkannt (OC={:.2}, Stationarität={:.2}). Reset Watermark.", 
                      oc_ratio, p.stationary_score);
                self.drawdown_locked = false;
                // session_max_realized_pnl wird nun kontinuierlich in on_tick aktualisiert (v3.1.0 Omni-Peak)
                
                // Sondierung basierend auf Güte der Luft
                if p.stationary_score < 0.90 {
                    self.is_probing = true;
                    self.probing_pnl_start = self.realized_pnl;
                } else {
                    self.is_probing = false;
                }
            }
        }
    }

    // --- Phase 30: Cybernetic Kickstart (v3.0.8/3.0.9) ---
    pub fn force_pulse_entry(&mut self, profile: Option<&crate::config::static_config::HypeProfile>, ts: u64) {
        // Kickstart-Bedingung: OC > 0.90, langanhaltender Stillstand (> 300 Ticks) UND kein Backoff aktiv
        if self.oc_monitor.oc_ratio() > 0.90 && self.ticks_since_fill > 300 && ts >= self.kickstart_backoff_until {
            let ghost_dir = if let Some(p) = profile { &p.ghost_direction } else { "neutral" };
            
            info!("🌀 TOTAL-PULSE KICKSTART (v3.0.9): OC={:.2}. Asymmetrische Sondierung (Ghost-Dir: {}).", 
                  self.oc_monitor.oc_ratio(), ghost_dir);
            
            self.ticks_since_fill = 0; 
            self.last_kickstart_ts = ts;
            self.oc_monitor.hard_reset(); // Memory-Flush v3.0.9
            
            // Asymmetrisches Softening (nur passive Seite)
            if ghost_dir == "long" {
                self.ghost_z_softened_side = Some("ask".into());
            } else if ghost_dir == "short" {
                self.ghost_z_softened_side = Some("bid".into());
            } else {
                self.ghost_z_softened_side = Some("both".into());
            }
            
            // Aggressive Softening: Ghost-Z um 10% senken (Jagd-Einheit v3.0.9)
            self.config.ghost_z_threshold *= 0.90;
            // Spreads verengern um 0.5 bps (beidseitig) mit Sicherheits-Floor
            self.config.min_half_spread_bps = (self.config.min_half_spread_bps - 0.25).max(0.1);
        }
    }

    // ─── Telemetry-Export (Phase 28 / v3.0.3) ────────────────────────────────
    pub fn save_telemetry(&self, mid: f64) {
        let history_js = "data/sim_history.js";
        let history_json = "data/sim_history.json";

        let entry = serde_json::json!({
            "timestamp": chrono::Utc::now().timestamp(),
            "realized_pnl": self.realized_pnl,
            "unrealized_pnl": self.unrealized_pnl,
            "position": self.position,
            "fills": self.total_fills,
            "gate_ratio": self.oc_monitor.oc_ratio(),
            "mark_px": mid,
            "drawdown": if self.session_max_realized_pnl > -900.0 { self.session_max_realized_pnl - self.realized_pnl } else { 0.0 },
            "is_locked": self.drawdown_locked
        });

        // Simpler Append-Mechanismus für .json
        if let Ok(content) = std::fs::read_to_string(history_json) {
            if let Ok(mut list) = serde_json::from_str::<Vec<serde_json::Value>>(&content) {
                list.push(entry.clone());
                if list.len() > 1000 { list.remove(0); } // Rolling Window
                if let Ok(json) = serde_json::to_string(&list) {
                    let _ = std::fs::write(history_json, &json);
                    let _ = std::fs::write(history_js, format!("window.SIM_HISTORY = {};", json));
                }
            }
        } else {
            // Neue Datei anlegen
            let list = vec![entry];
            if let Ok(json) = serde_json::to_string(&list) {
                let _ = std::fs::write(history_json, &json);
                let _ = std::fs::write(history_js, format!("window.SIM_HISTORY = {};", json));
            }
        }
    }

    // ─── Haupteinsprung: on_tick (einmal pro L2-Tick) ────────────────────────
    pub fn on_tick(
        &mut self,
        mid: f64,
        spread_bps: f64,
        filtered_adv_sel: f64,
        sim_ghost_dir: GhostDirection,
        trade_prices: &[(f64, String)],
        ts: u64,
        slope: f64,
        profile: Option<&crate::config::static_config::HypeProfile>,
    ) {
        // 1. Fill-Check gegen bestehende virtuelle Orders
        self.check_fills(mid, trade_prices, ts);
        
        // 1.b Opportunity Cost Monitor (OC-Tracking)
        self.oc_monitor.check_fills(trade_prices, ts);
        
        // 2. Unrealized PnL aktualisieren
        self.update_unrealized(mid);
        
        // 2.2 Exit-Prüfungen (nur bei offener Position)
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

        // Telemetry Update (Phase 9/23/28)
        if self.ticks_quoted % 10 == 0 {
            self.save_telemetry(mid);
        }

        // 2.3 Omni-Peak Update & Drawdown-Lock (v3.1.0)
        let current_equity_pnl = self.realized_pnl + self.unrealized_pnl;
        if current_equity_pnl > self.session_max_realized_pnl {
            self.session_max_realized_pnl = current_equity_pnl;
        }

        if !self.drawdown_locked && self.session_max_realized_pnl > -900.0 {
            let drawdown = self.session_max_realized_pnl - current_equity_pnl;
            if drawdown > 15.0 {
                warn!("🚨 DRAWDOWN LOCK: -{:.2} bps vom Peak ({:.2} bps) -> EXIT/LOCK", 
                      drawdown, self.session_max_realized_pnl);
                self.liquidate_position(mid);
                self.drawdown_locked = true;
            }
        }

        // 5. Market-Pulse Catalyst (v3.0.7)
        self.handle_recovery(profile);

        // 4. Cybernetic Kickstart (v3.0.8/3.0.9)
        self.force_pulse_entry(profile, ts);

        // 7. Ghost-Z-Memory Reset (Linear return over 10 ticks)
        if self.ghost_z_reset_ticks > 0 {
            self.ghost_z_reset_ticks -= 1;
            let target_z = 1.50;
            let diff_z = target_z - self.config.ghost_z_threshold;
            if diff_z.abs() > 0.001 {
                self.config.ghost_z_threshold += diff_z / (self.ghost_z_reset_ticks as f64 + 1.0);
            }
        }
    }

    // ─── Parameter-Anpassung durch FeedbackCollector ─────────────────────────
    pub fn apply_delta(&mut self, delta: ParameterDelta) {
        if let Some(adj) = delta.ghost_z_adj {
            self.config.ghost_z_threshold = (self.config.ghost_z_threshold + adj)
                .clamp(GHOST_Z_THRESHOLD, 3.0);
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

    // ─── Sync mit frischem HypeProfile (nach Probe-Lauf) ─────────────────────
    pub fn update_from_profile(&mut self, p: &crate::config::static_config::HypeProfile) {
        // Tau-Werte nur aktualisieren wenn > 1s (verhindert 0ms-Paralyse)
        if p.tau_long_ms >= 1000 && self.config.tau_ms_long != p.tau_long_ms {
            info!("[Sim] Tau-Long Sync: {}ms → {}ms", self.config.tau_ms_long, p.tau_long_ms);
            self.config.tau_ms_long = p.tau_long_ms;
        }
        if p.tau_short_ms >= 1000 && self.config.tau_ms_short != p.tau_short_ms {
            info!("[Sim] Tau-Short Sync: {}ms → {}ms", self.config.tau_ms_short, p.tau_short_ms);
            self.config.tau_ms_short = p.tau_short_ms;
        }
    }

    // ─── Nuclear Reset (für Debug/Recovery) ──────────────────────────────────
    pub fn reset_all(&mut self) {
        info!("[Sim] ♻️ Nuclear Reset: PnL, Position, Fills gelöscht");
        self.realized_pnl = 0.0;
        self.unrealized_pnl = 0.0;
        self.balance = START_CAPITAL_USD;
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

    // ─── Log-Summary (alle 500 Ticks) ────────────────────────────────────────
    pub fn log_summary(&self) {
        info!(
            "[Sim] pos={:.2} | bal={:.1}USD real={:+.3}bps unreal={:+.3}bps | fills={} (B:{} A:{}) | OC={:.2}",
            self.position, self.balance, self.realized_pnl, self.unrealized_pnl,
            self.total_fills, self.fills_bid, self.fills_ask, self.oc_monitor.oc_ratio(),
        );
        if self.virtual_stop_avoidance_count > 0 {
            info!("[Sim] 🛡️ Gravity-Stop: avoided={} loss_saved={:.2}bps",
                  self.virtual_stop_avoidance_count, self.avoided_loss_sum);
        }
        if self.tp_damping_count > 0 {
            let efficiency = if self.cumulative_max_unrealized > 0.0 {
                self.realized_pnl / self.cumulative_max_unrealized * 100.0
            } else { 0.0 };
            info!("[Sim] 🎯 TP-Damping: count={} alpha={:.2}bps time_saved={}ms | eff={:.1}%",
                  self.tp_damping_count, self.tp_extra_alpha_bps,
                  self.total_time_saved_ms, efficiency);
        }
        // Fill-Imbalance Warnung (Adverse Selection Monitor)
        let total = self.fills_bid + self.fills_ask;
        if total >= 20 {
            let imbalance = (self.fills_bid as i64 - self.fills_ask as i64).abs() as f64 / total as f64;
            if imbalance > 0.15 {
                warn!("⚠️ Fill-Imbalance: {:.1}% (B:{} A:{}) - Toxic Flow Risk!", 
                      imbalance * 100.0, self.fills_bid, self.fills_ask);
            }
        }
    }

    // ─── Private: Exit-Logik (Phase 18/20/22) ────────────────────────────────
    fn check_empirical_exits(
        &mut self, 
        mid: f64, 
        ts: u64, 
        profile: Option<&crate::config::static_config::HypeProfile>
    ) {
        if self.position == 0.0 { return; }
        
        let base_stop = self.config.per_trade_stop_bps;
        let mut dynamic_stop = base_stop;
        
        // --- Phase 20: Adaptive Cyber-Stop (Gravity-Stop) ---
        if let Some(p) = profile {
            let is_underwater = if self.position > 0.0 { mid < self.entry_mid } else { mid > self.entry_mid };
            let mut adaptive_buffer = 0.0;
            
            if is_underwater {
                // Gravity-Damping: bis zu 75% Weitung bei hoher Gravity
                let gravity_damping = base_stop * (p.market_gravity_score * 0.75);
                // Volatility-Adaptive Stretch
                let vola_stretch = base_stop * (p.vpin * 0.5 + p.spread_volatility * 50.0);
                adaptive_buffer = gravity_damping + vola_stretch;
                
                // --- Phase 23: Sensitive Exit für große Positionen ---
                if self.current_trade_multiplier > 1.5 {
                    adaptive_buffer *= 0.5; // Puffer dämpfen bei großen Bets
                }
                
                // Ghost-Override (Veto): Trend gegen uns → Puffer sofort terminieren
                let ghost_veto = match p.ghost_direction.as_str() {
                    "Bid" => self.position > 0.0,
                    "Ask" => self.position < 0.0,
                    _ => false,
                };
                if ghost_veto && p.ghost_z > 2.0 {
                    adaptive_buffer = 0.0;
                }
            }
            
            // Exponential Time-Decay: Je länger wir hoffen, desto enger wird der Stop
            if self.entry_ts > 0 {
                let duration_ms = ts.saturating_sub(self.entry_ts);
                let tau_limit = if self.position > 0.0 { p.tau_long_ms } else { p.tau_short_ms };
                let tau_eff = tau_limit.max(60_000) as f64; // min 60s für Decay-Scale
                let decay_factor = (-(duration_ms as f64) / tau_eff).exp();
                dynamic_stop = base_stop + (adaptive_buffer * decay_factor);
            }
        }
        
        // Sicherheits-Schranke (Hard-Cap)
        let hard_cap = self.config.per_trade_stop_hard_cap_bps;
        dynamic_stop = dynamic_stop.min(hard_cap);
        
        // --- Phase 22: Risk-Free-Profit Trailing (Break-Even Shield) ---
        if self.unrealized_pnl > 3.0 {
            // Stop auf Entry + 0.5 bps hochziehen
            dynamic_stop = -0.5; // Trigger bei unrealized < 0.5 bps
        }
        
        // Execution Check
        if self.unrealized_pnl < -dynamic_stop {
            info!("[Sim] 🛑 Stop-Loss: {:.2} bps < -{:.2} bps | base={:.2}",
                  self.unrealized_pnl, dynamic_stop, base_stop);
            self.liquidate_position(mid);
            return;
        }
        
        // Audit: Tracking der Stop-Loss-Vermeidung
        if self.unrealized_pnl < -base_stop {
            self.virtual_stop_avoidance_count += 1;
            self.avoided_loss_sum += self.unrealized_pnl.abs() - base_stop;
        }
        
        // Klassischer Tau-Exit
        if self.entry_ts == 0 { return; }
        let duration_ms = ts.saturating_sub(self.entry_ts);
        let tau_limit = if self.position > 0.0 { 
            self.config.tau_ms_long 
        } else { 
            self.config.tau_ms_short 
        };
        let effective_tau = tau_limit.max(1000);
        if duration_ms >= effective_tau {
            info!("[Sim] ⏳ Tau-Exit: {}ms >= {}ms (pos={:.2})", 
                  duration_ms, effective_tau, self.position);
            self.liquidate_position(mid);
        }
    }

    // ─── Private: Dynamic Take-Profit (Phase 22) ─────────────────────────────
    fn check_dynamic_tp(
        &mut self, 
        mid: f64, 
        ts: u64, 
        profile: Option<&crate::config::static_config::HypeProfile>
    ) {
        if self.position == 0.0 { return; }
        
        if let Some(p) = profile {
            let mut effective_tp = self.config.tp_threshold_bps;
            
            // --- Phase 23: Hard-Exit für große Positionen ---
            if self.current_trade_multiplier > 1.5 {
                effective_tp = 1.0; // Sofort sichern bei 1.0 bps
            }
            
            if self.unrealized_pnl > effective_tp {
                // 1. Momentum-Sättigungs-Weiche
                let gravity_fade = p.market_gravity_score < self.config.tp_gravity_threshold 
                    && p.mlofi_exp.abs() < 0.10;
                // 2. OFI-Veto (Trend-Umkehr)
                let ofi_reversal = if self.position > 0.0 { 
                    p.mlofi_exp < -0.05 
                } else { 
                    p.mlofi_exp > 0.05 
                };
                
                if gravity_fade || ofi_reversal {
                    let reason = if ofi_reversal { "OFI-Reversal" } else { "Gravity-Fade" };
                    self.tp_damping_count += 1;
                    
                    // Tracking: Zeit-Delta & Alpha
                    let duration_ms = ts.saturating_sub(self.entry_ts);
                    let tau_limit = if self.position > 0.0 { 
                        self.config.tau_ms_long 
                    } else { 
                        self.config.tau_ms_short 
                    };
                    if tau_limit > duration_ms {
                        self.total_time_saved_ms += tau_limit - duration_ms;
                    }
                    self.tp_extra_alpha_bps += self.unrealized_pnl;
                    
                    info!("[Sim] 🎯 TP-Damping ({}) | pnl={:.2}bps", reason, self.unrealized_pnl);
                    self.liquidate_position(mid);
                }
            }
        }
    }

    // ─── Private: Liquidierung ───────────────────────────────────────────────
    fn liquidate_position(&mut self, _mid: f64) {
        // Einfache Liquidierung zum Mid-Preis (konservativ, simuliert Taker-Exit)
        self.realized_pnl += self.unrealized_pnl;
        
        // Cumulative max profit update
        self.cumulative_max_unrealized += self.trade_max_unrealized;
        
        // Balance Update (PnL ist in bps)
        let pnl_factor = self.unrealized_pnl / 10_000.0;
        self.balance *= 1.0 + pnl_factor;
        
        // Reset Trade-State
        self.trade_max_unrealized = 0.0;
        self.current_trade_multiplier = 1.0;
        self.position = 0.0;
        self.entry_mid = 0.0;
        self.entry_ts = 0;
        self.unrealized_pnl = 0.0;
    }

    // ─── Private: Fill-Handling ──────────────────────────────────────────────
    fn check_fills(&mut self, mid: f64, trade_prices: &[(f64, String)], ts: u64) {
        for (trade_px, side) in trade_prices {
            // Bid-Fill: Taker verkauft (side="S"), Preis trifft unsere Bid-Order
            if let Some(ref bid) = self.bid_order.clone() {
                if side == "S" && *trade_px <= bid.price {
                    self.apply_bid_fill(mid, bid.size, ts);
                    self.bid_order = None;
                }
            }
            // Ask-Fill: Taker kauft (side="B"), Preis trifft unsere Ask-Order
            if let Some(ref ask) = self.ask_order.clone() {
                if side == "B" && *trade_px >= ask.price {
                    self.apply_ask_fill(mid, ask.size, ts);
                    self.ask_order = None;
                }
            }
        }
    }

    fn apply_bid_fill(&mut self, mid: f64, size: f64, ts: u64) {
        self.fills_bid += 1;
        self.total_fills += 1;
        self.ticks_since_fill = 0; 
        
        let exec_px = mid; // In SimTrader ohne Slippage-Modell ist mid der Exec-Preis (VWAP)
        
        if self.position < 0.0 {
            // Short wird reduziert/geschlossen → realized PnL
            let closing_size = size.min(self.position.abs());
            if self.entry_mid > 0.0 {
                let trade_pnl_bps = (self.entry_mid - exec_px) / self.entry_mid * 10_000.0 * (closing_size / size);
                self.realized_pnl += trade_pnl_bps;
                
                // Balance Update: Absolute USD-Verrechnung für maximale Präzision
                let pnl_usd = (self.entry_mid - exec_px) * closing_size;
                self.balance += pnl_usd;
                
                // Success-Lockout Check (v3.0.9)
                let pnl_bps = (pnl_usd / self.balance) * 10_000.0;
                if ts.saturating_sub(self.last_kickstart_ts) < 10_000 {
                    if pnl_bps < -2.0 {
                        warn!("⚠️ KICKSTART FAILURE: Loss {:.2} bps within 10s. Backoff for 10 min.", pnl_bps);
                        self.kickstart_backoff_until = ts + 600_000;
                    } else {
                        info!("✅ KICKSTART SUCCESS: Pulse trade confirmed.");
                    }
                }
            }
             // Ghost-Z Reset Trigger & Memory Flush (v3.0.9)
            self.oc_monitor.hard_reset(); 
            if self.ghost_z_softened_side.is_some() {
                self.ghost_z_softened_side = None;
                self.ghost_z_reset_ticks = 11; // 10 Ticks lineare Rückkehr
            }
            self.position += size;
            if self.position >= 0.0 {
                self.entry_mid = if self.position > 0.0 { exec_px } else { 0.0 };
                if self.position == 0.0 { self.entry_ts = 0; }
            }
        } else {
            // Long aufbauen/erweitern → VWAP Entry-Update
            let prev_size = self.position;
            let new_size = prev_size + size;
            if prev_size == 0.0 {
                self.entry_mid = exec_px;
                self.entry_ts = ts;
            } else {
                self.entry_mid = (self.entry_mid * prev_size + exec_px * size) / new_size;
            }
            self.position = new_size;
        }
    }

    fn apply_ask_fill(&mut self, mid: f64, size: f64, ts: u64) {
        self.fills_ask += 1;
        self.total_fills += 1;
        self.ticks_since_fill = 0;
        
        let exec_px = mid;

        if self.position > 0.0 {
            // Long wird reduziert/geschlossen → realized PnL
            let closing_size = size.min(self.position);
            if self.entry_mid > 0.0 {
                let trade_pnl_bps = (exec_px - self.entry_mid) / self.entry_mid * 10_000.0 * (closing_size / size);
                self.realized_pnl += trade_pnl_bps;

                // Balance Update: Absolute USD-Verrechnung
                let pnl_usd = (exec_px - self.entry_mid) * closing_size;
                self.balance += pnl_usd;

                // Success-Lockout Check (v3.0.9)
                let pnl_bps = (pnl_usd / self.balance) * 10_000.0;
                if ts.saturating_sub(self.last_kickstart_ts) < 10_000 {
                    if pnl_bps < -2.0 {
                        warn!("⚠️ KICKSTART FAILURE: Loss {:.2} bps within 10s. Backoff for 10 min.", pnl_bps);
                        self.kickstart_backoff_until = ts + 600_000;
                    } else {
                        info!("✅ KICKSTART SUCCESS: Pulse trade confirmed.");
                    }
                }
            }
             // Ghost-Z Reset Trigger & Memory Flush (v3.0.9)
            self.oc_monitor.hard_reset();
            if self.ghost_z_softened_side.is_some() {
                self.ghost_z_softened_side = None;
                self.ghost_z_reset_ticks = 11;
            }
            self.position -= size;
            if self.position <= 0.0 {
                self.entry_mid = if self.position < 0.0 { exec_px } else { 0.0 };
                if self.position == 0.0 { self.entry_ts = 0; }
            }
        } else {
            // Short aufbauen/erweitern → VWAP Entry-Update
            let prev_size = self.position.abs();
            let new_size = prev_size + size;
            if prev_size == 0.0 {
                self.entry_mid = exec_px;
                self.entry_ts = ts;
            } else {
                self.entry_mid = (self.entry_mid * prev_size + exec_px * size) / new_size;
            }
            self.position -= size;
        }
    }

    // ─── Private: Unrealized PnL ─────────────────────────────────────────────
    fn update_unrealized(&mut self, mid: f64) {
        if self.position == 0.0 || self.entry_mid == 0.0 {
            self.unrealized_pnl = 0.0;
            return;
        }
        let direction = self.position.signum();
        self.unrealized_pnl = (mid - self.entry_mid) / self.entry_mid * 10_000.0 * direction;
        
        // Trade-spezifisches Max tracken (für Efficiency-Metrik)
        if self.unrealized_pnl > self.trade_max_unrealized {
            self.trade_max_unrealized = self.unrealized_pnl;
        }
    }

    // ─── Private: Order-Refresh mit allen Gates (Phase 12/18/23/24) ──────────
    fn refresh_orders(
        &mut self,
        mid: f64,
        _spread_bps: f64,
        filtered_adv_sel: f64,
        ghost_dir: GhostDirection,
        ts: u64,
        slope: f64,
        profile: Option<&crate::config::static_config::HypeProfile>,
    ) {
        self.bid_order = None;
        self.ask_order = None;
        self.last_quote_ts = ts;
        
        // 0. Confidence Bridge & Z-Floor Logic
        let mut confidence_boost = 0.0;
        let mut z_floor = 0.0;
        if let Some(p) = profile {
            if p.stationary_score > 0.90 { confidence_boost += 0.3; }
            if p.mee_score > 80.0 { confidence_boost += 0.25; }
            if p.stationary_score > 0.95 || p.market_gravity_score > 0.95 {
                z_floor = 0.15; // Hardened floor (H2-Probe validiert)
            }
        }
        let mut effective_ghost_z = (self.config.ghost_z_threshold - confidence_boost).max(0.25);
        
        // --- Phase 24.2: H4 Asia-Open Weighting ---
        if let Some(p) = profile {
            if p.utc_hour == 0 {
                effective_ghost_z = (effective_ghost_z - ASIA_OPEN_OFFSET).max(0.1);
            }
        }
        
        // --- Phase 24.1: OC Feedback Loop (Cybernetic Autonomy) ---
        let total_ticks = self.ticks_quoted + self.ticks_skipped_gate + self.ticks_skipped_cap;
        let oc_ratio = self.oc_monitor.oc_ratio();
        
        // Bunker Mode Trigger (v3.0.5)
        if oc_ratio > 0.85 {
            if ts.saturating_sub(self.last_toxic_event_ts) >= 30_000 {
                info!("[Sim] 🏰 Bunker Mode: OC={:.2} | Throttling to 0.1x (Hysteresis Active)", oc_ratio);
            }
            self.last_toxic_event_ts = ts; 
        }

        if total_ticks.saturating_sub(self.last_adj_tick) >= 1000 {
            if oc_ratio > 0.60 {
                let old = self.config.ghost_z_threshold;
                self.config.ghost_z_threshold = (old - 0.05).max(0.1);
                info!("🧠 OC-Feedback: ratio={:.2} -> ghost_z: {:.2} -> {:.2}", 
                      oc_ratio, old, self.config.ghost_z_threshold);
                if oc_ratio > 0.70 {
                    self.config.tau_ms_long = (self.config.tau_ms_long as f64 * 0.9) as u64;
                    self.config.tau_ms_short = (self.config.tau_ms_short as f64 * 0.9) as u64;
                }
            }
            self.last_adj_tick = total_ticks;
        }
        
        // ── Phase 12: Cybernetic Acceleration ──
        // 1. Momentum Scaling: Spread bei steilen Kurven exponentiell weiten
        let slope_impact = (slope.abs() / mid * 10_000.0).powf(1.5);
        let momentum_mult = 1.0 + slope_impact.min(5.0); // max 6x Spread
        
        // 2. Inventory Skew: Zieht gefährdete Seite weg
        let pos_ratio = self.position / self.config.max_position;
        let bid_skew = if pos_ratio > 0.0 { (1.0 + pos_ratio).powi(2) } else { 1.0 };
        let ask_skew = if pos_ratio < 0.0 { (1.0 + pos_ratio.abs()).powi(2) } else { 1.0 };
        
        // Gate 0: Hard Cap on Adverse Selection (Priority 1)
        if filtered_adv_sel > self.config.adv_sel_hard_cap || self.drawdown_locked {
            self.ticks_skipped_cap += 1;
            return;
        }

        // Gate 0.1: Toxicity Latch (Memory for Danger)
        if ts.saturating_sub(self.last_toxic_event_ts) < 60_000 {
            // Wir bleiben im Defense Mode (kein/minimaler Boost)
        }
        
        // Gate 1: Ghost-Direction-Filter
        if ghost_dir != GhostDirection::Neutral {
            if z_floor == 0.0 {
                self.ticks_skipped_gate += 1;
                let side = if ghost_dir == GhostDirection::Bid { "B" } else { "S" };
                let price = if side == "B" { mid * 0.9995 } else { mid * 1.0005 };
                self.oc_monitor.add_blocked(price, side.to_string(), ts);
                return;
            }
        }
        
        // --- Phase 18: Alliance Entry Guards ---
        if let Some(p) = profile {
            // Regime-Specific Weighting für Composite Z
            let z_calc = match p.regime_label.as_str() {
                "Oscillatory" => {
                    // MRP(40%), Entropy(30%), Ghost(15%), MLOFI(15%)
                    (p.z_mrp_contrib * 2.66 + p.z_entropy_contrib * 1.5 
                     + p.z_ghost_contrib * 0.6 + p.z_mlofi_contrib * 0.375).min(1.0)
                },
                "Expansive" => {
                    // MLOFI(50%), Ghost(30%), MRP(10%), Entropy(10%)
                    (p.z_mlofi_contrib * 1.25 + p.z_ghost_contrib * 1.2 
                     + p.z_mrp_contrib * 0.66 + p.z_entropy_contrib * 0.5).min(1.0)
                },
                "Fragmented" => {
                    // Ghost(40%), MRP(20%), Entropy(20%), MLOFI(20%)
                    (p.z_ghost_contrib * 1.6 + p.z_mrp_contrib * 1.33 
                     + p.z_entropy_contrib * 1.0 + p.z_mlofi_contrib * 0.5).min(1.0)
                },
                _ => p.hype_composite_z,
            };
            let z_final = z_floor + (1.0 - z_floor) * z_calc;
            
            // --- Phase 30: Cybernetic Kickstart (v3.0.8 Asymmetric) ---
            let side = if p.mlofi_current > 0.0 { "B" } else { "S" };
            
            if let Some(soft_side) = &self.ghost_z_softened_side {
                let is_soft = match soft_side.as_str() {
                    "bid" => side == "B",
                    "ask" => side == "S",
                    "both" => true,
                    _ => false,
                };
                if !is_soft {
                    // Nicht-softe Seite behält den originalen Widerstand (Kompensation der 5% Senkung)
                    effective_ghost_z /= 0.95;
                }
            }

            if z_final < effective_ghost_z {
                self.ticks_skipped_gate += 1;
                let price = if side == "B" { mid * 0.9995 } else { mid * 1.0005 };
                self.oc_monitor.add_blocked(price, side.to_string(), ts);
                return;
            }
            if p.mlofi_current.abs() < OFI_MIN_ENTRY && z_floor == 0.0 {
                self.ticks_skipped_gate += 1;
                self.oc_monitor.total_skips += 1;
                return;
            }
        }
        
        // Quote-Breite: Kalman-gefilterter Adverse-Selection × Multiplier
        let base_half_spread = (filtered_adv_sel * self.config.spread_multiplier)
            .max(self.config.min_half_spread_bps);
        
        // --- Phase 15 & 16: Profile-Aware & Anti-Paralysis ---
        let mut size_mult = 1.0;
        let mut oracle_bias_bid = 1.0;
        let mut oracle_bias_ask = 1.0;
        let mut profile_spread_mult = 1.0;
        
        if let Some(p) = profile {
            // --- Phase 29: Market-Pulse Sizing (v3.0.7) ---
            let mut fuel = (p.confidence_score - 0.5).max(0.0) * self.config.boost_factor;
            
            // Toxicity Latch / Bunker Mode
            if ts.saturating_sub(self.last_toxic_event_ts) < 60_000 {
                fuel *= 0.1; // Hard throttle (ahrimal-sicher)
                if self.ticks_quoted % 1000 == 0 {
                    info!("[Sim] 🛡️ Bunker-Mode Active (Toxicity Memory Latch)");
                }
            } else if self.is_probing {
                fuel *= 0.5; // Sondierungs-Modus
                if (self.realized_pnl - self.probing_pnl_start) >= 5.0 {
                    self.is_probing = false;
                    info!("🚀 PROBING COMPLETE: +5 bps gesichert. Volle Kraft voraus.");
                }
            } else if self.realized_pnl > 0.0 {
                fuel *= 1.7; // House Money Turbo
            } else if p.confidence_score > 0.85 {
                fuel *= 0.8; // High confidence precision
            } else {
                fuel *= 0.5; // Standby
            }

            size_mult = (1.0 + fuel).min(2.5);
            self.current_trade_multiplier = size_mult;

            // --- Phase 28: Protect-Mode & Slippage-Gate (v3.0.8 Hysteresis) ---
            if self.realized_pnl > 100.0 {
                let est_slippage = (p.spread_volatility * 100.0) + (filtered_adv_sel * 0.5);
                
                if est_slippage > 2.0 {
                    self.is_slippage_locked = true;
                    if self.ticks_quoted % 1000 == 0 {
                        warn!("[Sim] 🛡️ Slippage Gate: {:.2} bps > 2.0 bps | LOCKED", est_slippage);
                    }
                } else if est_slippage < 1.5 {
                    self.is_slippage_locked = false;
                }

                if self.is_slippage_locked {
                    return; // Quoting ausgesetzt
                }
            }
            
            // 1. MRP Scaling: Hoher MRP → engere Spreads
            let mrp_scale = (1.2 - p.mean_reversion_pressure).clamp(0.7, 1.3);
            profile_spread_mult *= mrp_scale;
            
            // 2. Asymmetric Toxicity: Trend-aware VPIN scaling
            let toxicity_base = p.vpin + p.jump_intensity * 10.0;
            let (mut tox_bid, mut tox_ask) = if p.mlofi_exp > 0.02 {
                // Trend UP: Kaufdruck toxisch für MM
                (1.0 + toxicity_base * 1.5, 1.0 + toxicity_base * 0.5)
            } else if p.mlofi_exp < -0.02 {
                // Trend DOWN: Verkaufsdruck toxisch
                (1.0 + toxicity_base * 0.5, 1.0 + toxicity_base * 1.5)
            } else {
                let sym = 1.0 + toxicity_base;
                (sym, sym)
            };
            if p.entropy_z > 0.5 {
                let ent_impact = 1.0 + (p.entropy_z - 0.5) * 0.5;
                tox_bid *= ent_impact;
                tox_ask *= ent_impact;
            }
            oracle_bias_bid *= tox_bid;
            oracle_bias_ask *= tox_ask;
            
            // 3. Oracle Inventory Bias
            if p.oracle_spread_filtered > 0.5 {
                oracle_bias_bid = 0.8; oracle_bias_ask = 1.2;
            } else if p.oracle_spread_filtered < -0.5 {
                oracle_bias_ask = 0.8; oracle_bias_bid = 1.2;
            }
        }
        
        // --- Phase 16: Participation Decay (Liquidity Search) ---
        let activity_mult = if self.ticks_since_fill > 1000 {
            let decay_steps = (self.ticks_since_fill - 1000) / 100;
            (0.95_f64).powf(decay_steps as f64).max(0.5)
        } else { 1.0 };
        
        // --- Phase 16: Asymmetry & Inventory Sizing ---
        let (mut size_bid, mut size_ask) = (size_mult, size_mult);
        let (mut mult_bid, mut mult_ask) = 
            (momentum_mult * profile_spread_mult * activity_mult,
             momentum_mult * profile_spread_mult * activity_mult);
        
        if let Some(p) = profile {
            // Asymmetric Pricing: Follow the trend (mlofi_exp)
            if p.mlofi_exp > 0.05 {
                mult_bid *= 0.8; size_bid *= 1.3;   // Enger/größer mit Trend
                mult_ask *= 1.2; size_ask *= 0.8;    // Weiter/kleiner gegen Trend
            } else if p.mlofi_exp < -0.05 {
                mult_ask *= 0.8; size_ask *= 1.3;
                mult_bid *= 1.2; size_bid *= 0.8;
            }
            // Mean-Reversion-Magnet: Forciere Verkäufe bei hohem Long-Risiko
            if self.position > 1.0 && p.inventory_risk_score > 0.6 {
                let sell_boost = if p.market_gravity_score > 0.9 { 1.2 } else { 1.5 };
                size_ask *= sell_boost; size_bid *= 0.5;
            } else if self.position < -1.0 && p.inventory_risk_score > 0.6 {
                let buy_boost = if p.market_gravity_score > 0.9 { 1.2 } else { 1.5 };
                size_bid *= buy_boost; size_ask *= 0.5;
            }
        }
        
        // --- Phase 29: Market-Pulse Catalyst (v3.0.7) ---
        // Pulse-Scan: Verenge Spreads nur, wenn "Puls" da ist (OFI oder VPIN), aber Spreads zu weit sind
        let mut pulse_adj = 0.0;
        if let Some(p) = profile {
            if oc_ratio < 0.01 && (p.mlofi_current.abs() > 0.6 || p.vpin > 0.7) {
                pulse_adj = 0.5; // Verenge Spreads sanft
                if self.ticks_quoted % 1000 == 0 {
                    info!("[Sim] 🌀 Pulse-Scan: Markt-Puls erkannt (OFI/VPIN), verenge Spreads zur Extraktion.");
                }
            }
        }

        // Final Quote-Preise
        let half_bid = (base_half_spread - pulse_adj).max(0.1) * mult_bid.clamp(0.5, 5.0);
        let half_ask = (base_half_spread - pulse_adj).max(0.1) * mult_ask.clamp(0.5, 5.0);
        let bid_px = mid * (1.0 - (half_bid * bid_skew * oracle_bias_bid) / 10_000.0);
        let ask_px = mid * (1.0 + (half_ask * ask_skew * oracle_bias_ask) / 10_000.0);
        
        self.ticks_quoted += 1;
        
        // Size mit Margin Safety (90% Cap) & Session-Protect (v3.0.5)
        let mut final_bid = (self.config.sim_size * size_bid).max(0.1);
        let mut final_ask = (self.config.sim_size * size_ask).max(0.1);

        // Session-Protect: Profite ab 100 bps sichern durch Größenreduktion (-50%)
        if self.realized_pnl > 100.0 {
            final_bid *= 0.5;
            final_ask *= 0.5;
            if self.ticks_quoted % 1000 == 0 {
                info!("[Sim] 🛡️ Session-Protect: realised_pnl={:.1} bps | Size reduced to 50%", self.realized_pnl);
            }
        }

        let buying_power = self.balance * LEVERAGE * 0.9;
        let max_sz = (buying_power / mid).max(0.01);
        if final_bid > max_sz { final_bid = max_sz; }
        if final_ask > max_sz { final_ask = max_sz; }
        
        // Position-Cap
        if self.position < self.config.max_position {
            self.bid_order = Some(VirtualOrder { price: bid_px, size: final_bid });
        }
        if self.position > -self.config.max_position {
            self.ask_order = Some(VirtualOrder { price: ask_px, size: final_ask });
        }
    }
}