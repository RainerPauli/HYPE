// HYPE/src/profile_builder.rs

use std::collections::VecDeque;
use std::time::{SystemTime, UNIX_EPOCH};

use rusqlite::Connection;
use serde::{Deserialize, Serialize};
use tracing::{info, warn};

use crate::analyzers::{ctx_analyzer, l2book_analyzer, trades_analyzer};
use crate::storage::Storage;

const MIN_L2_FOR_PROFILE:    u64   = 5_000;
const MIN_TICKS_FOR_PROFILE: u64   = 50;
const FRAG_SPREAD_FACTOR:    f64   = 2.5;
const FRAG_GAP_FACTOR:       f64   = 3.0;
const WINDOW_SIZE:           usize = 100_000;

#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct HypeProfile {
    // Meta
    pub symbol:          String,
    pub exchange:        String,
    pub version:         String,
    pub last_updated_ms: i64,
    pub l2_rows_used:    u64,
    pub trade_rows_used: u64,

    // Regime
    pub stationary_score:        f64,
    pub mean_reversion_pressure: f64,
    pub oscillatory_probability: f64,
    pub entropy_z:               f64,
    pub vola_relative:           f64,
    pub regime_label:            String,
    pub is_calibrated:           bool,

    // Context
    pub avg_funding_rate:     f64,
    pub funding_skew:         f64,
    pub funding_regime:       String,
    pub oi_velocity:          f64,
    pub market_gravity_score: f64,

    // Execution / Tau
    pub tau_ms:                u64,
    pub tau_long_ms:           u64,
    pub tau_short_ms:          u64,
    pub vol_threshold_exit:    f64,
    pub z_score_reversion:     f64,
    pub max_spread_mult:       f64,
    pub exhaustion_signal:     f64,
    pub reversion_delay_ms:    u64,
    pub whale_execution_style: f64,
    pub sweep_velocity:        f64,

    // Micro-DNA
    pub avg_tick_gap_ms:       f64,
    pub battle_zone_density:   f64,
    pub usd_to_quantum_impact: f64,
    pub effective_depth_limit: i32,
    pub ghost_liquidity_ratio: f64,
    pub ghost_direction:       String,
    pub ghost_z:               f64,
    pub jump_intensity:        f64,
    pub jump_direction_bias:   f64,

    // Flow
    pub mlofi_current:           f64,
    pub mlofi_exp:               f64,
    pub micro_price_lead:        f64,
    pub inventory_risk_score:    f64,
    pub imbalance_flip_rate:     f64,
    pub informed_trade_pressure: f64,
    pub vpin:                    f64,
    pub side_bias:               f64,
    pub price_impact_kyle:       f64,
    pub avg_trade_size_usd:      f64,

    // Composite
    pub hype_composite_z: f64,
    pub z_mlofi_contrib:  f64,
    pub z_ghost_contrib:  f64,
    pub z_entropy_contrib: f64,
    pub z_mrp_contrib:    f64,

    // Derived MM
    pub mee_score:                f64,
    pub avg_spread_bps:           f64,
    pub spread_volatility:        f64,
    pub order_flow_imbalance_std: f64,
    pub fragmented_probability:   f64,
    pub regime_transition_freq:   f64,
    pub absorption_efficiency:    f64,
    pub orderbook_elasticity:     f64,
    pub vol_decay_threshold:      f64,
    pub micro_reversion_zscore:   f64,

    // Oracle–Perp Spread (Kalman gefiltert)
    // > 0 → Mark > Mid (Upward-Druck), < 0 → Perp überhitzt
    pub oracle_spread_filtered: f64,

    // Kybernetik / Health
    pub last_probe_run_id:        Option<i64>,
    pub last_probe_ts:            Option<i64>,
    pub kalman_x:                 f64,
    pub kalman_p:                 f64,
    pub seconds_since_last_l2:    f64,
    pub seconds_since_last_trade: f64,

    #[serde(skip_serializing_if = "std::collections::HashMap::is_empty")]
    pub transition_matrix: std::collections::HashMap<String, f64>,
}

pub struct ProfileBuilder {
    pub l2_update_count: u64,
    pub tick_count:      u64,

    spread_history:     VecDeque<f64>,
    ofi_history:        VecDeque<f64>,
    absorption_history: VecDeque<f64>,

    sum_spread:     f64,
    sum_spread_sq:  f64,
    sum_ofi:        f64,
    sum_ofi_sq:     f64,
    sum_absorption: f64,

    frag_tick_count:   u64,
    last_timestamp:    i64,
    last_profile_save: i64,
}

