use hype::execution::{SimTrader, SimConfig, SimState};
use hype::GhostDirection;
use hype::config::profile_builder::ProfileBuilder;
use hype::analyzers::quantum_heatmap::QuantumAnalyzer;
use hype::analyzers::l2book_analyzer::L2Row;
use hype::config;
use rusqlite::Connection;
use tracing::{info, warn, Level};
use tracing_subscriber::FmtSubscriber;

use hype::storage::{self, CorrelationWeights};
use hype::config::live_params::LiveParams;

#[derive(Default, Clone)]
struct TradeContext {
    z_velocity: f64,
    regime_osc: f64,
    kalman_p:   f64,
    vpin:       f64,
    informed_pressure: f64,
    pnl:        f64,
}

fn main() -> anyhow::Result<()> {
    FmtSubscriber::builder().with_max_level(Level::INFO).init();

    info!("🧪 HYPE Profit-Audit: Classic vs. Cybernetic (v2.4.3 Hardened)");

    let db_path = config::db_path();
    let conn = Connection::open(db_path)?;
    
    // 1. Daten laden (letzte 100.000 Ticks)
    info!("📂 Lade historische Ticks aus DB...");
    let mut sql = "SELECT timestamp, mid, spread_bps, ofi".to_string();
    for i in 1..=20 { sql.push_str(&format!(", b{i}_px, b{i}_sz")); }
    for i in 1..=20 { sql.push_str(&format!(", a{i}_px, a{i}_sz")); }
    sql.push_str(" FROM l2_book ORDER BY timestamp DESC LIMIT 100000");

    let mut stmt = conn.prepare(&sql)?;
    let mut rows: Vec<L2Row> = stmt.query_map([], |row| {
        let mut bids = [(0.0, 0.0); 20];
        let mut asks = [(0.0, 0.0); 20];
        
        let mut col = 4; // Start nach ofi
        for i in 0..20 {
            let px: f64 = row.get(col)?;
            let sz: f64 = row.get(col+1)?;
            bids[i] = (sz, px); // (size, price)
            col += 2;
        }
        for i in 0..20 {
            let px: f64 = row.get(col)?;
            let sz: f64 = row.get(col+1)?;
            asks[i] = (sz, px); // (size, price)
            col += 2;
        }

        Ok(L2Row {
            timestamp: row.get(0)?,
            bids,
            asks,
        })
    })?.filter_map(|r| r.ok()).collect();
    rows.reverse(); // Chronologische Reihenfolge

    if rows.is_empty() {
        return Err(anyhow::anyhow!("Keine Daten in DB gefunden."));
    }

    let start_ts = rows[0].timestamp;
    let end_ts = rows.last().unwrap().timestamp;
    let args: Vec<String> = std::env::args().collect(); // Added this line
    let _reset_requested = args.iter().any(|arg| arg == "--reset"); // Added this line
    let duration_secs = (end_ts - start_ts) / 1000;
    info!("📊 Audit-Zeitspanne: {}s ({} Ticks)", duration_secs, rows.len());

    // Trades laden
    let mut stmt_tr = conn.prepare(
        "SELECT timestamp, price, side, size FROM trades WHERE timestamp BETWEEN ? AND ?"
    )?;
    let trade_rows: Vec<(u64, f64, String, f64)> = stmt_tr.query_map([start_ts, end_ts], |row| {
        Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?))
    })?.filter_map(|r| r.ok()).collect();
    info!("📈 {} Trades gefunden.", trade_rows.len());

    // 2. Setup Trader
    let mut config_classic = SimConfig::default();
    config_classic.spread_multiplier = 1.5; 
    
    let config_cyber = SimConfig::default();

    let mut trader_classic = SimTrader::new(config_classic, SimState::default());
    let mut trader_cyber = SimTrader::new(config_cyber, SimState::default());
    
    let probes_db_path = config::probes_dir().join("probes.db");
    let probes_db_str = probes_db_path.to_str().unwrap_or("probes.db");
    let mut builder = ProfileBuilder::new(probes_db_str);
    let _live_params = LiveParams::load("data/probes/live_params.json").unwrap_or_else(|_| LiveParams::bootstrap("HYPE"));
    let quantum = QuantumAnalyzer::new(100.0);
    let mut state_mgr = hype::filters::StateManager::new(probes_db_str);
    
    let mut last_ts: Option<u64> = None;
    let mut trade_idx = 0;
    let mut tick_count = 0;
    let mut current_p: Option<hype::config::static_config::HypeProfile> = None;

    let mut trade_contexts: Vec<TradeContext> = Vec::new();
    let mut last_total_fills = 0;
    let mut last_pnl = 0.0;
    let mut current_entry_factors = (0.0, 0.0, 0.0);
    
    // 3. Simulation Loop
    info!("🚀 Starte Replay...");
    for l2 in &rows {
        tick_count += 1;
        let mid = (l2.bids[0].1 + l2.asks[0].1) / 2.0;
        let spread_bps = (l2.asks[0].1 - l2.bids[0].1) / mid * 10_000.0;
        let ts_u64 = l2.timestamp as u64;

        let dt = match last_ts {
            Some(last) => (ts_u64 - last).max(1) as f64,
            None => 1.0,
        };
        let (b1_sz, _b1_px) = l2.bids[0];
        let (a1_sz, _a1_px) = l2.asks[0];
        let ofi = quantum.calculate_energy_state(b1_sz, a1_sz, dt);
        
        let mut bids_vec = Vec::new();
        let mut asks_vec = Vec::new();
        for i in 0..20 {
            bids_vec.push(l2.bids[i]);
            asks_vec.push(l2.asks[i]);
        }
        let absorption = QuantumAnalyzer::absorption_from_levels(&bids_vec, &asks_vec);
        
        let _ = absorption; // Wird im builder momentan nicht gespeichert
        builder.process_l2(spread_bps, ofi, ts_u64);
        last_ts = Some(ts_u64);

        let mut current_trades = Vec::new();
        while trade_idx < trade_rows.len() && trade_rows[trade_idx].0 < ts_u64 + 100 {
            let (tr_ts, tr_px, tr_side, tr_sz) = &trade_rows[trade_idx];
            if *tr_ts >= ts_u64 {
                let is_buy = matches!(tr_side.as_str(), "B");
                builder.process_trade(*tr_px, *tr_sz, is_buy); 
                current_trades.push((*tr_px, tr_side.clone()));
            }
            trade_idx += 1;
        }

        // --- Phase 24.1: Cybernetic Input Synchronization ---
        let proxy_bps = ofi * spread_bps * 0.5;
        let filtered_adv_sel = state_mgr.tick_adverse_selection(proxy_bps);
        
        // Ghost Direction Mapping
        let ghost_dir = if let Some(p) = &current_p {
            match p.ghost_direction.as_str() {
                "bid" => GhostDirection::Bid,
                "ask" => GhostDirection::Ask,
                _ => GhostDirection::Neutral,
            }
        } else {
            GhostDirection::Neutral
        };

        trader_classic.on_tick(
            mid, spread_bps, 1.0, GhostDirection::Neutral, 
            &current_trades, ts_u64, 0.0, None
        );

        if tick_count % 100 == 0 || current_p.is_none() {
            if let Some(p) = builder.try_generate_profile(&conn, 0.0) {
                current_p = Some(p);
            }
        }
        
        if trader_cyber.position == 0.0 {
            if let Some(p) = &current_p {
                current_entry_factors = (p.z_velocity, p.oscillatory_probability, p.kalman_p);
            }
        }

        trader_cyber.on_tick(
            mid, spread_bps, filtered_adv_sel, ghost_dir,
            &current_trades, ts_u64, 0.0, current_p.as_ref()
        );

        // --- Cyber-Status Periodic Logging ---
        if tick_count % 1000 == 0 {
            if let Some(p) = &current_p {
                let oc = trader_cyber.oc_monitor.oc_ratio();
                info!(
                    "🧬 Cyber-Status | Regime: {:>10} | Z-Calc: {:.3} | G-Thresh: {:.2} | OC-Ratio: {:.2}",
                    p.regime_label, p.hype_composite_z, trader_cyber.config.ghost_z_threshold, oc
                );
            }
        }

        if trader_cyber.total_fills > last_total_fills {
            if trader_cyber.position == 0.0 {
                let trade_pnl = trader_cyber.realized_pnl - last_pnl;
                trade_contexts.push(TradeContext {
                    z_velocity: current_entry_factors.0,
                    regime_osc: current_entry_factors.1,
                    kalman_p:   current_entry_factors.2,
                    vpin:       current_p.as_ref().map(|p| p.vpin).unwrap_or(0.0),
                    informed_pressure: current_p.as_ref().map(|p| p.informed_trade_pressure).unwrap_or(0.0),
                    pnl:        trade_pnl,
                });
                last_pnl = trader_cyber.realized_pnl;
            }
            last_total_fills = trader_cyber.total_fills;
        }
    }

    // 4. Report
    println!("\n{}", "═".repeat(60));
    println!("      🏁 AUDIT ERGEBNIS (Letzte 100.000 Ticks) 🏁");
    println!("{}", "─".repeat(60));
    println!("Metrik              │ Classic (v0.1.1) │ Cybernetic (v2.4.1)");
    println!("{}", "─".repeat(60));
    
    println!("Net PnL (bps)       │ {:>15.3} │ {:>18.3}", trader_classic.realized_pnl, trader_cyber.realized_pnl);
    println!("Total Fills         │ {:>15} │ {:>18}", trader_classic.total_fills, trader_cyber.total_fills);
    println!("Ticks Quoted        │ {:>15} │ {:>18}", trader_classic.ticks_quoted, trader_cyber.ticks_quoted);
    
    let eff_classic = if trader_classic.cumulative_max_unrealized > 0.0 { trader_classic.realized_pnl / trader_classic.cumulative_max_unrealized * 100.0 } else { 0.0 };
    let eff_cyber = if trader_cyber.cumulative_max_unrealized > 0.0 { trader_cyber.realized_pnl / trader_cyber.cumulative_max_unrealized * 100.0 } else { 0.0 };
    println!("PnL Efficiency (%)  │ {:>15.1} │ {:>18.1}", eff_classic, eff_cyber);

    println!("{}", "─".repeat(60));
    
    println!("🧪 FACTOR CORRELATION (v2.4.1 EXPANDED)");
    println!("Factor         │ Corr (PnL) │ Weight │ Proposal");
    println!("{}", "─".repeat(45));

    let total_n = trade_contexts.len();
    
    // --- Phase 24.1: Outlier Rejection (IQR) ---
    let mut pnl_values: Vec<f64> = trade_contexts.iter().map(|c| c.pnl).collect();
    pnl_values.sort_by(|a, b| a.partial_cmp(b).unwrap());
    
    let (q1, q3) = if !pnl_values.is_empty() {
        (pnl_values[total_n / 4], pnl_values[total_n * 3 / 4])
    } else { (0.0, 0.0) };
    let iqr = q3 - q1;
    let (min_pnl, max_pnl) = (q1 - 2.5 * iqr, q3 + 2.5 * iqr);

    let trade_contexts_clean: Vec<TradeContext> = trade_contexts.into_iter()
        .filter(|c| c.pnl >= min_pnl && c.pnl <= max_pnl)
        .collect();
    
    let n = trade_contexts_clean.len() as f64;
    let mut final_corrs = (0.0, 0.0, 0.0, 0.0, 0.0); // regime, kalman, velocity, vpin, inf_pres

    if n > 5.0 {
        let factors: Vec<(&str, f64, fn(&TradeContext) -> f64)> = vec![
            ("Z-Velocity ", 0.3, |c: &TradeContext| c.z_velocity),
            ("Regime (Osc)", 0.3, |c: &TradeContext| c.regime_osc),
            ("Kalman (Var)", 0.2, |c: &TradeContext| c.kalman_p),
            ("VPIN       ", 0.1, |c: &TradeContext| c.vpin),
            ("Inf-Press  ", 0.1, |c: &TradeContext| c.informed_pressure),
        ];

        for (name, weight, get_val) in factors {
            let avg_x = trade_contexts_clean.iter().map(|c| get_val(c)).sum::<f64>() / n;
            let avg_y = trade_contexts_clean.iter().map(|c| c.pnl).sum::<f64>() / n;
            
            let mut num = 0.0;
            let mut den_x = 0.0;
            let mut den_y = 0.0;
            
            for c in &trade_contexts_clean {
                let dx = get_val(c) - avg_x;
                let dy = c.pnl - avg_y;
                num += dx * dy;
                den_x += dx * dx;
                den_y += dy * dy;
            }
            
            let corr = if den_x > 0.0 && den_y > 0.0 { num / (den_x * den_y).sqrt() } else { 0.0 };
            let prop = (weight + corr * 0.1).clamp(0.1, 0.6);
            println!("{} │ {:>10.2} │ {:>6.1} │ {:>8.1}", name, corr, weight, prop);

            match name {
                "Regime (Osc)" => final_corrs.0 = corr,
                "Kalman (Var)" => final_corrs.1 = corr,
                "Z-Velocity "  => final_corrs.2 = corr,
                "VPIN       "  => final_corrs.3 = corr,
                "Inf-Press  "  => final_corrs.4 = corr,
                _ => {}
            }
        }

        // --- Phase 24.2: Persist Correlation Weights (Expanded) ---
        let weights = CorrelationWeights {
            regime_corr:   final_corrs.0,
            kalman_corr:   final_corrs.1,
            velocity_corr: final_corrs.2,
            vpin_corr:     final_corrs.3,
            inf_pres_corr: final_corrs.4,
            num_trades:    trade_contexts_clean.len(),
            timestamp:     std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_secs(),
        };
        if let Err(e) = storage::save_weights(&weights) {
            warn!("⚠️ Failed to save autonomous weights: {}", e);
        } else {
            info!("🧠 Autonomous Weights persisted to data/weights_config.json");
        }
    } else {
        println!("(Not enough trades for correlation analysis)");
    }
    
    let gain = trader_cyber.realized_pnl - trader_classic.realized_pnl;
    println!("{}", "─".repeat(60));
    println!("🔥 PROFIT ALPHA: {:+.3} bps ({:+.1}%)", gain, (gain / trader_classic.realized_pnl.abs().max(1.0)) * 100.0);
    
    Ok(())
}
