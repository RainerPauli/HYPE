// HYPE/src/probe_suite/probe_store.rs
// Schreibt Probe-Ergebnisse in data/probes.db (SQLite WAL).
// Jeder Lauf bekommt eine run_id — Läufe akkumulieren sich über Zeit.
// Parallel zu CSV-Output (der bleibt als Backup).

use rusqlite::{Connection, params};
use std::path::Path;



// ── Schema-Init ───────────────────────────────────────────────────────────────

pub fn init_db(conn: &Connection) -> rusqlite::Result<()> {
    conn.execute_batch("
        PRAGMA journal_mode=WAL;
        PRAGMA synchronous=NORMAL;
        PRAGMA cache_size=-65536;

        CREATE TABLE IF NOT EXISTS probe_runs (
            run_id       INTEGER PRIMARY KEY AUTOINCREMENT,
            started_at   INTEGER NOT NULL,  -- unix ms
            finished_at  INTEGER,
            l2_rows_used INTEGER,
            modules      TEXT
        );

        CREATE TABLE IF NOT EXISTS h1_flow_cal (
            run_id              INTEGER NOT NULL,
            window_ms           INTEGER NOT NULL,
            decay               REAL    NOT NULL,
            pearson_r           REAL,
            accuracy_1tick      REAL,
            accuracy_5tick      REAL,
            edge_bps_mean       REAL,
            edge_bps_p25        REAL,
            edge_bps_p50        REAL,
            edge_bps_p75        REAL,
            edge_bps_p90        REAL,
            sharpe_proxy        REAL,
            n_samples           INTEGER
        );
        CREATE INDEX IF NOT EXISTS idx_h1_run ON h1_flow_cal(run_id);
        CREATE INDEX IF NOT EXISTS idx_h1_sharpe ON h1_flow_cal(sharpe_proxy DESC);

        CREATE TABLE IF NOT EXISTS h2_ghost_timing (
            run_id              INTEGER NOT NULL,
            ghost_z_threshold   REAL    NOT NULL,
            ghost_direction     TEXT    NOT NULL,
            bin_start_ms        INTEGER NOT NULL,
            bin_end_ms          INTEGER NOT NULL,
            count               INTEGER,
            direction_accuracy  REAL,
            median_move_bps     REAL,
            p25_move_bps        REAL,
            p75_move_bps        REAL,
            p90_move_bps        REAL,
            mean_move_bps       REAL,
            move_gt_halfspread_pct REAL
        );
        CREATE INDEX IF NOT EXISTS idx_h2_run ON h2_ghost_timing(run_id);

        CREATE TABLE IF NOT EXISTS h3_regime_edge (
            run_id              INTEGER NOT NULL,
            regime_label        TEXT    NOT NULL,
            funding_regime      TEXT    NOT NULL,
            ghost_direction     TEXT    NOT NULL,
            ghost_z_bucket      TEXT    NOT NULL,
            count               INTEGER,
            min_samples_ok      INTEGER,
            edge_bps_mean       REAL,
            edge_bps_std        REAL,
            edge_bps_p25        REAL,
            edge_bps_p50        REAL,
            edge_bps_p75        REAL,
            edge_bps_p90        REAL,
            win_rate            REAL,
            sharpe_proxy        REAL
        );
        CREATE INDEX IF NOT EXISTS idx_h3_run ON h3_regime_edge(run_id);

        CREATE TABLE IF NOT EXISTS mm_kalman_priors (
            run_id          INTEGER NOT NULL,
            recorded_at     INTEGER NOT NULL,  -- unix ms
            baseline_bps    REAL    NOT NULL,
            variance        REAL    NOT NULL,
            process_noise   REAL    NOT NULL,
            sensor_noise    REAL    NOT NULL,
            n_samples       INTEGER
        );
        CREATE INDEX IF NOT EXISTS idx_kalman_run ON mm_kalman_priors(run_id);

        CREATE TABLE IF NOT EXISTS h4_session_edge (
            hour_utc            INTEGER PRIMARY KEY,
            session_label       TEXT,
            count               INTEGER,
            edge_bps_mean       REAL,
            win_rate            REAL,
            volatility_cluster  REAL,
            pearson_r           REAL
        ) WITHOUT ROWID;
    ")?;
    Ok(())
}

// ── Verbindung öffnen ─────────────────────────────────────────────────────────



pub fn open_probes_db_at(path: &str) -> rusqlite::Result<Connection> {
    // Verzeichnis anlegen falls nötig
    if let Some(parent) = Path::new(path).parent() {
        std::fs::create_dir_all(parent).ok();
    }
    let conn = Connection::open(path)?;
    init_db(&conn)?;
    Ok(conn)
}

// ── Run-Management ────────────────────────────────────────────────────────────

pub struct ProbeRun {
    pub run_id:     i64,
    pub started_at: i64,
}

impl ProbeRun {
    pub fn start(conn: &Connection, modules: &str) -> rusqlite::Result<Self> {
        let now = now_ms();
        conn.execute(
            "INSERT INTO probe_runs (started_at, modules) VALUES (?1, ?2)",
            params![now, modules],
        )?;
        let run_id = conn.last_insert_rowid();
        println!("  [STORE] Neuer Probe-Lauf gestartet (run_id={}, ts={})", run_id, now);
        Ok(Self { run_id, started_at: now })
    }

    pub fn finish(&self, conn: &Connection, l2_rows_used: i64) -> rusqlite::Result<()> {
        let now = now_ms();
        let duration = now - self.started_at;
        conn.execute(
            "UPDATE probe_runs SET finished_at=?1, l2_rows_used=?2 WHERE run_id=?3",
            params![now, l2_rows_used, self.run_id],
        )?;
        println!("  [STORE] Probe-Lauf abgeschlossen (run_id={}, dauer={}ms, l2_rows={})", 
            self.run_id, duration, l2_rows_used);
        Ok(())
    }
}

// ── H1 schreiben ──────────────────────────────────────────────────────────────

pub struct H1Row {
    pub window_ms:      i64,
    pub decay:          f64,
    pub pearson_r:      f64,
    pub accuracy_1tick: f64,
    pub accuracy_5tick: f64,
    pub edge_bps_mean:  f64,
    pub edge_bps_p25:   f64,
    pub edge_bps_p50:   f64,
    pub edge_bps_p75:   f64,
    pub edge_bps_p90:   f64,
    pub sharpe_proxy:   f64,
    pub n_samples:      i64,
}

pub fn write_h1_rows(conn: &Connection, run_id: i64, rows: &[H1Row]) -> rusqlite::Result<()> {
    let tx = conn.unchecked_transaction()?;
    for r in rows {
        tx.execute(
            "INSERT INTO h1_flow_cal
             (run_id,window_ms,decay,pearson_r,accuracy_1tick,accuracy_5tick,
              edge_bps_mean,edge_bps_p25,edge_bps_p50,edge_bps_p75,edge_bps_p90,
              sharpe_proxy,n_samples)
             VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13)",
            params![
                run_id, r.window_ms, r.decay, r.pearson_r,
                r.accuracy_1tick, r.accuracy_5tick,
                r.edge_bps_mean, r.edge_bps_p25, r.edge_bps_p50,
                r.edge_bps_p75, r.edge_bps_p90,
                r.sharpe_proxy, r.n_samples,
            ],
        )?;
    }
    tx.commit()?;
    Ok(())
}

