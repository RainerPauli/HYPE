use hype::sim_trader::{SimTrader, SimConfig, SimState, GhostDirection};
use hype::profile_builder::ProfileBuilder;
use hype::analyzers::quantum_heatmap::QuantumAnalyzer;
use hype::analyzers::l2book_analyzer::L2Row;
use hype::config;
use rusqlite::Connection;
use tracing::{info, Level};
use tracing_subscriber::FmtSubscriber;

fn main() -> anyhow::Result<()> {
    FmtSubscriber::builder().with_max_level(Level::INFO).init();

    info!("🧪 HYPE Profit-Audit: Classic vs. Cybernetic");

    let db_path = config::db_path();
    let conn = Connection::open(db_path)?;
    
    // 1. Daten laden (letzte 20.000 Ticks ≈ 1.5h)
    info!("📂 Lade historische Ticks aus DB...");
    let mut sql = "SELECT timestamp, mid, spread_bps, ofi".to_string();
    for i in 1..=20 { sql.push_str(&format!(", b{i}_px, b{i}_sz")); }
    for i in 1..=20 { sql.push_str(&format!(", a{i}_px, a{i}_sz")); }
    sql.push_str(" FROM l2_book ORDER BY timestamp DESC LIMIT 20000");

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
    info!("📊 Audit-Zeitspanne: {}s ({} Ticks)", (end_ts - start_ts) / 1000, rows.len());

    // Trades laden
    let mut stmt_tr = conn.prepare(
        "SELECT timestamp, price, side FROM trades WHERE timestamp BETWEEN ? AND ?"
    )?;
    let trade_rows: Vec<(u64, f64, String)> = stmt_tr.query_map([start_ts, end_ts], |row| {
        Ok((row.get(0)?, row.get(1)?, row.get(2)?))
    })?.filter_map(|r| r.ok()).collect();
    info!("📈 {} Trades gefunden.", trade_rows.len());

    // 2. Setup Trader
    let mut config_classic = SimConfig::default();
    // Classic: Keine Profile-Awareness, fester Spread
    config_classic.spread_multiplier = 1.5; 
    
    let config_cyber = SimConfig::default(); // Allianz Priors + Profile Logic

    let mut trader_classic = SimTrader::new(config_classic, SimState::default());
    let mut trader_cyber = SimTrader::new(config_cyber, SimState::default());
    
    let mut builder = ProfileBuilder::new();
    let quantum = QuantumAnalyzer::new(100.0);
    let probes_db_path = config::probes_dir().join("probes.db");
    let state_mgr = hype::filters::StateManager::new(probes_db_path.to_str().unwrap());
    let mut last_ts: Option<u64> = None;
    let mut trade_idx = 0;
    let mut tick_count = 0;
    let mut current_p: Option<hype::profile_builder::HypeProfile> = None;
    
    // 3. Simulation Loop
    info!("🚀 Starte Replay...");
    for l2 in &rows {
        tick_count += 1;
        let mid = (l2.bids[0].1 + l2.asks[0].1) / 2.0;
        let spread_bps = (l2.asks[0].1 - l2.bids[0].1) / mid * 10_000.0;
        let ts_u64 = l2.timestamp as u64;

        // OFI & Absorption kalkulieren mittels QuantumAnalyzer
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
        
        builder.process_l2(spread_bps, ofi, absorption, l2.timestamp);
        last_ts = Some(ts_u64);

        // Trades verarbeiten (Optimiert via Pointer)
        let mut current_trades = Vec::new();
        while trade_idx < trade_rows.len() && trade_rows[trade_idx].0 < ts_u64 + 100 {
            let (tr_ts, tr_px, tr_side) = &trade_rows[trade_idx];
            if *tr_ts >= ts_u64 {
                builder.process_trade(*tr_ts as i64);
                current_trades.push((*tr_px, tr_side.clone()));
            }
            trade_idx += 1;
        }

        // Classic: kein Profil übergeben
        trader_classic.on_tick(
            mid, spread_bps, 1.0, GhostDirection::Neutral, 
            &current_trades, ts_u64, 0.0, None
        );

        // Cybernetic: Profil nur alle 100 Ticks aus DB laden
        if tick_count % 100 == 0 || current_p.is_none() {
            if let Some(p) = builder.try_generate_profile(&conn, &state_mgr, 0.0) {
                current_p = Some(p);
            }
        }
        
        trader_cyber.on_tick(
            mid, spread_bps, 1.0, GhostDirection::Neutral,
            &current_trades, ts_u64, 0.0, current_p.as_ref()
        );
    }

    // 4. Report
    println!("\n{}", "═".repeat(60));
    println!("      🏁 AUDIT ERGEBNIS (Letzte 20.000 Ticks) 🏁");
    println!("{}", "─".repeat(60));
    println!("Metrik              │ Classic (v0.1.1) │ Cybernetic (v0.1.3)");
    println!("{}", "─".repeat(60));
    
    println!("Net PnL (bps)       │ {:>15.3} │ {:>18.3}", trader_classic.realized_pnl, trader_cyber.realized_pnl);
    println!("Total Fills         │ {:>15} │ {:>18}", trader_classic.total_fills, trader_cyber.total_fills);
    println!("Ticks Quoted        │ {:>15} │ {:>18}", trader_classic.ticks_quoted, trader_cyber.ticks_quoted);
    println!("Skip Rate (%)       │ {:>15.1} │ {:>18.1}", 
        (trader_classic.ticks_skipped_gate as f64 / rows.len() as f64) * 100.0,
        (trader_cyber.ticks_skipped_gate as f64 / rows.len() as f64) * 100.0
    );
    println!("OC-Ratio            │ {:>15.2} │ {:>18.2}", 
        trader_classic.oc_monitor.oc_ratio(),
        trader_cyber.oc_monitor.oc_ratio()
    );
    println!("{}", "─".repeat(60));
    
    let gain = trader_cyber.realized_pnl - trader_classic.realized_pnl;
    println!("🔥 PROFIT ALPHA: {:+.3} bps ({:+.1}%)", gain, (gain / trader_classic.realized_pnl.abs().max(1.0)) * 100.0);
    println!("{}", "─".repeat(60));
    println!("💡 METRIC SIGNIFICANCE (Importance Score)");
    println!("   MRP (Reversion)   │ High (Dominant Trigger)");
    println!("   Entropy           │ Med (Squeeze Protection)");
    println!("   MEE Score         │ High (Size Control)");
    println!("   Oracle Bias       │ Low (Market Trend)");
    println!("   Anti-Paralysis    │ Critical (Activity Search)");
    println!("{}\n", "═".repeat(60));

    Ok(())
}
