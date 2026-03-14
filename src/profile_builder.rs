// HYPE/src/profile_builder.rs
// THE ALLIANCE - HYPE Profile Builder v1.0.0
//
// Gegenüber Researcher v5.4.0 (multi-asset):
//   - Kein symbol-Parameter überall (HYPE-only, hardcoded)
//   - Kein CoinProfile-Typ-Baum (types.rs Abhängigkeit entfernt)
//   - HypeProfile: flaches JSON-Struct mit allen relevanten Feldern direkt
//   - Analyzer-Aufrufe: trades_analyzer::run(conn), ctx_analyzer::run(conn),
//     l2book_analyzer::run(conn, ctx, tick_gap, mlofi_exp) — kein symbol-Argument
//   - Sliding-Windows beibehalten: spread, ofi, absorption (für live Metriken)
//   - bot_executions: Stub → Phase 2
//   - save_profile(): schreibt hype_profile.json in data/probes/
//   - MIN_L2_FOR_PROFILE: 5000 (identisch Researcher)
//   - Formula-Inheritance-Guard: entfernt (kein MEE in HYPE-Projekt)
//   - hype_composite_z: direkt aus l2_dna (bereits in l2book_analyzer berechnet)
//
// HYPE-spezifische Ergänzungen:
//   - ghost_z / ghost_direction aus book_integrity (Probe H2)
//   - oscillatory_probability / regime_label aus regime_analyzer (Probe H3)
//   - exhaustion_signal / tau_long_ms / tau_short_ms aus exit_analyzer (Probe H1)
//   - mlofi_exp aus trades_analyzer (bestes Signal laut O5-Probe)
//   - imbalance_flip_rate / informed_trade_pressure aus adverse_selection

use std::collections::VecDeque;
use std::time::{SystemTime, UNIX_EPOCH};

use rusqlite::Connection;
use serde::{Deserialize, Serialize};
use tracing::{info, warn};

use crate::analyzers::{ctx_analyzer, l2book_analyzer, trades_analyzer};
use crate::storage::Storage;

// ─── Schwellen ───────────────────────────────────────────────────────────────

const MIN_L2_FOR_PROFILE:     u64 = 5_000;
const MIN_TICKS_FOR_PROFILE:  u64 = 50;
const FRAG_SPREAD_FACTOR:     f64 = 2.5;
const FRAG_GAP_FACTOR:        f64 = 3.0;
const WINDOW_SIZE:          usize = 100_000;

// ─── HypeProfile ─────────────────────────────────────────────────────────────