impl ProfileBuilder {
    pub fn new() -> Self {
        Self {
            l2_update_count:    0,
            tick_count:         0,
            spread_history:     VecDeque::with_capacity(WINDOW_SIZE),
            ofi_history:        VecDeque::with_capacity(WINDOW_SIZE),
            absorption_history: VecDeque::with_capacity(WINDOW_SIZE),
            sum_spread:         0.0,
            sum_spread_sq:      0.0,
            sum_ofi:            0.0,
            sum_ofi_sq:         0.0,
            sum_absorption:     0.0,
            frag_tick_count:    0,
            last_timestamp:     0,
            last_profile_save:  0,
        }
    }

    pub fn process_l2(&mut self, spread_bps: f64, ofi: f64, absorption: f64, ts: i64) {
        self.l2_update_count += 1;

        if self.spread_history.len() >= WINDOW_SIZE {
            if let Some(old) = self.spread_history.pop_front() {
                self.sum_spread    -= old;
                self.sum_spread_sq -= old * old;
            }
        }
        self.spread_history.push_back(spread_bps);
        self.sum_spread    += spread_bps;
        self.sum_spread_sq += spread_bps * spread_bps;

        if self.ofi_history.len() >= WINDOW_SIZE {
            if let Some(old) = self.ofi_history.pop_front() {
                self.sum_ofi    -= old;
                self.sum_ofi_sq -= old * old;
            }
        }
        self.ofi_history.push_back(ofi);
        self.sum_ofi    += ofi;
        self.sum_ofi_sq += ofi * ofi;

        if self.absorption_history.len() >= WINDOW_SIZE {
            if let Some(old) = self.absorption_history.pop_front() {
                self.sum_absorption -= old;
            }
        }
        self.absorption_history.push_back(absorption);
        self.sum_absorption += absorption;

        let avg_spread_now = self.sum_spread / self.l2_update_count as f64;
        let last_gap_ms = if self.last_timestamp > 0 {
            (ts - self.last_timestamp).max(0) as f64
        } else {
            0.0
        };
        if spread_bps > avg_spread_now * FRAG_SPREAD_FACTOR
            && last_gap_ms > 234.0 * FRAG_GAP_FACTOR
        {
            self.frag_tick_count += 1;
        }

        self.last_timestamp = ts;
    }

    pub fn process_trade(&mut self, _ts: i64) {
        self.tick_count += 1;
    }

