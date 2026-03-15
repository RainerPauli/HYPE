use crate::sim_trader::{SimTrader, ParameterDelta};
use std::collections::VecDeque;
use tracing::warn;

pub struct FeedbackCollector {
    pnl_history: VecDeque<f64>, // Realized PnL at each heartbeat
    window_size: usize,
    heartbeats_since_last_update: usize,
    // Cumulative Tracking für exakte Heartbeat-Deltas
    last_total_ticks: u64,
    last_skipped_gate: u64,
}

const UPDATE_COOLDOWN_HB: usize = 3; 
const GHOST_HYSTERESIS: f64 = 0.15;
const ABSOLUTE_MAX_POS: f64 = 10.0;
pub const GHOST_Z_MIN: f64 = 0.80; // H2-Probe: 1.5 effektiv, 0.10 war zu "blind"
pub const GHOST_Z_MAX: f64 = 3.00;

impl FeedbackCollector {
    pub fn new(window_size: usize) -> Self {
        Self {
            pnl_history: VecDeque::with_capacity(window_size),
            window_size,
            heartbeats_since_last_update: 10,
            last_total_ticks: 0,
            last_skipped_gate: 0,
        }
    }

    pub fn evaluate(&mut self, sim: &SimTrader) -> Option<ParameterDelta> {
        // ... (existing 60s logic remains for deep stabilization) ...
        self.process_pnl_history(sim.realized_pnl);
        self.heartbeats_since_last_update += 1;

        let mut delta = ParameterDelta::default();
        let mut change_needed = false;

        // Cooldown Check für Stabilisator (langsam)
        if self.heartbeats_since_last_update < UPDATE_COOLDOWN_HB {
            self.update_tick_baselines(sim);
            return None;
        }

        // 1. Gate-Ratio Analyse (Slow)
        if let Some(d) = self.analyze_gate_ratio(sim) {
            delta.ghost_z_adj = d.ghost_z_adj;
            change_needed = true;
        }

        // 2. PnL Trend Analyse (Slow)
        if let Some(d) = self.analyze_pnl_trend() {
            delta.half_spread_adj = d.half_spread_adj;
            delta.spread_mult_adj = d.spread_mult_adj;
            change_needed = true;
        }

        // 3. Position Usage (Slow)
        if let Some(d) = self.analyze_position_usage(sim) {
            delta.max_pos_adj = d.max_pos_adj;
            change_needed = true;
        }

        if change_needed {
            self.heartbeats_since_last_update = 0;
            Some(delta)
        } else {
            None
        }
    }

    /// Phase 12: Micro-Feedback (Emergency Responder)
    /// Reagiert auf Momentum und plötzliche Adverse Selection innerhalb von 1 Sekunde.
    pub fn evaluate_emergency(&mut self, sim: &SimTrader) -> Option<ParameterDelta> {
        let mut delta = ParameterDelta::default();
        let mut change_needed = false;

        // Emergency 1: PnL Shock
        // Wenn wir innerhalb des Fensters (letzte HBs) massiv verlieren
        if self.pnl_history.len() >= 2 {
            let last_pnl = *self.pnl_history.back().unwrap();
            let current_loss = sim.realized_pnl - last_pnl;
            
            if current_loss < -50.0 { // 50bps Verlust in einer Minute
                // Sofort Defensive erhöhen
                delta.half_spread_adj = Some(0.5);
                delta.ghost_z_adj = Some(0.5);
                change_needed = true;
                warn!("⚠️ EMERGENCY RESPONDER: PnL Shock ({:.1}bps)! Hardening limits.", current_loss);
            }
        }

        if change_needed { Some(delta) } else { None }
    }

    // --- Private Helpers ---

    fn process_pnl_history(&mut self, pnl: f64) {
        if self.pnl_history.len() >= self.window_size { self.pnl_history.pop_front(); }
        self.pnl_history.push_back(pnl);
    }

    fn update_tick_baselines(&mut self, sim: &SimTrader) {
        self.last_total_ticks = sim.ticks_quoted + sim.ticks_skipped_gate + sim.ticks_skipped_cap;
        self.last_skipped_gate = sim.ticks_skipped_gate;
    }

    fn analyze_gate_ratio(&mut self, sim: &SimTrader) -> Option<ParameterDelta> {
        let current_total = sim.ticks_quoted + sim.ticks_skipped_gate + sim.ticks_skipped_cap;
        let current_skipped = sim.ticks_skipped_gate;
        let delta_total = current_total.saturating_sub(self.last_total_ticks);
        let delta_skipped = current_skipped.saturating_sub(self.last_skipped_gate);
        
        self.last_total_ticks = current_total;
        self.last_skipped_gate = current_skipped;

        if delta_total > 50 {
            let gate_ratio = delta_skipped as f64 / delta_total as f64;
            if gate_ratio > (0.35 + GHOST_HYSTERESIS) {
                return Some(ParameterDelta { ghost_z_adj: Some(0.3), ..Default::default() });
            } else if gate_ratio < (0.20 - GHOST_HYSTERESIS) {
                return Some(ParameterDelta { ghost_z_adj: Some(-0.3), ..Default::default() });
            }
        }
        None
    }

    fn analyze_pnl_trend(&self) -> Option<ParameterDelta> {
        if self.pnl_history.len() >= 5 {
            let trend = self.pnl_history.back().unwrap() - self.pnl_history.front().unwrap();
            if trend < -5.0 { 
                return Some(ParameterDelta { half_spread_adj: Some(0.2), ..Default::default() });
            } else if trend > 5.0 { 
                return Some(ParameterDelta { spread_mult_adj: Some(-0.1), ..Default::default() });
            }
        }
        None
    }

    fn analyze_position_usage(&self, sim: &SimTrader) -> Option<ParameterDelta> {
        if sim.position.abs() >= sim.config.max_position * 0.95 {
            if sim.config.max_position < ABSOLUTE_MAX_POS && sim.realized_pnl > 0.0 {
                return Some(ParameterDelta { max_pos_adj: Some(1.0), ..Default::default() });
            }
        }
        None
    }
}