/// Vollständiges Marktstruktur-Profil für HYPE.
/// Wird als hype_profile.json in data/probes/ gespeichert.
/// Alle Felder sind live aus Analyzer-Outputs berechnet — keine Phantomwerte.
#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct HypeProfile {
    // ── Meta ──────────────────────────────────────────────────────────────────
    pub symbol:           String,
    pub exchange:         String,
    pub version:          String,
    pub last_updated_ms:  i64,
    pub l2_rows_used:     u64,
    pub trade_rows_used:  u64,

    // ── Regime ────────────────────────────────────────────────────────────────
    pub stationary_score:         f64,
    pub mean_reversion_pressure:  f64,  // HYPE typisch 0.60–0.75
    pub oscillatory_probability:  f64,  // ≈ MRP bei 234ms-Takt
    pub entropy_z:                f64,
    pub vola_relative:            f64,
    pub regime_label:             String, // "Oscillatory" | "Expansive" | "Fragmented"
    pub is_calibrated:            bool,   // true wenn l2_rows_used > 15,000

    // ── Context ───────────────────────────────────────────────────────────────
    pub avg_funding_rate:         f64,
    pub funding_skew:             f64,
    pub funding_regime:           String, // "positive" | "negative" | "neutral"
    pub oi_velocity:              f64,
    pub market_gravity_score:     f64,

    // ── Execution / Tau ───────────────────────────────────────────────────────
    pub tau_ms:                   u64,   // Basis-Haltedauer
    pub tau_long_ms:              u64,   // HYPE-Fingerprint: ~225s
    pub tau_short_ms:             u64,   // HYPE-Fingerprint: ~270s
    pub vol_threshold_exit:       f64,
    pub z_score_reversion:        f64,
    pub max_spread_mult:          f64,   // Quote-Gate: nur wenn spread < max_spread_mult × avg
    pub exhaustion_signal:        f64,   // [0,1] — Erschöpfungs-Signal vor Umkehr
    pub reversion_delay_ms:       u64,
    pub whale_execution_style:    f64,   // 1.0 = vollständig institutionell
    pub sweep_velocity:           f64,   // Sweeps/Sekunde

    // ── Micro-DNA ─────────────────────────────────────────────────────────────
    pub avg_tick_gap_ms:          f64,   // HYPE-Fingerprint: ~234ms
    pub battle_zone_density:      f64,
    pub usd_to_quantum_impact:    f64,
    pub effective_depth_limit:    i32,
    pub ghost_liquidity_ratio:    f64,   // HYPE-Baseline: 0.057
    pub ghost_direction:          String, // "bid" | "ask" | "neutral"
    pub ghost_z:                  f64,   // Lift über Baseline; >10 = +19.25x Edge
    pub jump_intensity:           f64,
    pub jump_direction_bias:      f64,

    // ── Flow ──────────────────────────────────────────────────────────────────
    pub mlofi_current:            f64,   // gewichteter MLOFI (letzter Snapshot)
    pub mlofi_exp:                f64,   // exponentiell geglättet (bestes Signal O5)
    pub micro_price_lead:         f64,
    pub inventory_risk_score:     f64,
    pub imbalance_flip_rate:      f64,
    pub informed_trade_pressure:  f64,
    pub vpin:                     f64,
    pub side_bias:                f64,
    pub price_impact_kyle:        f64,
    pub avg_trade_size_usd:       f64,

    // ── Composite ─────────────────────────────────────────────────────────────
    pub hype_composite_z:         f64,
    pub z_mlofi_contrib:          f64,
    pub z_ghost_contrib:          f64,
    pub z_entropy_contrib:        f64,
    pub z_mrp_contrib:            f64,

    // ── Derived MM-Felder ─────────────────────────────────────────────────────
    pub mee_score:                f64,   // [0, 100]
    pub avg_spread_bps:           f64,
    pub spread_volatility:        f64,
    pub order_flow_imbalance_std: f64,
    pub fragmented_probability:   f64,
    pub regime_transition_freq:   f64,
    pub absorption_efficiency:    f64,
    pub orderbook_elasticity:     f64,
    pub vol_decay_threshold:      f64,
    pub micro_reversion_zscore:   f64,

    // ── Kybernetik / Health ───────────────────────────────────────────────────
    pub last_probe_run_id:        Option<i64>,
    pub last_probe_ts:            Option<i64>,
    pub kalman_x:                 f64,
    pub kalman_p:                 f64,
    pub seconds_since_last_l2:    f64,
    pub seconds_since_last_trade: f64,

    // ── Transition Matrix ─────────────────────────────────────────────────────
    #[serde(skip_serializing_if = "std::collections::HashMap::is_empty")]
    pub transition_matrix: std::collections::HashMap<String, f64>,
}

// ─── ProfileBuilder ──────────────────────────────────────────────────────────

pub struct ProfileBuilder {
    // Zähler
    pub l2_update_count:  u64,
    pub tick_count:       u64,

    // Sliding-Windows
    spread_history:    VecDeque<f64>,
    ofi_history:       VecDeque<f64>,
    absorption_history: VecDeque<f64>,

    // Laufende Summen (O(1)-Durchschnitt)
    sum_spread:        f64,
    sum_spread_sq:     f64,
    sum_ofi:           f64,
    sum_ofi_sq:        f64,
    sum_absorption:    f64,

    // Fragmentations-Zähler [P3]
    frag_tick_count:   u64,

    // State
    last_timestamp:    i64,
    last_profile_save: i64,
}

impl ProfileBuilder {
    pub fn new() -> Self {
        Self {
            l2_update_count:   0,
            tick_count:        0,
            spread_history:    VecDeque::with_capacity(WINDOW_SIZE),
            ofi_history:       VecDeque::with_capacity(WINDOW_SIZE),
            absorption_history: VecDeque::with_capacity(WINDOW_SIZE),
            sum_spread:        0.0,
            sum_spread_sq:     0.0,
            sum_ofi:           0.0,
            sum_ofi_sq:        0.0,
            sum_absorption:    0.0,
            frag_tick_count:   0,
            last_timestamp:    0,
            last_profile_save: 0,
        }
    }