    pub fn try_generate_profile(
        &self,
        conn:      &Connection,
        state_mgr: &crate::filters::StateManager,
        oracle_spread_filtered: f64,
    ) -> Option<HypeProfile> {
        if self.l2_update_count < MIN_L2_FOR_PROFILE
            || self.tick_count < MIN_TICKS_FOR_PROFILE
        {
            return None;
        }

        let trade_dna = trades_analyzer::run(conn).unwrap_or_else(|e| {
            warn!("⚠️ TradeAnalyzer Fallback: {}", e);
            trades_analyzer::TradeDna::default()
        });

        let ctx_dna_opt = ctx_analyzer::run(conn).ok();
        if ctx_dna_opt.is_none() {
            warn!("⚠️ CtxAnalyzer Fallback oder keine Context-Daten");
        }
        let ctx_ref = ctx_dna_opt.as_ref();

        let l2_dna = l2book_analyzer::run(
            conn,
            ctx_ref,
            trade_dna.avg_tick_gap_ms.max(100.0),
            trade_dna.mlofi_exp,
        )
        .unwrap_or_else(|e| {
            warn!("⚠️ L2BookAnalyzer Fallback: {}", e);
            l2book_analyzer::L2Dna::default()
        });

        let n          = self.l2_update_count.max(1) as f64;
        let avg_spread = self.sum_spread / n;

        let spread_vol = {
            let mean_sq  = self.sum_spread_sq / n;
            let variance = (mean_sq - avg_spread * avg_spread).max(0.0);
            variance.sqrt().clamp(0.00001, 0.01)
        };

        let ofi_std = {
            let mean    = self.sum_ofi / n;
            let mean_sq = self.sum_ofi_sq / n;
            (mean_sq - mean * mean).max(0.0).sqrt().clamp(0.0001, 1.0)
        };

        let abs_mean        = self.sum_absorption / n;
        let abs_norm        = abs_mean / (abs_mean + 1.0);
        let impact          = l2_dna.usd_to_quantum_impact.max(0.0);
        let imp_norm        = 1.0 - impact / (impact + 1.0);
        let absorption_eff  = ((abs_norm + imp_norm) * 0.5).clamp(0.0, 1.0);

        let frag_prob              = (self.frag_tick_count as f64 / n).clamp(0.0, 1.0);
        let regime_transition_freq = (frag_prob * (1.0 - frag_prob) * 2.0).clamp(0.001, 0.5);

        let vola           = l2_dna.vola_relative.max(0.01);
        let avg_spread_pct = avg_spread / 10_000.0;
        
        // --- Tau-Floor: Allianz-Priorität ---
        let probe_long  = 225_000u64;
        let probe_short = 270_000u64;

        let bep_floor_ms: u64 = if self.l2_update_count >= 50_000 {
            let cost  = avg_spread_pct + 0.0003;
            let ticks = (cost / (vola * avg_spread_pct.max(1e-8))).max(10.0);
            (ticks * trade_dna.avg_tick_gap_ms)
                .clamp((probe_long / 2) as f64, (probe_long * 2) as f64) as u64
        } else {
            probe_long
        };

        // --- Tau-Sync-Felder robust machen ---
        // Wenn wir noch im Allianz-Modus (<50k rows) sind, erzwingen wir die Probe-Priors
        let (sync_long, sync_short) = if self.l2_update_count < 50_000 {
            (probe_long, probe_short)
        } else {
            (l2_dna.tau_long_ms.max(bep_floor_ms), l2_dna.tau_short_ms.max(bep_floor_ms))
        };

        if self.l2_update_count % 100 == 0 {
            info!("[Profile] Tau-Internal: l2_rows={} sync_long={} sync_short={} bep_ms={}", 
                  self.l2_update_count, sync_long, sync_short, bep_floor_ms);
        }

        let mrp        = l2_dna.mean_reversion_pressure;
        let ent        = l2_dna.entropy_z;
        let mrp_factor = 1.0 - (mrp - 0.20).max(0.0).min(0.40);
        let ent_factor = 1.0 - (ent - 0.50).max(0.0).min(0.40);
        let tau_final  = ((l2_dna.tau_ms as f64 * mrp_factor * ent_factor) as u64)
            .max(bep_floor_ms)
            .min(300_000);

        let orderbook_elasticity  = (1.0_f64 / (1.0_f64 + impact)).clamp(0.1, 0.99);
        let vol_decay_threshold   = l2_dna.vol_threshold_exit;
        let micro_reversion_zscore = (0.30_f64 + (1.0_f64 - mrp) * 0.40_f64).clamp(0.20, 0.80);

        let avg_gap         = trade_dna.avg_tick_gap_ms;
        let stability_boost = 0.8 + 0.2 * l2_dna.stationary_score;
        let friction        = avg_spread_pct / 5.0;
        let mee_score       = (100.0 - (avg_gap / 250.0)) * stability_boost - friction;
        let mee_score       = mee_score.clamp(0.001, 100.0);

        let ghost_z_norm      = (l2_dna.ghost_z / 10.0).clamp(0.0, 1.0);
        let entropy_inv       = 1.0 - l2_dna.entropy_z;
        let z_mlofi_contrib   = 0.40 * trade_dna.mlofi_exp.clamp(-1.0, 1.0).abs();
        let z_ghost_contrib   = 0.25 * ghost_z_norm;
        let z_entropy_contrib = 0.20 * entropy_inv;
        let z_mrp_contrib     = 0.15 * l2_dna.mean_reversion_pressure;
        
        // Debugging Z-Komponenten
        info!(
            "Z-Components: mlofi={:.3} ghost={:.3} entropy={:.3} mrp={:.3} = {:.3}",
            z_mlofi_contrib, z_ghost_contrib, z_entropy_contrib, z_mrp_contrib,
            z_mlofi_contrib + z_ghost_contrib + z_entropy_contrib + z_mrp_contrib
        );

        let p_metadata = crate::probe_suite::probe_store::load_latest_run_metadata(conn);

        let now_ms       = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_millis() as i64;
        let sec_since_l2 = (now_ms - self.last_timestamp).max(0) as f64 / 1000.0;

        Some(HypeProfile {
            symbol:          "HYPE".into(),
            exchange:        "Hyperliquid".into(),
            version:         "1.0.0".into(),
            last_updated_ms: now_ms,
            l2_rows_used:    self.l2_update_count,
            trade_rows_used: self.tick_count,

            stationary_score:        l2_dna.stationary_score,
            mean_reversion_pressure: l2_dna.mean_reversion_pressure,
            oscillatory_probability: l2_dna.oscillatory_probability,
            entropy_z:               l2_dna.entropy_z,
            vola_relative:           l2_dna.vola_relative,
            regime_label:            l2_dna.regime_label.trim().to_string(),
            is_calibrated:           self.l2_update_count > 15_000,

            avg_funding_rate:     ctx_ref.map(|c| c.avg_funding_rate).unwrap_or(0.0),
            funding_skew:         l2_dna.funding_skew,
            funding_regime:       l2_dna.funding_regime.trim().to_string(),
            oi_velocity:          l2_dna.oi_velocity,
            market_gravity_score: l2_dna.market_gravity_score,

            tau_ms:                tau_final,
            tau_long_ms:           sync_long,
            tau_short_ms:          sync_short,
            vol_threshold_exit:    l2_dna.vol_threshold_exit,
            z_score_reversion:     l2_dna.z_score_reversion,
            max_spread_mult:       l2_dna.max_spread_mult,
            exhaustion_signal:     l2_dna.exhaustion_signal,
            reversion_delay_ms:    l2_dna.reversion_delay_ms,
            whale_execution_style: l2_dna.whale_execution_style,
            sweep_velocity:        l2_dna.sweep_velocity,

            avg_tick_gap_ms:       avg_gap,
            battle_zone_density:   l2_dna.battle_zone_density,
            usd_to_quantum_impact: l2_dna.usd_to_quantum_impact,
            effective_depth_limit: l2_dna.effective_depth_limit,
            ghost_liquidity_ratio: l2_dna.ghost_liquidity_ratio,
            ghost_direction:       l2_dna.ghost_direction.trim().to_string(),
            ghost_z:               l2_dna.ghost_z,
            jump_intensity:        l2_dna.jump_intensity,
            jump_direction_bias:   l2_dna.jump_direction_bias,

            mlofi_current:           l2_dna.mlofi_current,
            mlofi_exp:               trade_dna.mlofi_exp,
            micro_price_lead:        l2_dna.micro_price_lead,
            inventory_risk_score:    l2_dna.inventory_risk_score,
            imbalance_flip_rate:     l2_dna.imbalance_flip_rate,
            informed_trade_pressure: l2_dna.informed_trade_pressure,
            vpin:                    trade_dna.vpin,
            side_bias:               trade_dna.side_bias,
            price_impact_kyle:       trade_dna.price_impact_kyle,
            avg_trade_size_usd:      trade_dna.avg_trade_size_usd,

            hype_composite_z:  l2_dna.hype_composite_z,
            z_mlofi_contrib,
            z_ghost_contrib,
            z_entropy_contrib,
            z_mrp_contrib,

            mee_score,
            avg_spread_bps:           avg_spread,
            spread_volatility:        spread_vol,
            order_flow_imbalance_std: ofi_std,
            fragmented_probability:   frag_prob,
            regime_transition_freq,
            absorption_efficiency:    absorption_eff,
            orderbook_elasticity,
            vol_decay_threshold,
            micro_reversion_zscore,

            oracle_spread_filtered,

            last_probe_run_id:        p_metadata.map(|m| m.0),
            last_probe_ts:            p_metadata.map(|m| m.1),
            kalman_x:                 state_mgr.adv_sel_filter.x,
            kalman_p:                 state_mgr.adv_sel_filter.p,
            seconds_since_last_l2:    sec_since_l2,
            seconds_since_last_trade: sec_since_l2,

            transition_matrix: l2_dna.transition_matrix.clone(),
        })
    }

