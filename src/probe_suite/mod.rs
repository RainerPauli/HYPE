// HYPE/src/probe_suite/mod.rs
// Modul-Deklarationen für den Einbettungsmodus (hype binary).
// Die CLI-Logik lebt in main.rs (hype_probes binary).

mod common;
mod mm_market;
mod h1_flow_calibration;
mod h2_ghost_timing;
mod h3_regime_edge;
mod h4_session_edge;
pub mod s_shlong;
pub mod m_decay;
pub mod o_objection;
pub mod a_orderflow;
pub mod probe_store;

const OUTPUT_BASE: &str = "data/probe_suite";

/// Wird aus `src/main.rs` via `tokio::task::spawn_blocking` aufgerufen.
/// Läuft MM + H1/H2/H3/H4 durch und schreibt Ergebnisse in probes.db.
/// `l2_rows_used`: aktueller count_l2 zum Zeitpunkt des Triggers.
pub fn run_embedded(probes_db_path: &str, l2_rows_used: u64) {
    println!("🔬 Probe Suite (embedded) startet — {} L2-Rows", l2_rows_used);

    let conn = match common::get_db_conn() {
        Ok(c) => c,
        Err(e) => {
            eprintln!("⚠️ Probe: DB Verbindung fehlgeschlagen: {}", e);
            return;
        }
    };

    conn.execute_batch(
        "PRAGMA journal_mode=WAL; PRAGMA synchronous=NORMAL; PRAGMA cache_size=-262144;"
    ).ok();

    let pconn = match probe_store::open_probes_db_at(probes_db_path) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("⚠️ Probe: probes.db Verbindung fehlgeschlagen: {}", e);
            return;
        }
    };

    // MM + H1/H2/H3/H4 = kybernetische Kalibrierungs-Module
    let modules_str = "MM,H1,H2,H3,H4";
    let run = match probe_store::ProbeRun::start(&pconn, modules_str) {
        Ok(r) => r,
        Err(e) => {
            eprintln!("⚠️ Probe: run_id Fehler: {}", e);
            return;
        }
    };

    // 1. Market-Maker (MM) — Adverse Selection + Kalman-Export
    let mm_out = format!("{}/mm_market", OUTPUT_BASE);
    std::fs::create_dir_all(&mm_out).ok();
    mm_market::run_with_store(&conn, &mm_out, &pconn, run.run_id);

    // 2. H1 Flow Calibration — mlofi Fenster × Decay
    let h1_out = format!("{}/h1_flow_calibration", OUTPUT_BASE);
    std::fs::create_dir_all(&h1_out).ok();
    h1_flow_calibration::run_with_store(&conn, &h1_out, &pconn, run.run_id);

    // 3. H2 Ghost Timing — Ghost-Event Timing mit dynamischen Schwellen
    let h2_out = format!("{}/h2_ghost_timing", OUTPUT_BASE);
    std::fs::create_dir_all(&h2_out).ok();
    h2_ghost_timing::run_with_store(&conn, &h2_out, &pconn, run.run_id);

    // 4. H3 Regime Edge — Regime × Funding × Ghost Matrix
    let h3_out = format!("{}/h3_regime_edge", OUTPUT_BASE);
    std::fs::create_dir_all(&h3_out).ok();
    h3_regime_edge::run_with_store(&conn, &h3_out, &pconn, run.run_id);

    // 5. H4 Session Edge — UTC Hour Alpha Matrix (Asia-Open Bonus)
    let h4_out = format!("{}/h4_session_edge", OUTPUT_BASE);
    std::fs::create_dir_all(&h4_out).ok();
    h4_session_edge::run_with_store(&conn, &h4_out, &pconn, run.run_id);

    run.finish(&pconn, l2_rows_used as i64).ok();
    println!("✅ Probe Suite (embedded) abgeschlossen → run_id={}", run.run_id);
}