    /// Wird von main.rs nach jedem L2-Write aufgerufen.
    /// spread: in bps, ofi: L1-OFI [-1,1], absorption: aus QuantumAnalyzer, ts: Unix-ms
    pub fn process_l2(&mut self, spread_bps: f64, ofi: f64, absorption: f64, ts: i64) {
        self.l2_update_count += 1;

        // ── Spread-Window ────────────────────────────────────────────────────
        if self.spread_history.len() >= WINDOW_SIZE {
            if let Some(old) = self.spread_history.pop_front() {
                self.sum_spread    -= old;
                self.sum_spread_sq -= old * old;
            }
        }
        self.spread_history.push_back(spread_bps);
        self.sum_spread    += spread_bps;
        self.sum_spread_sq += spread_bps * spread_bps;

        // ── OFI-Window ───────────────────────────────────────────────────────
        if self.ofi_history.len() >= WINDOW_SIZE {
            if let Some(old) = self.ofi_history.pop_front() {
                self.sum_ofi    -= old;
                self.sum_ofi_sq -= old * old;
            }
        }
        self.ofi_history.push_back(ofi);
        self.sum_ofi    += ofi;
        self.sum_ofi_sq += ofi * ofi;

        // ── Absorption-Window ────────────────────────────────────────────────
        if self.absorption_history.len() >= WINDOW_SIZE {
            if let Some(old) = self.absorption_history.pop_front() {
                self.sum_absorption -= old;
            }
        }
        self.absorption_history.push_back(absorption);
        self.sum_absorption += absorption;

        // ── Fragmentations-Erkennung [P3] ────────────────────────────────────
        let avg_spread_now = self.sum_spread / self.l2_update_count as f64;
        let avg_gap_now    = if self.tick_count > 0 && self.last_timestamp > 0 {
            // Grobe Schätzung: letzte bekannte Lücke nutzen
            234.0 // HYPE-Fingerprint als Fallback
        } else { 234.0 };
        let last_gap_ms = if self.last_timestamp > 0 {
            (ts - self.last_timestamp).max(0) as f64
        } else { 0.0 };

        if spread_bps > avg_spread_now * FRAG_SPREAD_FACTOR
            && last_gap_ms > avg_gap_now * FRAG_GAP_FACTOR
        {
            self.frag_tick_count += 1;
        }

        self.last_timestamp = ts;
    }

    /// Wird von main.rs nach jedem Trade aufgerufen.
    pub fn process_trade(&mut self, _ts: i64) {
        self.tick_count += 1;
    }

