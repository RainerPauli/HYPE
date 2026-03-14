// HYPE/src/storage.rs
// Storage Layer — HYPE-only, SQLite WAL
//
// Tabellen:
//   l2_book     — Orderbuch-Snapshots (20 Levels, ~234ms Takt)
//   trades      — Einzeltrades mit Duplikatschutz via trade_id
//   context     — funding, OI, mark_price (~1s Takt)

use rusqlite::{params, Connection};
use tracing::{info, warn};

pub struct Storage {
    pub conn: Connection,
}

impl Drop for Storage {
    /// Wird automatisch aufgerufen wenn Storage aus dem Scope fällt (Ctrl+C oder normales Ende).
    /// WAL-Checkpoint: merged die WAL-Datei in die Haupt-DB → keine -wal/-shm Dateien übrig.
    /// TRUNCATE-Modus setzt die WAL danach auf 0 Bytes zurück.
    fn drop(&mut self) {
        match self.conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);") {
            Ok(_)  => info!("✅ Shutdown: WAL-Checkpoint abgeschlossen."),
            Err(e) => warn!("⚠️ Shutdown: WAL-Checkpoint fehlgeschlagen: {}", e),
        }
    }
}

impl Storage {
    pub fn init(db_path: &str) -> anyhow::Result<Self> {
        info!("📍 HYPE-DB: {}", db_path);

        let conn = Connection::open(db_path)?;

        conn.execute_batch(
            "PRAGMA journal_mode = WAL;
             PRAGMA synchronous  = NORMAL;
             PRAGMA cache_size   = -32000;",  // 32 MB Cache
        )?;

        Self::create_tables(&conn)?;

        Ok(Self { conn })
    }

    fn create_tables(conn: &Connection) -> anyhow::Result<()> {
        // --- l2_book ---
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
        sql.push_str(" PRIMARY KEY(timestamp));");
        conn.execute(&sql, [])?;

        // --- trades ---
        conn.execute(
            "CREATE TABLE IF NOT EXISTS trades (
                timestamp  INTEGER NOT NULL,
                side       TEXT    NOT NULL,  -- 'B' oder 'S'
                price      REAL    NOT NULL,
                size       REAL    NOT NULL,
                usd_volume REAL    NOT NULL,  -- price * size, vorberechnet
                trade_id   TEXT    NOT NULL,
                PRIMARY KEY(trade_id)
            )",
            [],
        )?;

        // Index für zeitbasierte Abfragen
        conn.execute(
            "CREATE INDEX IF NOT EXISTS idx_trades_ts ON trades(timestamp)",
            [],
        )?;

        // --- context ---
        conn.execute(
            "CREATE TABLE IF NOT EXISTS context (
                timestamp     INTEGER PRIMARY KEY,
                mark_px       REAL    NOT NULL,
                funding_rate  REAL    NOT NULL,
                open_interest REAL    NOT NULL,
                day_volume    REAL    NOT NULL
            )",
            [],
        )?;

        info!("✅ HYPE-DB: Schema bereit (l2_book, trades, context).");
        Ok(())
    }

    // --- Schreib-Methoden ---

    pub fn write_l2(
        &mut self,
        timestamp:  i64,
        mid:        f64,
        spread_bps: f64,
        ofi:        f64,
        bids:       &[(f64, f64)],  // (price, size) × 20
        asks:       &[(f64, f64)],  // (price, size) × 20
    ) -> anyhow::Result<()> {
        // Baue dynamisches INSERT mit 4 + 40 + 40 = 84 Werten
        let mut vals: Vec<f64> = Vec::with_capacity(84);
        // timestamp als erstes — separat als i64
        for i in 0..20 {
            let (p, s) = bids.get(i).copied().unwrap_or((0.0, 0.0));
            vals.push(p); vals.push(s);
        }
        for i in 0..20 {
            let (p, s) = asks.get(i).copied().unwrap_or((0.0, 0.0));
            vals.push(p); vals.push(s);
        }

        // Spalten-Platzhalter: ?1=ts, ?2=mid, ?3=spread, ?4=ofi, dann je 2×20 für bids/asks
        let placeholders: String = (1..=84)
            .map(|i| format!("?{i}"))
            .collect::<Vec<_>>()
            .join(",");

        let sql = format!(
            "INSERT OR IGNORE INTO l2_book VALUES ({placeholders})"
        );

        // rusqlite params! macro unterstützt keine dynamischen Listen,
        // daher nutzen wir execute_batch-freies Statement-Binding
        let mut stmt = self.conn.prepare_cached(&sql)?;
        stmt.execute(rusqlite::params_from_iter(
            std::iter::once(rusqlite::types::Value::Integer(timestamp))
                .chain(std::iter::once(rusqlite::types::Value::Real(mid)))
                .chain(std::iter::once(rusqlite::types::Value::Real(spread_bps)))
                .chain(std::iter::once(rusqlite::types::Value::Real(ofi)))
                .chain(vals.iter().map(|&v| rusqlite::types::Value::Real(v))),
        ))?;

        Ok(())
    }

    pub fn write_trade(
        &mut self,
        timestamp:  i64,
        side:       &str,
        price:      f64,
        size:       f64,
        trade_id:   &str,
    ) -> anyhow::Result<()> {
        let usd_volume = price * size;

        self.conn.execute(
            "INSERT OR IGNORE INTO trades
             (timestamp, side, price, size, usd_volume, trade_id)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![timestamp, side, price, size, usd_volume, trade_id],
        )?;

        Ok(())
    }

    pub fn write_ctx(
        &mut self,
        timestamp:     i64,
        mark_px:       f64,
        funding_rate:  f64,
        open_interest: f64,
        day_volume:    f64,
    ) -> anyhow::Result<()> {
        self.conn.execute(
            "INSERT OR IGNORE INTO context
             (timestamp, mark_px, funding_rate, open_interest, day_volume)
             VALUES (?1, ?2, ?3, ?4, ?5)",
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
