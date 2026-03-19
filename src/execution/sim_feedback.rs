// HYPE/src/execution/sim_feedback.rs
//! Cybernetic Feedback Collector — Adaptive Parameter-Anpassung
//!
//! Phase 12: High-Velocity Defense (Echtzeit-Reflexe)
//! Phase 26: Opportunity Cost Monitoring + Confidence Bridge
//! Dual-Frequency Feedback: Responder (1s) + Stabilizer (60s)

use crate::execution::sim_trader::SimTrader;
use std::collections::VecDeque;
use tracing::warn;

// ─── ParameterDelta — MUSS hier definiert sein für `super::sim_feedback::ParameterDelta` ─
#[derive(Debug, Clone, Default)]
pub struct ParameterDelta {
    pub ghost_z_adj: Option<f64>,
    pub half_spread_adj: Option<f64>,
    pub spread_mult_adj: Option<f64>,
    pub max_pos_adj: Option<f64>,
    pub urgency_change: Option<f64>,
    pub position_size_change: Option<f64>,
}

// ─── Konstanten ──────────────────────────────────────────────────────────────
pub const GHOST_Z_MIN: f64 = 0.80;
pub const GHOST_Z_MAX: f64 = 3.00;
pub const GHOST_HYSTERESIS: f64 = 0.15;
pub const UPDATE_COOLDOWN_HB: usize = 3;
pub const ABSOLUTE_MAX_POS: f64 = 10.0;
pub const GATE_RATIO_HIGH_THRESHOLD: f64 = 0.35;
pub const GATE_RATIO_LOW_THRESHOLD: f64 = 0.20;
pub const PNL_TREND_WINDOW: usize = 5;
pub const PNL_TREND_NEGATIVE: f64 = -5.0;
pub const PNL_TREND_POSITIVE: f64 = 5.0;
pub const POSITION_USAGE_THRESHOLD: f64 = 0.95;
pub const POSITION_INCREASE_AMOUNT: f64 = 1.0;
pub const EMERGENCY_PNL_SHOCK: f64 = -50.0;
pub const EMERGENCY_SPREAD_ADJ: f64 = 0.5;
pub const EMERGENCY_GHOST_ADJ: f64 = 0.5;
pub const SPREAD_HARDENING_ADJ: f64 = 0.2;
pub const SPREAD_SOFTENING_ADJ: f64 = -0.1;
pub const GATE_RATIO_ADJ_HIGH: f64 = 0.3;
pub const GATE_RATIO_ADJ_LOW: f64 = -0.3;
pub const MIN_TICKS_FOR_ANALYSIS: u64 = 50;

// ─── FeedbackCollector ───────────────────────────────────────────────────────
pub struct FeedbackCollector {
    pnl_history: VecDeque<f64>,
    window_size: usize,
    heartbeats_since_last_update: usize,
    last_total_ticks: u64,
    last_skipped_gate: u64,
}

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
        self.process_pnl_history(sim.realized_pnl);
        self.heartbeats_since_last_update += 1;

        let mut delta = ParameterDelta::default();
        let mut change_needed = false;

        if self.heartbeats_since_last_update < UPDATE_COOLDOWN_HB {
            self.update_tick_baselines(sim);
            return None;
        }

        if let Some(d) = self.analyze_gate_ratio(sim) {
            delta.ghost_z_adj = d.ghost_z_adj;
            change_needed = true;
        }

        if let Some(d) = self.analyze_pnl_trend() {
            delta.half_spread_adj = d.half_spread_adj;
            delta.spread_mult_adj = d.spread_mult_adj;
            change_needed = true;
        }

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

    pub fn evaluate_emergency(&mut self, sim: &SimTrader) -> Option<ParameterDelta> {
        let mut delta = ParameterDelta::default();
        let mut change_needed = false;

        if self.pnl_history.len() >= 2 {
            let last_pnl = *self.pnl_history.back().unwrap();
            let current_loss = sim.realized_pnl - last_pnl;

            if current_loss < EMERGENCY_PNL_SHOCK {
                delta.half_spread_adj = Some(EMERGENCY_SPREAD_ADJ);
                delta.ghost_z_adj = Some(EMERGENCY_GHOST_ADJ);
                change_needed = true;
                warn!(
                    "⚠️ EMERGENCY RESPONDER: PnL Shock ({:.1}bps)! Hardening limits.",
                    current_loss
                );
            }
        }

        if change_needed {
            Some(delta)
        } else {
            None
        }
    }

    fn process_pnl_history(&mut self, pnl: f64) {
        if self.pnl_history.len() >= self.window_size {
            self.pnl_history.pop_front();
        }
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

        if delta_total > MIN_TICKS_FOR_ANALYSIS {
            let gate_ratio = delta_skipped as f64 / delta_total as f64;

            if gate_ratio > (GATE_RATIO_HIGH_THRESHOLD + GHOST_HYSTERESIS) {
                return Some(ParameterDelta {
                    ghost_z_adj: Some(GATE_RATIO_ADJ_HIGH),
                    ..Default::default()
                });
            } else if gate_ratio < (GATE_RATIO_LOW_THRESHOLD - GHOST_HYSTERESIS) {
                return Some(ParameterDelta {
                    ghost_z_adj: Some(GATE_RATIO_ADJ_LOW),
                    ..Default::default()
                });
            }
        }

        None
    }

    fn analyze_pnl_trend(&self) -> Option<ParameterDelta> {
        if self.pnl_history.len() >= PNL_TREND_WINDOW {
            let trend = self.pnl_history.back().unwrap() - self.pnl_history.front().unwrap();

            if trend < PNL_TREND_NEGATIVE {
                return Some(ParameterDelta {
                    half_spread_adj: Some(SPREAD_HARDENING_ADJ),
                    ..Default::default()
                });
            } else if trend > PNL_TREND_POSITIVE {
                return Some(ParameterDelta {
                    spread_mult_adj: Some(SPREAD_SOFTENING_ADJ),
                    ..Default::default()
                });
            }
        }

        None
    }

    fn analyze_position_usage(&self, sim: &SimTrader) -> Option<ParameterDelta> {
        if sim.position.abs() >= sim.config.max_position * POSITION_USAGE_THRESHOLD {
            if sim.config.max_position < ABSOLUTE_MAX_POS && sim.realized_pnl > 0.0 {
                return Some(ParameterDelta {
                    max_pos_adj: Some(POSITION_INCREASE_AMOUNT),
                    ..Default::default()
                });
            }
        }

        None
    }
}