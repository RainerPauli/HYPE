// HYPE/src/probe_suite/main.rs
// Entry point für die HYPE Probe Suite.
// Zwei Modi:
//   1. CLI:      cargo run --bin hype_probes -- --modules H1,H2,H3,H4
//   2. Embedded: probe_suite::run_embedded(probes_db_path, l2_rows)
//      → wird aus src/main.rs via spawn_blocking aufgerufen

mod common;
mod s_shlong;
mod m_decay;
mod o_objection;
mod a_orderflow;
mod mm_market;
mod h1_flow_calibration;
mod h2_ghost_timing;
mod h3_regime_edge;
mod h4_session_edge;
pub mod probe_store;

use std::collections::HashSet;

const OUTPUT_BASE: &str = "data/probe_suite";
const PROBES_DB_PATH: &str = "data/probes.db";

pub fn open_probes_db() -> rusqlite::Result<rusqlite::Connection> {
    probe_store::open_probes_db_at(PROBES_DB_PATH)
}

// ── Embedded-Einstiegspunkt (für Main-Loop) ───────────────────────────────────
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
    let run = match probe_store::ProbeRun::start(&pconn, "MM,H1,H2,H3,H4") {
        Ok(r) => r,
        Err(e) => {
            eprintln!("⚠️ Probe: run_id Fehler: {}", e);
            return;
        }
    };

    // 1. Market-Maker (MM)
    let mm_out = format!("{}/mm_market", OUTPUT_BASE);
    std::fs::create_dir_all(&mm_out).ok();
    mm_market::run_with_store(&conn, &mm_out, &pconn, run.run_id);

    // 2. H1 Flow Calibration
    let h1_out = format!("{}/h1_flow_calibration", OUTPUT_BASE);
    std::fs::create_dir_all(&h1_out).ok();
    h1_flow_calibration::run_with_store(&conn, &h1_out, &pconn, run.run_id);

    // 3. H2 Ghost Timing
    let h2_out = format!("{}/h2_ghost_timing", OUTPUT_BASE);
    std::fs::create_dir_all(&h2_out).ok();
    h2_ghost_timing::run_with_store(&conn, &h2_out, &pconn, run.run_id);

    // 4. H3 Regime Edge
    let h3_out = format!("{}/h3_regime_edge", OUTPUT_BASE);
    std::fs::create_dir_all(&h3_out).ok();
    h3_regime_edge::run_with_store(&conn, &h3_out, &pconn, run.run_id);

    // 5. H4 Session Edge
    let h4_out = format!("{}/h4_session_edge", OUTPUT_BASE);
    std::fs::create_dir_all(&h4_out).ok();
    h4_session_edge::run_with_store(&conn, &h4_out, &pconn, run.run_id);

    run.finish(&pconn, l2_rows_used as i64).ok();
    println!("✅ Probe Suite (embedded) abgeschlossen → run_id={}", run.run_id);
}

// ── CLI-Einstiegspunkt ────────────────────────────────────────────────────────
fn parse_modules() -> HashSet<String> {
    let args: Vec<String> = std::env::args().collect();
    let raw = args
        .windows(2)
        .find(|w| w[0] == "--modules")
        .map(|w| w[1].as_str())
        .unwrap_or("all");

    let all_modules = vec!["S", "M", "O", "A", "MM", "H1", "H2", "H3", "H4"];

    if raw == "all" {
        return all_modules.into_iter().map(|s| s.to_string()).collect();
    }

    raw.split(',')
        .map(|s| s.trim().to_uppercase())
        .collect()
}

fn print_banner(modules: &HashSet<String>) {
    println!("╔═══════════════════════════════════════════════════════════════════╗");
    println!("║  ALLIANCE PROBE SUITE v5.2 — HYPE Optimized                      ║");
    println!("╠═══════════════════════════════════════════════════════════════════╣");
    println!("║  S  : SHLONG — Feature-Extraktion für HYPE                       ║");
    println!("║  M  : Decay  — Edge-Decay und MAE/MFE Analyse                    ║");
    println!("║  O  : Object — Exit-Simulation und Maker-Feasibility             ║");
    println!("║  A  : Flow   — Orderflow und Buchstruktur Analyse                ║");
    println!("║  MM : Market — Adverse Selection / Fill-Prob / Kalman           ║");
    println!("║  H1 : Flow-Cal — mlofi Fenster × Decay (12×10)                   ║");
    println!("║  H2 : Ghost   — Ghost-Event Timing (dyn. Schwellen)              ║");
    println!("║  H3 : Regime  — Regime × Funding × Ghost (81 Combos)             ║");
    println!("║  H4 : Session — UTC-Hour Alpha Matrix (24h + Asia-Open)          ║");
    println!("╚═══════════════════════════════════════════════════════════════════╝");
    println!("Output: {OUTPUT_BASE}");

    let order = ["S", "M", "O", "A", "MM", "H1", "H2", "H3", "H4"];
    let active: Vec<&str> = order
        .iter()
        .filter(|&&m| modules.contains(m))
        .copied()
        .collect();
    println!("Aktive Module: {}", active.join("  "));
    println!();
}