// ── H2 schreiben ──────────────────────────────────────────────────────────────

pub struct H2Row {
    pub ghost_z_threshold:      f64,
    pub ghost_direction:        String,
    pub bin_start_ms:           i64,
    pub bin_end_ms:             i64,
    pub count:                  i64,
    pub direction_accuracy:     f64,
    pub median_move_bps:        f64,
    pub p25_move_bps:           f64,
    pub p75_move_bps:           f64,
    pub p90_move_bps:           f64,
    pub mean_move_bps:          f64,
    pub move_gt_halfspread_pct: f64,
}

pub fn write_h2_rows(conn: &Connection, run_id: i64, rows: &[H2Row]) -> rusqlite::Result<()> {
    let tx = conn.unchecked_transaction()?;
    for r in rows {
        tx.execute(
            "INSERT INTO h2_ghost_timing
             (run_id,ghost_z_threshold,ghost_direction,bin_start_ms,bin_end_ms,
              count,direction_accuracy,median_move_bps,p25_move_bps,p75_move_bps,
              p90_move_bps,mean_move_bps,move_gt_halfspread_pct)
             VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13)",
            params![
                run_id, r.ghost_z_threshold, r.ghost_direction,
                r.bin_start_ms, r.bin_end_ms, r.count,
                r.direction_accuracy, r.median_move_bps,
                r.p25_move_bps, r.p75_move_bps, r.p90_move_bps,
                r.mean_move_bps, r.move_gt_halfspread_pct,
            ],
        )?;
    }
    tx.commit()?;
    Ok(())
}

// ── H3 schreiben ──────────────────────────────────────────────────────────────

pub struct H3Row {
    pub regime_label:    String,
    pub funding_regime:  String,
    pub ghost_direction: String,
    pub ghost_z_bucket:  String,
    pub count:           i64,
    pub min_samples_ok:  i64,
    pub edge_bps_mean:   f64,
    pub edge_bps_std:    f64,
    pub edge_bps_p25:    f64,
    pub edge_bps_p50:    f64,
    pub edge_bps_p75:    f64,
    pub edge_bps_p90:    f64,
    pub win_rate:        f64,
    pub sharpe_proxy:    f64,
}

