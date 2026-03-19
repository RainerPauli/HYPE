// HYPE/src/main.rs — v7: Modular Orchestrator
use tracing::{info, warn, error};
use std::time::Duration;
use tokio::time::interval;

use hype::config::static_config::HypeProfile;
use hype::config::live_params::LiveParams;
use hype::config;
use hype::storage::Storage;
use hype::ws_l2book::L2BookWs;
use hype::ws_trades::TradesWs;
use hype::ws_asset_ctx::AssetCtxWs;
use hype::analyzers::quantum_heatmap::QuantumAnalyzer;
use hype::filters::StateManager;
use hype::execution::{SimConfig, SimState, SimTrader};
use hype::session::{SessionState, WatchdogState};
use hype::config::profile_builder::ProfileBuilder;
use hype::analyzers::book_integrity;
use hype::GhostDirection;
use hype::handlers::{process_l2_event, process_trade_event, process_ctx_event};

use serde::{Deserialize, Serialize};
use hype::execution::FeedbackCollector;

#[derive(Serialize, Deserialize)]
struct SimPersistence {
    config: SimConfig,
    state: SimState,
}
#[tokio::main]
async fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt().with_target(false).with_level(true).init();
    info!("🚀 HYPE-Researcher v7 (Modular) startet...");

    let args: Vec<String> = std::env::args().collect();
    let reset_requested = args.iter().any(|arg| arg == "--reset");

    config::ensure_dirs()?;

    let config_path = "sim_config.toml";
    if reset_requested {
        info!("♻️ Reset requested: Clearing simulation state (Clean Slate)...");
        let _ = std::fs::remove_file(config_path);
    }

    let _live_params = LiveParams::load("data/probes/live_params.json").unwrap_or_else(|_| LiveParams::bootstrap("HYPE"));

    let db_path = config::db_path();
    let probes_dir = config::probes_dir();
    let mut storage = Storage::init(db_path.to_str().unwrap())?;
    storage.log_status();

    let mut l2_ws = L2BookWs::new().await;
    let mut tr_ws = TradesWs::new().await;
    let mut ctx_ws = AssetCtxWs::new().await;
    info!("📡 Alle 3 Sonden gestartet.");

    let quantum = QuantumAnalyzer::new(1000.0);
    let probes_db_path = probes_dir.join("probes.db").to_str().unwrap().to_string();
    let mut state_mgr = StateManager::new(&probes_db_path);

    let sim_env: SimPersistence = if reset_requested {
        SimPersistence { config: SimConfig::default(), state: SimState::default() }
    } else {
        std::fs::read_to_string(config_path)
            .ok().and_then(|c| toml::from_str(&c).ok())
            .unwrap_or_else(|| SimPersistence { config: SimConfig::default(), state: SimState::default() })
    };

    let mut sim_trader = SimTrader::new(sim_env.config, sim_env.state.clone());
    let mut session = SessionState::with_initial_pnl(sim_trader.realized_pnl);
    let mut watchdog = WatchdogState::new();
    let mut builder = ProfileBuilder::new(&probes_db_path);
    builder.l2_update_count = sim_env.state.l2_update_count;
    builder.tick_count = sim_env.state.tick_count;

    let mut sim_trade_buffer: Vec<(f64, String)> = Vec::new();
    let mut sim_feedback = FeedbackCollector::new(10);
    let mut current_profile: Option<HypeProfile> = None;
    let mut probe_running = false;
    let (probe_done_tx, mut probe_done_rx) = tokio::sync::mpsc::channel::<()>(1);

    let mut heartbeat = interval(Duration::from_secs(60));
    let mut micro_heartbeat = interval(Duration::from_secs(1));
    let mut watchdog_timer = interval(Duration::from_secs(10));
    let mut training_heartbeat = interval(Duration::from_secs(3600));

    loop {
        tokio::select! {
            Some(event) = l2_ws.next() => {
                let snap = event.0;
                if let Some(result) = process_l2_event(&snap, &mut session, &quantum, &mut storage, &mut builder, 468, 0.1) {
                    let mlofi_window = session.windows.mlofi_window();
                    let slope = session.windows.price_slope();
                    session.windows.push_price(result.mid);

                    if session.counters.count_l2 % 100 == 0 {
                        current_profile = builder.try_generate_profile(&storage.conn, 0.0);
                        if let Some(ref p) = current_profile { sim_trader.update_from_profile(p); }
                    }

                    if !session.flags.is_stopped {
                        let integrity = book_integrity::analyze(session.windows.sim_l2_window.make_contiguous());
                        let ghost_dir = GhostDirection::from_str(&integrity.ghost_direction);
                        let filtered_adv_sel = state_mgr.tick_adverse_selection(mlofi_window.abs() * result.spread_bps * 0.5);

                        sim_trader.on_tick(result.mid, result.spread_bps, filtered_adv_sel, ghost_dir, &sim_trade_buffer, result.ts as u64, slope, current_profile.as_ref());

                        if session.session_pnl(sim_trader.realized_pnl) < -sim_trader.config.max_loss_bps_session {
                            session.trigger_circuit_breaker();
                            error!("🚨 CIRCUIT BREAKER triggered!");
                        }
                    }
                    sim_trade_buffer.clear();

                    if session.increment_l2(5000) {
                        probe_running = true;
                        let pdb = probes_db_path.clone();
                        let rows = session.counters.count_l2;
                        let tx = probe_done_tx.clone();
                        tokio::task::spawn_blocking(move || {
                            hype::probe_suite::run_embedded(&pdb, rows);
                            let _ = tx.blocking_send(());
                        });
                    }
                }
            }
            Some(()) = probe_done_rx.recv() => {
                probe_running = false;
                session.flags.probe_running = false;
                if state_mgr.reload_priors(&probes_db_path) {
                    info!("🔄 Kalman-Priors neu geladen");
                }
                if sim_trader.position.abs() < 0.01 {
                    builder.refresh_weights(&probes_db_path);
                    info!("🧠 Training Cycle: Weights Refreshed");
                }
            }
            Some(events) = tr_ws.next() => {
                process_trade_event(&events, &mut session, &mut storage, &mut builder, &mut sim_trade_buffer);
            }
            Some(ev) = ctx_ws.next() => {
                process_ctx_event(&ev, &mut session, &mut storage);
            }
            _ = heartbeat.tick() => {
                info!("{}", session.to_heartbeat_string(builder.l2_update_count, builder.tick_count));
                storage.log_status();
                sim_trader.log_summary();
                let env = SimPersistence { config: sim_trader.config.clone(), state: sim_trader.get_state(builder.l2_update_count, builder.tick_count) };
                let _ = std::fs::write(config_path, toml::to_string_pretty(&env).unwrap_or_default());
            }
            _ = watchdog_timer.tick() => {
                if let Some(warning) = watchdog.check(session.counters.count_l2, 60) {
                    warn!("{}", warning);
                }
            }
            _ = micro_heartbeat.tick() => {
                if !session.flags.is_stopped {
                    if let Some(delta) = sim_feedback.evaluate_emergency(&sim_trader) {
                        sim_trader.apply_delta(delta);
                    }
                }
            }
            _ = training_heartbeat.tick() => {
                if sim_trader.position.abs() < 0.01 {
                    builder.refresh_weights(&probes_db_path);
                    info!("🧠 Training Cycle: Periodic Refresh");
                }
            }
            _ = tokio::signal::ctrl_c() => {
                info!("🛑 Graceful Shutdown...");
                let env = SimPersistence { config: sim_trader.config.clone(), state: sim_trader.get_state(builder.l2_update_count, builder.tick_count) };
                let _ = std::fs::write(config_path, toml::to_string_pretty(&env).unwrap_or_default());
                if probe_running {
                    let _ = tokio::time::timeout(Duration::from_secs(10), probe_done_rx.recv()).await;
                }
                break;
            }
        }
    }
    info!("✅ Sauber beendet.");
    Ok(())
}