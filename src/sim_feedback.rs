use crate::sim_trader::{SimTrader, ParameterDelta};
use std::collections::VecDeque;
use tracing::info;

pub struct FeedbackCollector {
    pnl_history: VecDeque<f64>, // Realized PnL at each heartbeat
    window_size: usize,
    heartbeats_since_last_update: usize,
}

const UPDATE_COOLDOWN_HB: usize = 3; // Mindestens 3 Heartbeats abwarten zwischen Änderungen
const GHOST_HYSTERESIS: f64 = 0.15;

impl FeedbackCollector {
    pub fn new(window_size: usize) -> Self {
        Self {
            pnl_history: VecDeque::with_capacity(window_size),
            window_size,
            heartbeats_since_last_update: 10, // Initial ready
        }
    }

    pub fn evaluate(&mut self, sim: &SimTrader) -> Option<ParameterDelta> {
        // PnL in History schieben
        if self.pnl_history.len() >= self.window_size {
            self.pnl_history.pop_front();
        }
        self.pnl_history.push_back(sim.realized_pnl);
        
        self.heartbeats_since_last_update += 1;

        let mut delta = ParameterDelta::default();
        let mut change_needed = false;

        // Cooldown Check
        if self.heartbeats_since_last_update < UPDATE_COOLDOWN_HB {
            return None;
        }

        // 1. Gate-Ratio Analyse (Ghost-Filter)
        let total_gate_ticks = sim.ticks_quoted + sim.ticks_skipped_gate + sim.ticks_skipped_cap;
        if total_gate_ticks > 100 {
            let gate_ratio = sim.ticks_skipped_gate as f64 / total_gate_ticks as f64;
            
            // Hysteresis Logik
            if gate_ratio > (0.35 + GHOST_HYSTERESIS) {
                // Zu viele Skips -> Threshold hoch
                delta.ghost_z_adj = Some(0.3);
                change_needed = true;
                info!("[Sim-Feedback] Gate-Ratio kritisch hoch ({:.1}%) -> ghost_z_adj +0.3", gate_ratio * 100.0);
            } else if gate_ratio < (0.20 - GHOST_HYSTERESIS) {
                // Zu wenige Skips -> Threshold runter
                delta.ghost_z_adj = Some(-0.3);
                change_needed = true;
                info!("[Sim-Feedback] Gate-Ratio kritisch niedrig ({:.1}%) -> ghost_z_adj -0.3", gate_ratio * 100.0);
            }
        }

        // 2. PnL Trend Analyse (letzte 5 HBs)
        if self.pnl_history.len() >= 5 {
            let first = self.pnl_history.front().unwrap();
            let last = self.pnl_history.back().unwrap();
            let trend = last - first;

            if trend < -1.0 { // Härterer Threshold für Down-Trend
                delta.half_spread_adj = Some(0.1);
                change_needed = true;
                info!("[Sim-Feedback] PnL-Trend negativ ({:+.3}bps) -> half_spread_adj +0.1", trend);
            } else if trend > 1.0 { // Erst bei deutlichem Profit aggressiver
                delta.spread_mult_adj = Some(-0.1);
                change_needed = true;
                info!("[Sim-Feedback] PnL-Trend positiv ({:+.3}bps) -> spread_mult_adj -0.1", trend);
            }
        }

        // 3. Position Usage
        if sim.position.abs() >= sim.config.max_position * 0.95 {
            delta.max_pos_adj = Some(1.0);
            change_needed = true;
            info!("[Sim-Feedback] Position am Limit ({:.1}) -> max_pos_adj +1.0", sim.position);
        }

        if change_needed {
            self.heartbeats_since_last_update = 0;
            Some(delta)
        } else {
            None
        }
    }
}
