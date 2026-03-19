// HYPE/src/config/profile_builder.rs
//! Profil-Erstellung — Orchestriert Analyzer → HypeProfile
//! 
//! HYPE-only: Kein Asset-Filter, kein Symbol-Feld in SQL.

use rusqlite::Connection;
use std::collections::VecDeque;
use std::time::{SystemTime, UNIX_EPOCH};
use chrono::{Timelike, TimeZone, Utc};

use super::static_config::{HypeProfile, HypeConstants, MLOFI_WINDOW_MS, MLOFI_DECAY, AVG_TICK_GAP_MS};
use super::live_params::{LiveParams, load_live_params};

pub struct ProfileBuilder {
    pub l2_update_count: u64,
    pub tick_count: u64,
    mlofi_window: VecDeque<(u64, f64)>,
    mlofi_acc: f64,
    last_profile_save: i64,
    runtime_config: LiveParams,
}

pub struct ProfileBuildState {
    pub l2_update_count: u64,
    pub tick_count: u64,
    pub last_profile_save: i64,
}

impl ProfileBuilder {
    pub fn new(probes_dir: &str) -> Self {
        let runtime_config = load_live_params(probes_dir)
            .unwrap_or_else(|_| LiveParams::default());
        
        Self {
            l2_update_count: 0,
            tick_count: 0,
            mlofi_window: VecDeque::with_capacity(100),
            mlofi_acc: 0.0,
            last_profile_save: 0,
            runtime_config,
        }
    }
    
    pub fn from_state(state: ProfileBuildState, probes_dir: &str) -> Self {
        let mut builder = Self::new(probes_dir);
        builder.l2_update_count = state.l2_update_count;
        builder.tick_count = state.tick_count;
        builder.last_profile_save = state.last_profile_save;
        builder
    }
    
    pub fn get_state(&self) -> ProfileBuildState {
        ProfileBuildState {
            l2_update_count: self.l2_update_count,
            tick_count: self.tick_count,
            last_profile_save: self.last_profile_save,
        }
    }
    
    pub fn process_l2(&mut self, _spread_bps: f64, ofi: f64, ts: u64) {
        self.l2_update_count += 1;
        
        // Rolling MLOFI-Window (468ms)
        self.mlofi_window.push_back((ts, ofi));
        while let Some((old_ts, _)) = self.mlofi_window.front() {
            if ts - *old_ts > MLOFI_WINDOW_MS {
                self.mlofi_window.pop_front();
            } else {
                break;
            }
        }
        
        // MLOFI-Exp (Decay=0.1) parallel
        let decay = MLOFI_DECAY;
        self.mlofi_acc = self.mlofi_acc * (1.0 - decay) + ofi * decay;
        self.mlofi_acc = self.mlofi_acc.clamp(-1.0, 1.0);
    }
    
    pub fn process_trade(&mut self, _price: f64, _size: f64, _is_buy: bool) {
        self.tick_count += 1;
    }
    