fn main() {
    let modules = parse_modules();
    print_banner(&modules);

    if modules.is_empty() {
        eprintln!("Keine gültigen Module — Abbruch.");
        std::process::exit(1);
    }

    let conn = match common::get_db_conn() {
        Ok(c) => c,
        Err(e) => {
            eprintln!("FEHLER: DB Verbindung fehlgeschlagen: {}", e);
            std::process::exit(1);
        }
    };

    conn.execute_batch(
        "PRAGMA journal_mode=WAL; PRAGMA synchronous=NORMAL; PRAGMA cache_size=-262144;"
    ).expect("PRAGMA fehlgeschlagen");

    if let Err(e) = conn.execute_batch("SELECT 1 FROM l2_book LIMIT 1") {
        eprintln!("FEHLER: l2_book Tabelle nicht in DB gefunden: {}", e);
        std::process::exit(1);
    }

    let pconn = match open_probes_db() {
        Ok(c) => c,
        Err(e) => {
            eprintln!("⚠️ probes.db Fehler: {}", e);
            std::process::exit(1);
        }
    };

    let run = probe_store::ProbeRun::start(
        &pconn,
        &modules.iter().cloned().collect::<Vec<_>>().join(","),
    ).expect("run_id Fehler");

    // S/M/O/A = Diagnose-Module (CLI-only, kein DB-Write)
    if modules.contains("S") {
        let out = format!("{}/shlong", OUTPUT_BASE);
        std::fs::create_dir_all(&out).unwrap();
        s_shlong::run_with_store(&conn, &out, &rusqlite::Connection::open_in_memory().unwrap(), 0);
        println!();
    }

    if modules.contains("M") {
        let out = format!("{}/decay", OUTPUT_BASE);
        std::fs::create_dir_all(&out).unwrap();
        m_decay::run_with_store(&conn, &out, &rusqlite::Connection::open_in_memory().unwrap(), 0);
        println!();
    }

    if modules.contains("O") {
        let out = format!("{}/objection", OUTPUT_BASE);
        std::fs::create_dir_all(&out).unwrap();
        o_objection::run_with_store(&conn, &out, &rusqlite::Connection::open_in_memory().unwrap(), 0);
        println!();
    }

    if modules.contains("A") {
        let out = format!("{}/orderflow", OUTPUT_BASE);
        let shlong_csv = format!("{}/shlong/shlong_results.csv", OUTPUT_BASE);
        std::fs::create_dir_all(&out).unwrap();
        a_orderflow::run_with_store(&conn, &shlong_csv, &out, &rusqlite::Connection::open_in_memory().unwrap(), 0);
        println!();
    }

    // MM/H1/H2/H3/H4 = Kybernetische Module (mit DB-Write)
    if modules.contains("MM") {
        let out = format!("{}/mm_market", OUTPUT_BASE);
        std::fs::create_dir_all(&out).unwrap();
        mm_market::run_with_store(&conn, &out, &pconn, run.run_id);
        println!();
    }

    if modules.contains("H1") {
        let out = format!("{}/h1_flow_calibration", OUTPUT_BASE);
        std::fs::create_dir_all(&out).unwrap();
        h1_flow_calibration::run_with_store(&conn, &out, &pconn, run.run_id);
        println!();
    }

    if modules.contains("H2") {
        let out = format!("{}/h2_ghost_timing", OUTPUT_BASE);
        std::fs::create_dir_all(&out).unwrap();
        h2_ghost_timing::run_with_store(&conn, &out, &pconn, run.run_id);
        println!();
    }

    if modules.contains("H3") {
        let out = format!("{}/h3_regime_edge", OUTPUT_BASE);
        std::fs::create_dir_all(&out).unwrap();
        h3_regime_edge::run_with_store(&conn, &out, &pconn, run.run_id);
        println!();
    }

    if modules.contains("H4") {
        let out = format!("{}/h4_session_edge", OUTPUT_BASE);
        std::fs::create_dir_all(&out).unwrap();
        h4_session_edge::run_with_store(&conn, &out, &pconn, run.run_id);
        println!();
    }

    let l2_count: i64 = conn
        .query_row("SELECT COUNT(*) FROM l2_book", [], |r| r.get(0))
        .unwrap_or(0);

    run.finish(&pconn, l2_count).ok();

    println!("══════════════════════════════════════════════════════════════════════");
    println!("  ✓ HYPE probe_suite abgeschlossen → {OUTPUT_BASE}");
    println!("  ✓ Ergebnisse in probes.db gespeichert (run_id={})", run.run_id);
    println!("══════════════════════════════════════════════════════════════════════");
}