use rusqlite::{params, Connection};
use tracing::{info, warn};
use std::path::PathBuf;
use std::fs;
use serde::{Deserialize, Serialize};

pub struct Storage {
    pub conn: Connection,
}

impl Storage {
    pub fn init(db_path: &str) -> anyhow::Result<Self> {
        let conn = Connection::open(db_path)?;

        // 20 Bid-Levels + 20 Ask-Levels als flache Spalten (schnell für Probe-Queries)
        // ofi     = L1-Order-Flow-Imbalance (berechnet beim Schreiben)
        // spread  = (ask_l1 - bid_l1) / mid in bps
        let mut sql = String::from(
            "CREATE TABLE IF NOT EXISTS l2_book (
                timestamp  INTEGER NOT NULL,
                mid        REAL    NOT NULL,
                spread_bps REAL    NOT NULL,
                ofi        REAL    NOT NULL,"
        );
        for i in 1..=20 { sql.push_str(&format!(" b{i}_px REAL, b{i}_sz REAL,")); }
        for i in 1..=20 { sql.push_str(&format!(" a{i}_px REAL, a{i}_sz REAL,")); }
        sql.pop(); // letztes Komma weg
        sql.push_str(");");
        conn.execute(&sql, [])?;

        conn.execute(
            "CREATE TABLE IF NOT EXISTS trades (
                timestamp INTEGER NOT NULL,
                side      TEXT    NOT NULL,
                price     REAL    NOT NULL,
                size      REAL    NOT NULL,
                trade_id  TEXT    PRIMARY KEY
            )",
            [],
        )?;

        conn.execute(
            "CREATE TABLE IF NOT EXISTS context (
                timestamp      INTEGER PRIMARY KEY,
                mark_px        REAL,
                funding_rate   REAL,
                open_interest  REAL,
                day_volume     REAL
            )",
            [],
        )?;

        Ok(Storage { conn })
    }

    pub fn write_l2(
        &self,
        timestamp: i64,
        mid: f64,
        spread_bps: f64,
        ofi: f64,
        bids: &[(f64, f64)],
        asks: &[(f64, f64)],
    ) -> anyhow::Result<()> {
        let mut sql = String::from("INSERT INTO l2_book (timestamp, mid, spread_bps, ofi");
        for i in 1..=20 { sql.push_str(&format!(", b{i}_px, b{i}_sz")); }
        for i in 1..=20 { sql.push_str(&format!(", a{i}_px, a{i}_sz")); }
        sql.push_str(") VALUES (?, ?, ?, ?");
        for _ in 0..40 { sql.push_str(", ?, ?"); }
        sql.push_str(")");

        let mut stmt = self.conn.prepare(&sql)?;
        let mut params: Vec<rusqlite::types::Value> = vec![
            timestamp.into(),
            mid.into(),
            spread_bps.into(),
            ofi.into(),
        ];

        for i in 0..20 {
            params.push(bids.get(i).map(|(p, _)| *p).unwrap_or(0.0).into());
            params.push(bids.get(i).map(|(_, s)| *s).unwrap_or(0.0).into());
        }
        for i in 0..20 {
            params.push(asks.get(i).map(|(p, _)| *p).unwrap_or(0.0).into());
            params.push(asks.get(i).map(|(_, s)| *s).unwrap_or(0.0).into());
        }

        stmt.execute(rusqlite::params_from_iter(params))?;
        Ok(())
    }

    pub fn write_trade(
        &self,
        timestamp: i64,
        side: &str,
        price: f64,
        size: f64,
        trade_id: &str,
    ) -> anyhow::Result<()> {
        self.conn.execute(
            "INSERT OR IGNORE INTO trades (timestamp, side, price, size, trade_id) VALUES (?, ?, ?, ?, ?)",
            params![timestamp, side, price, size, trade_id],
        )?;
        Ok(())
    }

    pub fn write_ctx(
        &self,
        timestamp: i64,
        mark_px: f64,
        funding_rate: f64,
        open_interest: f64,
        day_volume: f64,
    ) -> anyhow::Result<()> {
        self.conn.execute(
            "INSERT OR REPLACE INTO context (timestamp, mark_px, funding_rate, open_interest, day_volume) VALUES (?, ?, ?, ?, ?)",
            params![timestamp, mark_px, funding_rate, open_interest, day_volume],
        )?;

        Ok(())
    }

    // --- Diagnose ---

    pub fn row_counts(&self) -> (u64, u64, u64) {
        let l2  = self.conn.query_row("SELECT COUNT(*) FROM l2_book", [], |r| r.get::<_, i64>(0)).unwrap_or(0) as u64;
        let tr  = self.conn.query_row("SELECT COUNT(*) FROM trades",  [], |r| r.get::<_, i64>(0)).unwrap_or(0) as u64;
        let ctx = self.conn.query_row("SELECT COUNT(*) FROM context", [], |r| r.get::<_, i64>(0)).unwrap_or(0) as u64;
        (l2, tr, ctx)
    }

    pub fn time_span_secs(&self) -> f64 {
        let (min_ts, max_ts) = self.conn.query_row(
            "SELECT MIN(timestamp), MAX(timestamp) FROM l2_book",
            [],
            |r| Ok((r.get::<_, i64>(0).unwrap_or(0), r.get::<_, i64>(1).unwrap_or(0))),
        ).unwrap_or((0, 0));

        if max_ts <= min_ts { return 0.0; }
        (max_ts - min_ts) as f64 / 1000.0
    }

    pub fn log_status(&self) {
        let (l2, tr, ctx) = self.row_counts();
        let span_h = self.time_span_secs() / 3600.0;
        info!(
            "📊 DB-Status: l2_book={} | trades={} | context={} | Zeitspanne={:.2}h",
            l2, tr, ctx, span_h
        );
    }
}

// --- Phase 24: Autonomous Weight Storage ---

#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct CorrelationWeights {
    pub regime_corr:   f64,
    pub kalman_corr:   f64,
    pub velocity_corr: f64,
    #[serde(default)]
    pub vpin_corr:     f64,
    #[serde(default)]
    pub inf_pres_corr: f64,
    pub num_trades:    usize,
    pub timestamp:     u64,
}

pub fn weights_path() -> PathBuf {
    crate::config::data_dir().join("weights_config.json")
}

pub fn save_weights(weights: &CorrelationWeights) -> anyhow::Result<()> {
    let path = weights_path();
    let json = serde_json::to_string_pretty(weights)?;
    fs::write(path, json)?;
    Ok(())
}

pub fn load_weights() -> Option<CorrelationWeights> {
    let path = weights_path();
    if !path.exists() { return None; }
    
    match fs::read_to_string(path) {
        Ok(s) => match serde_json::from_str::<CorrelationWeights>(&s) {
            Ok(w) => Some(w),
            Err(e) => {
                warn!("⚠️ Failed to parse weights_config.json: {}", e);
                None
            }
        },
        Err(e) => {
            warn!("⚠️ Failed to read weights_config.json: {}", e);
            None
        }
    }
}
