// HYPE/src/probe_suite/mod.rs
// Modul-Deklarationen für den Einbettungsmodus (hype binary).
// Die CLI-Logik lebt in main.rs (hype_probes binary).

mod common;
mod s_shlong;
mod m_decay;
mod o_objection;
mod a_orderflow;
mod mm_market;
mod h1_flow_calibration;
mod h2_ghost_timing;
mod h3_regime_edge;
pub mod probe_store;



const OUTPUT_BASE: &str = "data/probe_suite";

/// Wird aus `src/main.rs` via `tokio::task::spawn_blocking` aufgerufen.
/// Läuft alle Module (S,M,O,A,MM,H1,H2,H3) durch.
pub fn run_embedded(probes_db_path: &str, l2_rows_used: u64) {
    println!("🔬 Probe Suite (embedded) startet — {} L2-Rows", l2_rows_used);

    let conn = match common::get_db_conn() {
        Ok(c)  => c,
        Err(e) => { eprintln!("⚠️ Probe: DB Verbindung fehlgeschlagen: {}", e); return; }
    };

    conn.execute_batch(
        "PRAGMA journal_mode=WAL; PRAGMA synchronous=NORMAL; PRAGMA cache_size=-262144;"
    ).ok();

    let pconn = match probe_store::open_probes_db_at(probes_db_path) {
        Ok(c)  => c,
        Err(e) => { eprintln!("⚠️ Probe: probes.db Verbindung fehlgeschlagen: {}", e); return; }
    };

    let modules_str = "S,M,O,A,MM,H1,H2,H3";
    let run = match probe_store::ProbeRun::start(&pconn, modules_str) {
        Ok(r)  => r,
        Err(e) => { eprintln!("⚠️ Probe: run_id Fehler: {}", e); return; }
    };

    // 1. Shlong (S) — Feature Extraction
    let s_out = format!("{}/shlong", OUTPUT_BASE);
    std::fs::create_dir_all(&s_out).ok();
    s_shlong::run_with_store(&conn, &s_out, &pconn, run.run_id);

    // 2. Decay (M)
    let m_out = format!("{}/decay", OUTPUT_BASE);
    std::fs::create_dir_all(&m_out).ok();
    m_decay::run_with_store(&conn, &m_out, &pconn, run.run_id);

    // 3. Objection (O)
    let o_out = format!("{}/objection", OUTPUT_BASE);
    std::fs::create_dir_all(&o_out).ok();
    o_objection::run_with_store(&conn, &o_out, &pconn, run.run_id);

    // 4. Orderflow (A)
    let a_out = format!("{}/orderflow", OUTPUT_BASE);
    let shlong_csv = format!("{}/shlong_results.csv", s_out);
    std::fs::create_dir_all(&a_out).ok();
    a_orderflow::run_with_store(&conn, &shlong_csv, &a_out, &pconn, run.run_id);

    // 5. Market-Maker (MM)
    let mm_out = format!("{}/mm_market", OUTPUT_BASE);
    std::fs::create_dir_all(&mm_out).ok();
    mm_market::run_with_store(&conn, &mm_out, &pconn, run.run_id);

    // 6. H1, H2, H3 — Kalibrierung und Regime
    let h1_out = format!("{}/h1_flow_calibration", OUTPUT_BASE);
    std::fs::create_dir_all(&h1_out).ok();
    h1_flow_calibration::run_with_store(&conn, &h1_out, &pconn, run.run_id);

    let h2_out = format!("{}/h2_ghost_timing", OUTPUT_BASE);
    std::fs::create_dir_all(&h2_out).ok();
    h2_ghost_timing::run_with_store(&conn, &h2_out, &pconn, run.run_id);

    let h3_out = format!("{}/h3_regime_edge", OUTPUT_BASE);
    std::fs::create_dir_all(&h3_out).ok();
    h3_regime_edge::run_with_store(&conn, &h3_out, &pconn, run.run_id);

    run.finish(&pconn, l2_rows_used as i64).ok();
    println!("✅ Probe Suite (embedded) abgeschlossen → run_id={}", run.run_id);
}
