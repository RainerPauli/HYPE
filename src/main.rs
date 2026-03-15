// HYPE/src/main.rs — v5
// Startet die 3 Sonden, validiert Timestamps, prüft Duplikate,
// schreibt in DB. ProfileBuilder integriert. Watchdog + Heartbeat.
// Probe-Trigger: datenbasiert via spawn_blocking → probes.db
// NEU (Session 5): Rolling mlofi_window 468ms (H1-Probe-Gewinner, 2× HYPE-Tick)

// lib.rs exports these now
use hype::profile_builder::ProfileBuilder;
use hype::analyzers::l2book_analyzer::L2Row;
use hype::analyzers::book_integrity;
use hype::analyzers::quantum_heatmap::QuantumAnalyzer;
use hype::sim_trader::{SimTrader, GhostDirection, SimConfig, SimState, SimPersistence};
use hype::sim_feedback::FeedbackCollector;
use hype::storage::Storage;
use hype::timestamp::{validate, Source};
use hype::ws_asset_ctx::AssetCtxWs;
use hype::ws_l2book::L2BookWs;
use hype::ws_trades::TradesWs;
use hype::config;

use rust_decimal::prelude::ToPrimitive;
use tracing::{error, info, warn};
use tokio::time::{interval, Duration};
use std::collections::VecDeque;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
struct SimHistoryEntry {
    timestamp: u64,
    realized_pnl: f64,
    unrealized_pnl: f64,
    position: f64,
    fills: u64,
    gate_ratio: f64,
    mark_px: f64,
}

// ~108 Rows/min → 5.000 Rows ≈ 45 min
const PROBE_RETRIGGER_ROWS: u64 = 5_000;

// ── mlofi Rolling Window ──────────────────────────────────────────────────────
// H1-Probe-Gewinner: 468ms (~2× HYPE avg_tick_gap von 234ms)
// acc_5tick=0.54 > acc_1tick=0.43 → Reversion-Signal mit 5-Tick-Horizont
const MLOFI_WINDOW_MS: u64 = 468;

// ── OFI Decay-Faktor ──────────────────────────────────────────────────────────
// O5-Probe-Gewinner: 0.1
const MLOFI_DECAY: f64 = 0.1;

// ─── Lokaler Zustand ─────────────────────────────────────────────────────────

struct L2Last {
    bids:  Vec<(f64, f64)>,
    asks:  Vec<(f64, f64)>,
    ts_ms: i64,
}

struct CtxLast {
    mark_px:       f64,
    funding_rate:  f64,
    open_interest: f64,
}