pub fn write_h3_rows(conn: &Connection, run_id: i64, rows: &[H3Row]) -> rusqlite::Result<()> {
    let tx = conn.unchecked_transaction()?;
    for r in rows {
        tx.execute(
            "INSERT INTO h3_regime_edge
             (run_id,regime_label,funding_regime,ghost_direction,ghost_z_bucket,
              count,min_samples_ok,edge_bps_mean,edge_bps_std,
              edge_bps_p25,edge_bps_p50,edge_bps_p75,edge_bps_p90,
              win_rate,sharpe_proxy)
             VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15)",
            params![
                run_id, r.regime_label, r.funding_regime,
                r.ghost_direction, r.ghost_z_bucket,
                r.count, r.min_samples_ok,
                r.edge_bps_mean, r.edge_bps_std,
                r.edge_bps_p25, r.edge_bps_p50, r.edge_bps_p75, r.edge_bps_p90,
                r.win_rate, r.sharpe_proxy,
            ],
        )?;
    }
    tx.commit()?;
    Ok(())
}

// ── H4 schreiben ──────────────────────────────────────────────────────────────

pub struct H4Row {
    pub hour_utc:           i32,
    pub session_label:      String,
    pub count:              i64,
    pub edge_bps_mean:      f64,
    pub win_rate:           f64,
    pub volatility_cluster: f64,
    pub pearson_r:          f64,
}

pub fn write_h4_rows(conn: &Connection, _run_id: i64, rows: &[H4Row]) -> rusqlite::Result<()> {
    let tx = conn.unchecked_transaction()?;
    for r in rows {
        tx.execute(
            "INSERT OR REPLACE INTO h4_session_edge
             (hour_utc, session_label, count, edge_bps_mean, win_rate, volatility_cluster, pearson_r)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![
                r.hour_utc, r.session_label, r.count,
                r.edge_bps_mean, r.win_rate, r.volatility_cluster, r.pearson_r,
            ],
        )?;
    }
    tx.commit()?;
    Ok(())
}

// ── Kalman-Priors schreiben ───────────────────────────────────────────────────

pub struct KalmanPriorRow {
    pub baseline_bps:  f64,
    pub variance:      f64,
    pub process_noise: f64,
    pub sensor_noise:  f64,
    pub n_samples:     i64,
}

pub fn write_kalman_prior(
    conn:     &Connection,
    run_id:   i64,
    row:      &KalmanPriorRow,
) -> rusqlite::Result<()> {
    conn.execute(
        "INSERT INTO mm_kalman_priors
         (run_id,recorded_at,baseline_bps,variance,process_noise,sensor_noise,n_samples)
         VALUES (?1,?2,?3,?4,?5,?6,?7)",
        params![
            run_id, now_ms(),
            row.baseline_bps, row.variance,
            row.process_noise, row.sensor_noise,
            row.n_samples,
        ],
    )?;
    Ok(())
}

// ── Kalman-Priors lesen (für StateManager) ────────────────────────────────────

pub struct KalmanPriors {
    pub baseline_bps:  f64,
    pub variance:      f64,
    pub process_noise: f64,
    pub sensor_noise:  f64,
}

impl Default for KalmanPriors {
    fn default() -> Self {
        Self {
            baseline_bps:  1.5,
            variance:      0.5,
            process_noise: 0.01,
            sensor_noise:  2.0,
        }
    }
}

/// Liest Metadaten des letzten erfolgreichen Laufs.
pub fn load_latest_run_metadata(conn: &Connection) -> Option<(i64, i64)> {
    conn.query_row(
        "SELECT run_id, finished_at FROM probe_runs 
         WHERE finished_at IS NOT NULL 
         ORDER BY run_id DESC LIMIT 1",
        [],
        |row| Ok((row.get(0)?, row.get(1)?))
    ).ok()
}

/// Liest die neuesten Kalman-Priors aus probes.db.
/// Gibt Default zurück wenn keine Daten vorhanden.
pub fn load_latest_kalman_priors(probes_db_path: &str) -> KalmanPriors {
    let conn = match open_probes_db_at(probes_db_path) {
        Ok(c)  => c,
        Err(_) => return KalmanPriors::default(),
    };

    let result = conn.query_row(
        "SELECT baseline_bps, variance, process_noise, sensor_noise
         FROM mm_kalman_priors
         ORDER BY recorded_at DESC
         LIMIT 1",
        [],
        |row| Ok(KalmanPriors {
            baseline_bps:  row.get(0)?,
            variance:      row.get(1)?,
            process_noise: row.get(2)?,
            sensor_noise:  row.get(3)?,
        }),
    );

    result.unwrap_or_default()
}

// ── Hilfsfunktionen ───────────────────────────────────────────────────────────

pub fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as i64
}