    pub fn save_profile(
        &mut self,
        probes_dir:             &str,
        current_timestamp:      i64,
        storage:                &mut Storage,
        state_mgr:              &crate::filters::StateManager,
        oracle_spread_filtered: f64,
    ) -> anyhow::Result<bool> {
        if current_timestamp - self.last_profile_save < 300_000 {
            return Ok(false);
        }

        let Some(profile) = self.try_generate_profile(
            &storage.conn,
            state_mgr,
            oracle_spread_filtered,
        ) else {
            return Ok(false);
        };

        let path = std::path::Path::new(probes_dir).join("hype_profile.json");
        match serde_json::to_string_pretty(&profile) {
            Ok(json) => {
                if let Err(e) = std::fs::write(&path, &json) {
                    warn!("⚠️ Profil-Write fehlgeschlagen: {}", e);
                    return Ok(false);
                }
            }
            Err(e) => {
                warn!("⚠️ Profil-Serialisierung fehlgeschlagen: {}", e);
                return Ok(false);
            }
        }

        info!(
            "💾 Profil gespeichert: MEE={:.2} | composite_z={:.3} | regime={} | ghost_z={:.1} | tau={}ms",
            profile.mee_score,
            profile.hype_composite_z,
            profile.regime_label,
            profile.ghost_z,
            profile.tau_ms,
        );

        self.last_profile_save = current_timestamp;
        Ok(true)
    }
}