    pub fn try_generate_profile(
        &self,
        conn: &Connection,
        oracle_spread_filtered: f64,
    ) -> Option<HypeProfile> {
        if self.l2_update_count < 5_000 {
            return None;
        }
        
        // Analyzer laden (HYPE-only, kein Symbol-Filter)
        // l2book_analyzer::run liefert alle Analysen inkl. Regime-Daten (L2Dna)
        let l2_dna = crate::analyzers::l2book_analyzer::run(
            conn,
            None,                    // kein Ctx-Inject (live nur bei main.rs)
            AVG_TICK_GAP_MS,         // empirisch kalibriert: 234ms
            self.mlofi_acc,          // aktueller MLOFI-Exp-Wert als Input
        ).ok()?;
        let trade_dna = crate::analyzers::trades_analyzer::run(conn).ok()?;

        let now_ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis() as i64;
        
        // Composite-Z berechnen
        let ghost_z_norm = (l2_dna.ghost_z / 10.0).clamp(0.0, 1.0);
        let entropy_inv = 1.0 - l2_dna.entropy_z;
        
        let hype_composite_z = (
            0.40 * self.mlofi_acc.abs()
          + 0.25 * ghost_z_norm
          + 0.20 * entropy_inv
          + 0.15 * l2_dna.mean_reversion_pressure
        ).clamp(0.0, 1.0);
        
        // Confidence-Score aus Runtime-Config
        let raw_factors = [
            l2_dna.oscillatory_probability,
            1.0 - oracle_spread_filtered,
            (1.0 - self.mlofi_acc.abs()).max(0.0),
            1.0 - trade_dna.vpin,
            1.0 - l2_dna.informed_trade_pressure.abs(),
        ];
        
        // Confidence-Score: Gleichgewichteter Durchschnitt der 5 Faktoren
        let confidence = {
            let factors = raw_factors;
            let w = [0.2f64; 5];
            factors.iter().zip(w.iter()).map(|(f, w)| f * w).sum::<f64>().clamp(0.0, 1.0)
        };

        let utc_hour = Utc.timestamp_opt(now_ms / 1000, 0)
            .unwrap()
            .hour();
        
        Some(HypeProfile {
            symbol: "HYPE".into(),
            exchange: "Hyperliquid".into(),
            version: "1.0.0".into(),
            last_updated_ms: now_ms,
            l2_rows_used: self.l2_update_count,
            trade_rows_used: self.tick_count,
            // Regime-Felder direkt aus l2_dna (enthält bereits regime_analyzer-Ergebnis)
            stationary_score: l2_dna.stationary_score,
            mean_reversion_pressure: l2_dna.mean_reversion_pressure,
            oscillatory_probability: l2_dna.oscillatory_probability,
            entropy_z: l2_dna.entropy_z,
            vola_relative: l2_dna.vola_relative,
            regime_label: l2_dna.regime_label.clone(),
            is_calibrated: self.l2_update_count > 15_000,
            avg_funding_rate: 0.0,  // Aus Context-Analyzer wenn vorhanden
            funding_skew: 0.0,
            funding_regime: "neutral".into(),
            oi_velocity: 0.0,
            market_gravity_score: 1.0,
            tau_ms: HypeConstants::tau_long(),
            tau_long_ms: HypeConstants::tau_long(),
            tau_short_ms: HypeConstants::tau_short(),
            vol_threshold_exit: 0.0,
            z_score_reversion: 0.5,
            max_spread_mult: 2.5,
            exhaustion_signal: 0.0,
            reversion_delay_ms: 0,
            whale_execution_style: 1.0,
            sweep_velocity: 1.0,
            avg_tick_gap_ms: HypeConstants::tick_gap(),
            battle_zone_density: l2_dna.battle_zone_density,
            usd_to_quantum_impact: l2_dna.usd_to_quantum_impact,
            effective_depth_limit: 1,
            ghost_liquidity_ratio: l2_dna.ghost_liquidity_ratio,
            ghost_direction: l2_dna.ghost_direction.clone(),
            ghost_z: l2_dna.ghost_z,
            jump_intensity: l2_dna.jump_intensity,
            jump_direction_bias: 0.0,
            mlofi_current: self.mlofi_acc,
            mlofi_exp: self.mlofi_acc,
            micro_price_lead: 0.5,
            inventory_risk_score: 0.5,
            imbalance_flip_rate: 0.0,
            informed_trade_pressure: l2_dna.informed_trade_pressure,
            vpin: trade_dna.vpin,
            side_bias: 0.0,
            price_impact_kyle: trade_dna.price_impact_kyle,
            avg_trade_size_usd: trade_dna.avg_trade_size_usd,
            hype_composite_z,
            z_mlofi_contrib: 0.40 * self.mlofi_acc.abs(),
            z_ghost_contrib: 0.25 * ghost_z_norm,
            z_entropy_contrib: 0.20 * entropy_inv,
            z_mrp_contrib: 0.15 * l2_dna.mean_reversion_pressure,
            mee_score: 92.76,  // Aus MM-Probe
            avg_spread_bps: l2_dna.avg_tick_gap_ms,  // Proxy — aus L2Dna
            spread_volatility: l2_dna.vola_relative,
            order_flow_imbalance_std: l2_dna.imbalance_flip_rate,
            fragmented_probability: 0.0,
            regime_transition_freq: 0.0,
            absorption_efficiency: l2_dna.informed_trade_pressure.abs(),
            orderbook_elasticity: 0.1,
            vol_decay_threshold: 0.0,
            micro_reversion_zscore: 0.3,
            oracle_spread_filtered,
            last_probe_run_id: None,
            last_probe_ts: None,
            kalman_x: 0.0,
            kalman_p: 1.0,
            seconds_since_last_l2: 0.0,
            seconds_since_last_trade: 0.0,
            z_velocity: 0.0,
            confidence_score: confidence,
            last_composite_z: hype_composite_z,
            last_profile_ts: now_ms as u64,
            // weight_config nicht in LiveParams — Default-Werte verwenden
            active_weights: [0.2; 5],
            active_signs: [1.0; 5],
            num_audit_trades: 0,
            utc_hour,
        })
    }
    
    pub fn save_profile(
        &mut self,
        probes_dir: &str,
        profile: &HypeProfile,
    ) -> anyhow::Result<bool> {
        let now_ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis() as i64;
        
        if now_ms - self.last_profile_save < 300_000 {
            return Ok(false);
        }
        
        let path = format!("{}/hype_profile.json", probes_dir);
        let json = serde_json::to_string_pretty(profile)?;
        std::fs::write(&path, &json)?;
        
        self.last_profile_save = now_ms;
        Ok(true)
    }
    
    pub fn refresh_weights(&mut self, probes_dir: &str) {
        if let Ok(config) = load_live_params(probes_dir) {
            self.runtime_config = config;
        }
    }
}