// ─── Main ────────────────────────────────────────────────────────────────────

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt()
        .with_target(false)
        .with_level(true)
        .init();

    info!("🚀 HYPE-Researcher startet...");

    let args: Vec<String> = std::env::args().collect();
    let reset_requested = args.iter().any(|arg| arg == "--reset");

    config::ensure_dirs()?;
    let db_path    = config::db_path();
    let probes_dir = config::probes_dir();
    let mut storage = Storage::init(db_path.to_str().unwrap())?;
    storage.log_status();

    // Sonden starten
    let mut l2_ws  = L2BookWs::new().await;
    let mut tr_ws  = TradesWs::new().await;
    let mut ctx_ws = AssetCtxWs::new().await;
    info!("📡 Alle 3 Sonden gestartet.");

    // Zustand
    let mut l2_last:  Option<L2Last>  = None;
    let mut ctx_last: Option<CtxLast> = None;

    // QuantumAnalyzer: OFI-Energy + Absorptionsdichte
    let quantum = QuantumAnalyzer::new(1000.0);

    // Kybernetischer Filter: lädt Priors aus probes.db, glättet live Messwerte
    let probes_db_path = probes_dir
        .join("probes.db")
        .to_str()
        .unwrap_or("data/probes/probes.db")
        .to_string();
    let mut state_mgr = hype::filters::StateManager::new(&probes_db_path);

    // ── mlofi Rolling Window (468ms) ─────────────────────────────────────────
    // Speichert (timestamp_ms, ofi_wert) der letzten MLOFI_WINDOW_MS Millisekunden.
    // Einträge älter als das Fenster werden verworfen.
    // mlofi_window = Durchschnitt aller Werte im Fenster (clamp [-1, 1])
    let mut ofi_window: VecDeque<(u64, f64)> = VecDeque::new();

    // Exponentiell geglättetes mlofi (Decay=0.1) — weiterhin für StateManager-Kompatibilität
    let mut mlofi_exp: f64 = 0.0;

    // ── Kalman: Oracle–Perpetual Spread ──────────────────────────────────────
    // Misst Divergenz zwischen Mark Price (Oracle) und Orderbook-Mid in bps.
    // Q=0.005: Oracle-Spread ändert sich langsam
    // R=2.0:   mark_px hat Latenz gegenüber Live-Mid
    let mut kalman_oracle: hype::filters::kalman::Kalman1D = hype::filters::kalman::Kalman1D::new(
        0.0,   // x: neutral
        1.0,   // p: initiale Unsicherheit
        0.005, // q: Prozessrauschen
        2.0,   // r: Messrauschen
    );
    // Letzter gefilterter Wert — für save_profile übergeben
    let mut filtered_oracle_spread: f64 = 0.0;

    // ── Simulation (Phase 4: Adaptive) ───────────────────────────────────────
    let config_path = "sim_config.toml";
    let sim_env: SimPersistence = if let Ok(content) = std::fs::read_to_string(config_path) {
        match toml::from_str::<SimPersistence>(&content) {
            Ok(env) => {
                if !reset_requested {
                    info!("📖 SimPersistence aus {} geladen (PnL: {:.3}bps)", config_path, env.state.realized_pnl);
                }
                env
            }
            Err(e) => {
                warn!("⚠️ SimConfig-Fehler: {} — nutze Defaults", e);
                SimPersistence { config: SimConfig::default(), state: SimState::default() }
            }
        }
    } else {
        if !reset_requested {
            info!("📝 Keine SimConfig gefunden — starte neu");
        }
        SimPersistence { config: SimConfig::default(), state: SimState::default() }
    };

    let mut sim_trader = SimTrader::new(sim_env.config, sim_env.state.clone());
    let mut reset_pending_size = false;

    if reset_requested {
        info!("[Sim] ♻️ NUCLEAR RESET: Alle Altlasten werden gelöscht (200 USD Start)");
        sim_trader.reset_all();
        sim_trader.config = SimConfig::default(); // Allianz-Priors (225s/270s)
        reset_pending_size = true;
    }
    let mut sim_trade_buffer: Vec<(f64, String)> = Vec::new();
    let mut sim_l2_window:   VecDeque<L2Row>     = VecDeque::with_capacity(50);
    let mut sim_feedback = FeedbackCollector::new(10); 
    
    // --- 10-Tick Price Window for Slope Calculation ---
    let mut price_history: VecDeque<f64> = VecDeque::with_capacity(10);

    // --- Circuit Breaker & Feedback Persistence ---
    let initial_pnl = sim_trader.realized_pnl;
    let mut is_stopped = false;

    // ── ProfileBuilder Initialisierung mit Persistenz ────────────────────────
    let mut builder = ProfileBuilder::new();
    builder.l2_update_count = sim_env.state.l2_update_count;
    builder.tick_count      = sim_env.state.tick_count;

    // Zähler (Session-basiert für Heartbeat-Log)
    let mut count_l2:  u64 = 0;
    let mut count_tr:  u64 = 0;
    let mut count_ctx: u64 = 0;

    // Probe-Trigger
    let mut last_probe_at_l2: u64 = 0;
    let mut probe_running = false;
    let (probe_done_tx, mut probe_done_rx) = tokio::sync::mpsc::channel::<()>(1);

    // Watchdog
    let mut wd_last_l2: u64 = 0;
    let mut wd_stale_s: u64 = 0;

    // --- Phase 15: Live Profile State ---
    let mut current_profile: Option<hype::profile_builder::HypeProfile> = None;

    // Ticks
    let mut heartbeat       = interval(Duration::from_secs(60));
    let mut micro_heartbeat = interval(Duration::from_secs(1));
    let mut watchdog        = interval(Duration::from_secs(10));
    heartbeat.tick().await;
    micro_heartbeat.tick().await;
    watchdog.tick().await;

    loop {
        tokio::select! {

            // ── Sonde 1: Orderbuch ────────────────────────────────────────────
            Some(event) = l2_ws.next() => {
                let snap = event.0;
                if snap.bids.is_empty() || snap.asks.is_empty() { continue; }

                let b1_px = snap.bids[0].price.to_f64().unwrap_or(0.0);
                let a1_px = snap.asks[0].price.to_f64().unwrap_or(0.0);
                let b1_sz = snap.bids[0].size.to_f64().unwrap_or(0.0);
                let a1_sz = snap.asks[0].size.to_f64().unwrap_or(0.0);
                if b1_px <= 0.0 { continue; }

                let ts = match validate(snap.timestamp as i64, Source::L2)? {
                    Some(t) => t,
                    None => { warn!("⚠️ L2: Timestamp verworfen."); continue; }
                };

                let new_bids: Vec<(f64, f64)> = snap.bids.iter()
                    .map(|l| (l.price.to_f64().unwrap_or(0.0), l.size.to_f64().unwrap_or(0.0)))
                    .collect();
                let new_asks: Vec<(f64, f64)> = snap.asks.iter()
                    .map(|l| (l.price.to_f64().unwrap_or(0.0), l.size.to_f64().unwrap_or(0.0)))
                    .collect();

                // Dubletten-Check
                if let Some(ref last) = l2_last {
                    if last.bids == new_bids && last.asks == new_asks { continue; }
                }

                // Kennzahlen
                let mid        = (b1_px + a1_px) / 2.0;
                let spread_bps = (a1_px - b1_px) / mid * 10_000.0;
                let dt         = match &l2_last {
                    Some(last) => (ts - last.ts_ms).max(1) as f64,
                    None       => 1.0,
                };
                let ofi        = quantum.calculate_energy_state(b1_sz, a1_sz, dt);
                let absorption = QuantumAnalyzer::absorption_from_levels(&new_bids, &new_asks);

                // --- SimTrader Integration (Phase 3) Prep ---
                let mut row_bids = [(0.0, 0.0); 20];
                let mut row_asks = [(0.0, 0.0); 20];
                for (i, b) in snap.bids.iter().take(20).enumerate() {
                    row_bids[i] = (b.size.to_f64().unwrap_or(0.0), b.price.to_f64().unwrap_or(0.0));
                }
                for (i, a) in snap.asks.iter().take(20).enumerate() {
                    row_asks[i] = (a.size.to_f64().unwrap_or(0.0), a.price.to_f64().unwrap_or(0.0));
                }
                let row = L2Row { timestamp: ts, bids: row_bids, asks: row_asks };
                sim_l2_window.push_back(row);
                if sim_l2_window.len() > 50 { sim_l2_window.pop_front(); }

                if let Err(e) = storage.write_l2(ts, mid, spread_bps, ofi, &new_bids, &new_asks) {
                    error!("❌ write_l2: {}", e);
                    continue;
                }

                builder.process_l2(spread_bps, ofi, absorption, ts);

                // ── mlofi Rolling Window 468ms ────────────────────────────────
                // ts ist i64 (ms), für Window-Arithmetik als u64 (ts >= 0 garantiert)
                let ts_u64 = ts as u64;

                // 1. Neuen OFI-Wert einschieben
                ofi_window.push_back((ts_u64, ofi));

                // 2. Veraltete Einträge (älter als MLOFI_WINDOW_MS) entfernen
                while ofi_window
                    .front()
                    .map_or(false, |&(front_ts, _)| ts_u64.saturating_sub(front_ts) > MLOFI_WINDOW_MS)
                {
                    ofi_window.pop_front();
                }

                // 3. Fensterdurchschnitt berechnen (normalisiert auf [-1, 1])
                let mlofi_window: f64 = if ofi_window.is_empty() {
                    0.0
                } else {
                    let sum: f64 = ofi_window.iter().map(|(_, v)| v).sum();
                    (sum / ofi_window.len() as f64).clamp(-1.0, 1.0)
                };

                // 4. Exponentiell geglättetes mlofi parallel weiterführen (StateManager-Fallback)
                mlofi_exp = mlofi_exp * (1.0 - MLOFI_DECAY) + ofi * MLOFI_DECAY;

                // ── Kybernetischer Filter ─────────────────────────────────────
                // mlofi_window (H1-Gewinner) treibt den Kalman-Input statt Single-Tick OFI.
                // Proxy: |mlofi_window| × spread/2 → Adverse-Selection-Schätzer in bps
                let ofi_proxy_bps = mlofi_window.abs() * spread_bps * 0.5;
                let filtered_adv_sel = state_mgr.tick_adverse_selection(ofi_proxy_bps);

                // ── Oracle–Perpetual Spread (Kalman gefiltert) ────────────────
                // mark_px aus letztem Context-Tick; 0.0 solange kein Ctx vorhanden.
                // > 0 → Mark > Mid (Upward-Druck), < 0 → Perp überhitzt
                if let Some(ref ctx) = ctx_last {
                    if ctx.mark_px > 0.0 && mid > 0.0 {
                        let raw = (ctx.mark_px - mid) / mid * 10_000.0;
                        filtered_oracle_spread = kalman_oracle.step(raw);
                    }
                }

                // --- SimTrader Integration (Phase 4) ---
                let integrity = book_integrity::analyze(sim_l2_window.make_contiguous());
                let mut sim_ghost_dir = match integrity.ghost_direction.as_str() {
                    "bid" => GhostDirection::Bid,
                    "ask" => GhostDirection::Ask,
                    _ => GhostDirection::Neutral,
                };
                // Ghost-Z Filter (Cybernetic Gate)
                if integrity.ghost_z < sim_trader.config.ghost_z_threshold {
                    sim_ghost_dir = GhostDirection::Neutral;
                }

                // --- Price Slope Calculation ---
                // --- Price Initializing & Reset Logic ---
                price_history.push_back(mid);
                if reset_pending_size && mid > 0.0 {
                    let size_200usd = (200.0 / mid * 100.0).round() / 100.0;
                    sim_trader.config.sim_size = size_200usd;
                    sim_trader.config.max_position = (size_200usd * 5.0).round(); // 5 Lots max
                    info!("[Sim] 🎯 Clean Start Size gesetzt: {:.2} HYPE (≈ 200 USD @ {:.2})", size_200usd, mid);
                    reset_pending_size = false;
                }
                if price_history.len() > 10 { price_history.pop_front(); }
                let slope = if price_history.len() >= 2 {
                    (mid - price_history.front().unwrap()) / price_history.len() as f64
                } else { 0.0 };

                if count_l2 % 100 == 0 {
                    current_profile = builder.try_generate_profile(
                        &storage.conn,
                        &state_mgr,
                        filtered_oracle_spread,
                    );
                    // --- Alliance Prior Sync ---
                    if let Some(ref p) = current_profile {
                        sim_trader.update_from_profile(p);
                    }
                }

                if !is_stopped {
                    // Oracle-Spread Gate: Spread leicht weiten wenn Perp stark von Oracle abweicht.
                    // Schwelle 0.5 bps ≈ ~2× avg_spread von HYPE (0.29 bps).
                    let oracle_spread_penalty = (filtered_oracle_spread.abs() - 0.5).max(0.0) * 0.1;
                    let spread_adjusted = spread_bps + oracle_spread_penalty;

                    sim_trader.on_tick(
                        mid,
                        spread_adjusted,
                        filtered_adv_sel,
                        sim_ghost_dir,
                        &sim_trade_buffer,
                        ts as u64,
                        slope,
                        current_profile.as_ref(),
                    );

                    // ── REAL-TIME CIRCUIT BREAKER (Phase 12) ──
                    let session_pnl = sim_trader.realized_pnl - initial_pnl;
                    if session_pnl < -sim_trader.config.max_loss_bps_session {
                        if !is_stopped {
                            error!("🚨 EMERGENCY STOP: Circuit Breaker triggered at {:.3}bps!", session_pnl);
                            is_stopped = true;
                        }
                    }
                }
                sim_trade_buffer.clear();

                if count_l2 % 100 == 0 && count_l2 > 0 {
                    info!(
                        "🧠 Kalman AdvSel: raw={:.3} → filtered={:.3} bps (gain={:.3}) \
                         | mlofi_win={:.4} exp={:.4} win_len={}",
                        ofi_proxy_bps,
                        filtered_adv_sel,
                        state_mgr.adv_sel_filter.p
                            / (state_mgr.adv_sel_filter.p + state_mgr.adv_sel_filter.r),
                        mlofi_window,
                        mlofi_exp,
                        ofi_window.len(),
                    );
                }

                l2_last = Some(L2Last { bids: new_bids, asks: new_asks, ts_ms: ts });
                count_l2 += 1;

                // ── Probe-Trigger: datenbasiert ───────────────────────────────
                if !probe_running
                    && count_l2 >= PROBE_RETRIGGER_ROWS
                    && count_l2 - last_probe_at_l2 >= PROBE_RETRIGGER_ROWS
                {
                    last_probe_at_l2 = count_l2;
                    probe_running    = true;

                    let pdb  = probes_db_path.clone();
                    let rows = count_l2;
                    let tx   = probe_done_tx.clone();

                    info!("🔬 Probe-Trigger: {} neue L2-Rows → starte Probe Suite …",
                        PROBE_RETRIGGER_ROWS);
                    tokio::task::spawn_blocking(move || {
                        hype::probe_suite::run_embedded(&pdb, rows);
                        let _ = tx.blocking_send(());
                    });
                }
            }

            // ── Probe fertig → Priors neu laden ──────────────────────────────
            Some(()) = probe_done_rx.recv() => {
                probe_running = false;
                let updated = state_mgr.reload_priors(&probes_db_path);
                if updated {
                    info!("🔄 Kalman-Priors aus probes.db neu geladen");
                } else {
                    info!("✅ Probe abgeschlossen — Priors unverändert");
                }
            }

            // ── Sonde 2: Trades ───────────────────────────────────────────────
            Some(events) = tr_ws.next() => {
                for ev in events {
                    let ts = match validate(ev.timestamp as i64, Source::Trade)? {
                        Some(t) => t,
                        None => continue,
                    };
                    let price = ev.price.to_f64().unwrap_or(0.0);
                    let size  = ev.size.to_f64().unwrap_or(0.0);
                    if price == 0.0 || size == 0.0 { continue; }

                    if let Err(e) = storage.write_trade(ts, ev.side.as_str(), price, size, &ev.trade_id) {
                        error!("❌ write_trade: {}", e);
                        continue;
                    }

                    sim_trade_buffer.push((price, ev.side.as_str().to_string()));

                    builder.process_trade(ts);
                    count_tr += 1;
                }
            }

            // ── Sonde 3: Context ──────────────────────────────────────────────
            Some(ev) = ctx_ws.next() => {
                let ts = match validate(ev.timestamp as i64, Source::Ctx)? {
                    Some(t) => t,
                    None => continue,
                };
                let mark_px = ev.mark_px.to_f64().unwrap_or(0.0);
                let fr      = ev.funding_rate.to_f64().unwrap_or(0.0);
                let oi      = ev.open_interest.to_f64().unwrap_or(0.0);
                let vlm     = ev.day_volume.to_f64().unwrap_or(0.0);

                let changed = match &ctx_last {
                    None => true,
                    Some(last) =>
                        (last.mark_px       - mark_px).abs() > f64::EPSILON ||
                        (last.funding_rate  - fr).abs()      > f64::EPSILON ||
                        (last.open_interest - oi).abs()      > f64::EPSILON,
                };
                if !changed { continue; }

                if let Err(e) = storage.write_ctx(ts, mark_px, fr, oi, vlm) {
                    error!("❌ write_ctx: {}", e);
                    continue;
                }

                ctx_last = Some(CtxLast { mark_px, funding_rate: fr, open_interest: oi });
                count_ctx += 1;
            }

            // ── Heartbeat: 60s Status + Profil-Save-Versuch ───────────────────
            _ = heartbeat.tick() => {
                info!(
                    "💓 L2:{} | Trades:{} | Ctx:{} | Builder: L2={} TR={} | Probe: {}",
                    count_l2, count_tr, count_ctx,
                    builder.l2_update_count, builder.tick_count,
                    if probe_running { "🔬 läuft" } else { "✅ idle" }
                );
                storage.log_status();
                sim_trader.log_summary();

                // --- Kybernetik: Feedback-Loop (Temporär deaktiviert bis Tau-Fix stabil) ---
                /*
                let delta = sim_feedback.evaluate(&sim_trader);
                if let Some(d) = delta {
                    sim_trader.apply_delta(d);
                }
                */

                // Persistence speichern (immer beim HB, um State aktuell zu halten)
                let env = SimPersistence {
                    config: sim_trader.config.clone(),
                    state:  sim_trader.get_state(builder.l2_update_count, builder.tick_count),
                };
                if let Ok(toml_str) = toml::to_string_pretty(&env) {
                    let _ = std::fs::write(config_path, toml_str);
                    info!("💾 SimPersistence aktualisiert (State + Config)");
                }

                // Log-Summary bleibt im 60s HB für langfristige Übersicht
                sim_trader.log_summary();

                // ── Real-Time Circuit Breaker (Moved to loop) ──

                // KEIN reset_counters() mehr — sim_feedback.rs rechnet jetzt mit Deltas!

                let now_ms = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap_or_default()
                    .as_millis() as i64;

                match builder.save_profile(
                    probes_dir.to_str().unwrap_or("data/probes"),
                    now_ms,
                    &mut storage,
                    &state_mgr,
                    filtered_oracle_spread,
                ) {
                    Ok(true)  => {},
                    Ok(false) => {
                        if builder.l2_update_count < 5_000 {
                            info!(
                                "⏳ Profil-Schwelle noch nicht erreicht: {}/5000 L2-Rows",
                                builder.l2_update_count
                            );
                        }
                    }
                    Err(e) => warn!("⚠️ Profil-Fehler: {}", e),
                }
            }

            // ── Watchdog: alle 10s ────────────────────────────────────────────
            _ = watchdog.tick() => {
                if count_l2 == wd_last_l2 {
                    wd_stale_s += 10;
                    if wd_stale_s >= 60 {
                        warn!("🚨 WATCHDOG: Keine neuen L2-Daten seit {}s.", wd_stale_s);
                    }
                } else {
                    wd_last_l2 = count_l2;
                    wd_stale_s = 0;
                }
            }

            // ── Micro-Heartbeat: 1s Emergency Feedback + 5s Dashboard Export ───────────────────
            _ = micro_heartbeat.tick() => {
                if !is_stopped {
                    if let Some(delta) = sim_feedback.evaluate_emergency(&sim_trader) {
                        sim_trader.apply_delta(delta);
                    }
                }

                // ── Phase 14: Fast Dashboard Export (alle 5 Sekunden) ──
                if count_l2 % 15 == 0 { // ~15 Ticks ≈ 5s bei HYPE-Takt
                    let history_path = "data/sim_history.json";
                    let mut history: Vec<SimHistoryEntry> = if let Ok(content) = std::fs::read_to_string(history_path) {
                        serde_json::from_str(&content).unwrap_or_default()
                    } else {
                        Vec::new()
                    };

                    let total_ticks = sim_trader.ticks_quoted + sim_trader.ticks_skipped_gate + sim_trader.ticks_skipped_cap;
                    let gate_ratio = if total_ticks > 0 { sim_trader.ticks_skipped_gate as f64 / total_ticks as f64 } else { 0.0 };
                    let current_mark_px = ctx_last.as_ref().map(|c| c.mark_px).unwrap_or(0.0);

                    history.push(SimHistoryEntry {
                        timestamp: std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_secs(),
                        realized_pnl: sim_trader.realized_pnl,
                        unrealized_pnl: sim_trader.unrealized_pnl,
                        position: sim_trader.position,
                        fills: sim_trader.total_fills,
                        gate_ratio,
                        mark_px: current_mark_px,
                    });

                    if history.len() > 1000 { history.drain(0..history.len() - 1000); }

                    if let Ok(json_str) = serde_json::to_string(&history) {
                        let _ = std::fs::write(history_path, &json_str);
                        let js_content = format!("window.SIM_HISTORY = {};", json_str);
                        let _ = std::fs::write("data/sim_history.js", js_content);
                    }
                }
            }

            // ── Graceful Shutdown: Ctrl+C ─────────────────────────────────────
            _ = tokio::signal::ctrl_c() => {
                info!("🛑 Ctrl+C empfangen — initiate Graceful Shutdown...");
                
                // Finaler SimPersistence-Save
                let env = SimPersistence {
                    config: sim_trader.config.clone(),
                    state:  sim_trader.get_state(builder.l2_update_count, builder.tick_count),
                };
                if let Ok(toml_str) = toml::to_string_pretty(&env) {
                    let _ = std::fs::write(config_path, toml_str);
                    info!("💾 Final SimPersistence save complete (Progress: {}/5000 Rows).", builder.l2_update_count);
                }

                info!("📊 Finale Session-Stats: L2:{} | Trades:{} | Ctx:{}", count_l2, count_tr, count_ctx);
                if probe_running {
                    warn!("⚠️ Probe Suite läuft noch — warte auf Abschluss …");
                    let _ = probe_done_rx.recv().await;
                }
                storage.log_status();
                info!("👋 HYPE-Bot beendet sich sauber.");
                break;
            }

        } // tokio::select!
    } // loop

    info!("✅ Sauber beendet.");
    Ok(())
}