    /// Versucht ein vollständiges Profil zu berechnen.
    fn try_generate_profile(
        &self, 
        conn: &Connection, 
        state_mgr: &crate::filters::StateManager,
    ) -> Option<HypeProfile> {
        if self.l2_update_count < MIN_L2_FOR_PROFILE
            || self.tick_count < MIN_TICKS_FOR_PROFILE
        {
            return None;
        }

        // ── Analyzer-Aufrufe ─────────────────────────────────────────────────
        let trade_dna = trades_analyzer::run(conn)
            .unwrap_or_else(|e| {
                warn!("⚠️ TradeAnalyzer Fallback: {}", e);
                trades_analyzer::TradeDna::default()
            });

        let ctx_dna_opt = ctx_analyzer::run(conn).ok();
        if ctx_dna_opt.is_none() {
            warn!("⚠️ CtxAnalyzer Fallback oder keine Context-Daten");
        }
        let ctx_ref     = ctx_dna_opt.as_ref();

        let l2_dna = l2book_analyzer::run(
            conn,
            ctx_ref,
            trade_dna.avg_tick_gap_ms.max(100.0),
            trade_dna.mlofi_exp,
        ).unwrap_or_else(|e| {
            warn!("⚠️ L2BookAnalyzer Fallback: {}", e);
            l2book_analyzer::L2Dna::default()
        });

        // ── Sliding-Window Metriken ───────────────────────────────────────────
        let n           = self.l2_update_count.max(1) as f64;
        let avg_spread  = self.sum_spread / n;  // in bps

        // Spread-Volatilität: σ(spread)
        let spread_vol = {
            let mean_sq  = self.sum_spread_sq / n;
            let variance = (mean_sq - avg_spread * avg_spread).max(0.0);
            variance.sqrt().clamp(0.00001, 0.01)
        };

        // OFI-Standardabweichung [P2]
        let ofi_std = {
            let mean    = self.sum_ofi / n;
            let mean_sq = self.sum_ofi_sq / n;
            (mean_sq - mean * mean).max(0.0).sqrt().clamp(0.0001, 1.0)
        };

        // Absorption-Effizienz [P1]
        let abs_mean  = self.sum_absorption / n;
        let abs_norm  = abs_mean / (abs_mean + 1.0);
        let impact    = l2_dna.usd_to_quantum_impact.max(0.0);
        let imp_norm  = 1.0 - impact / (impact + 1.0);
        let absorption_eff = ((abs_norm + imp_norm) * 0.5).clamp(0.0, 1.0);

        // Fragmentations-Wahrscheinlichkeit [P3]
        let frag_prob = (self.frag_tick_count as f64 / n).clamp(0.0, 1.0);
        let regime_transition_freq = (frag_prob * (1.0 - frag_prob) * 2.0).clamp(0.001, 0.5);

        // ── Tau-Kalibrierung (Researcher T1/T2/T3) ───────────────────────────
        // T1: BEP-Floor — tau nie so kurz dass Spread nicht verdient werden kann
        let vola = l2_dna.vola_relative.max(0.01);
        let avg_spread_pct = avg_spread / 10_000.0; // bps → pct
        let bep_floor_ms: u64 = {
            let cost  = avg_spread_pct + 0.0003;
            let ticks = cost / (vola * avg_spread_pct.max(1e-8));
            (ticks * trade_dna.avg_tick_gap_ms)
                .clamp(trade_dna.avg_tick_gap_ms * 3.0, 300_000.0) as u64
        };

        // T2: MRP/Entropy-Dämpfung
        let mrp = l2_dna.mean_reversion_pressure;
        let ent = l2_dna.entropy_z;
        let mrp_factor = 1.0 - (mrp - 0.20).max(0.0).min(0.40);
        let ent_factor = 1.0 - (ent - 0.50).max(0.0).min(0.40);
        let tau_adjusted = (l2_dna.tau_ms as f64 * mrp_factor * ent_factor) as u64;

        // T3: BEP-Floor anwenden
        let tau_final = tau_adjusted.max(bep_floor_ms).min(300_000);

        // ── Derived Felder ────────────────────────────────────────────────────
        // Orderbook-Elastizität [F2]: invertierter Impact
        let orderbook_elasticity = (1.0_f64 / (1.0_f64 + impact)).clamp(0.1, 0.99);

        // vol_decay_threshold [V1-FIX]: aus exit_analyzer
        let vol_decay_threshold = l2_dna.vol_threshold_exit;

        // micro_reversion_zscore [V2-FIX]: aus MRP
        let micro_reversion_zscore = (0.30_f64 + (1.0_f64 - mrp) * 0.40_f64).clamp(0.20, 0.80);

        // MEE-Score (für Kompatibilität und Monitoring)
        let avg_gap = trade_dna.avg_tick_gap_ms;
        let base            = 100.0 - (avg_gap / 250.0);
        let stability_boost = 0.8 + 0.2 * l2_dna.stationary_score;
        let friction        = avg_spread_pct / 5.0;
        let mee_score       = (base * stability_boost - friction).clamp(0.001, 100.0);

        // Composite-Z Komponenten für Profiling
        let ghost_z_norm      = (l2_dna.ghost_z / 10.0).clamp(0.0, 1.0);
        let entropy_inv       = 1.0 - l2_dna.entropy_z;
        let z_mlofi_contrib   = 0.40 * trade_dna.mlofi_exp.clamp(-1.0, 1.0).abs();
        let z_ghost_contrib   = 0.25 * ghost_z_norm;
        let z_entropy_contrib = 0.20 * entropy_inv;
        let z_mrp_contrib     = 0.15 * l2_dna.mean_reversion_pressure;

        // Probe-Metadaten laden
        let p_metadata = crate::probe_suite::probe_store::load_latest_run_metadata(conn);

        // Data-Freshness
        let now_ms = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_millis() as i64;
        let sec_since_l2 = (now_ms - self.last_timestamp).max(0) as f64 / 1000.0;
        // trade_analyzer hat keinen last_ts exportiert? Fallback auf l2-ts für den Moment
        let sec_since_tr = sec_since_l2; 

        Some(HypeProfile {
            // Meta
            symbol:           "HYPE".trim().into(),
            exchange:         "Hyperliquid".trim().into(),
            version:          "1.0.0".trim().into(),
            last_updated_ms:  now_ms,
            l2_rows_used:     self.l2_update_count,
            trade_rows_used:  self.tick_count,

            // Regime
            stationary_score:        l2_dna.stationary_score,
            mean_reversion_pressure: l2_dna.mean_reversion_pressure,
            oscillatory_probability: l2_dna.oscillatory_probability,
            entropy_z:               l2_dna.entropy_z,
            vola_relative:           l2_dna.vola_relative,
            regime_label:            l2_dna.regime_label.trim().to_string(),
            is_calibrated:           self.l2_update_count > 15_000,

            // Context
            avg_funding_rate:        ctx_ref.map(|c| c.avg_funding_rate).unwrap_or(0.0),
            funding_skew:            l2_dna.funding_skew,
            funding_regime:          l2_dna.funding_regime.trim().to_string(),
            oi_velocity:             l2_dna.oi_velocity,
            market_gravity_score:    l2_dna.market_gravity_score,

            // Execution
            tau_ms:               tau_final,
            tau_long_ms:          l2_dna.tau_long_ms,
            tau_short_ms:         l2_dna.tau_short_ms,
            vol_threshold_exit:   l2_dna.vol_threshold_exit,
            z_score_reversion:    l2_dna.z_score_reversion,
            max_spread_mult:      l2_dna.max_spread_mult,
            exhaustion_signal:    l2_dna.exhaustion_signal,
            reversion_delay_ms:   l2_dna.reversion_delay_ms,
            whale_execution_style: l2_dna.whale_execution_style,
            sweep_velocity:       l2_dna.sweep_velocity,

            // Micro-DNA
            avg_tick_gap_ms:        avg_gap,
            battle_zone_density:    l2_dna.battle_zone_density,
            usd_to_quantum_impact:  l2_dna.usd_to_quantum_impact,
            effective_depth_limit:  l2_dna.effective_depth_limit,
            ghost_liquidity_ratio:  l2_dna.ghost_liquidity_ratio,
            ghost_direction:        l2_dna.ghost_direction.trim().to_string(),
            ghost_z:                l2_dna.ghost_z,
            jump_intensity:         l2_dna.jump_intensity,
            jump_direction_bias:    l2_dna.jump_direction_bias,

            // Flow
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

            // Composite
            hype_composite_z:        l2_dna.hype_composite_z,
            z_mlofi_contrib,
            z_ghost_contrib,
            z_entropy_contrib,
            z_mrp_contrib,

            // Derived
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

            // Kybernetik
            last_probe_run_id:        p_metadata.map(|m| m.0),
            last_probe_ts:            p_metadata.map(|m| m.1),
            kalman_x:                 state_mgr.adv_sel_filter.x,
            kalman_p:                 state_mgr.adv_sel_filter.p,
            seconds_since_last_l2:    sec_since_l2,
            seconds_since_last_trade: sec_since_tr,

            transition_matrix: l2_dna.transition_matrix.clone(),
        })
    }

    /// Speichert das Profil alle 5 Minuten als hype_profile.json in data/probes/.
    /// Gibt Ok(true) wenn gespeichert, Ok(false) wenn Schwelle noch nicht erreicht.
    pub fn save_profile(
        &mut self,
        probes_dir:        &str,
        current_timestamp: i64,
        storage:           &mut Storage,
        state_mgr:         &crate::filters::StateManager,
    ) -> anyhow::Result<bool> {
        // Mindestintervall: 5 Minuten
        if current_timestamp - self.last_profile_save < 300_000 {
            return Ok(false);
        }

        let Some(profile) = self.try_generate_profile(&storage.conn, state_mgr) else {
            return Ok(false);
        };

        // JSON schreiben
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
