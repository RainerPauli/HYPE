// HYPE/src/timestamp.rs
// Timestamp-Validierung — HYPE-only

use anyhow::{Context, Result};
use tracing::warn;
use std::time::{SystemTime, UNIX_EPOCH};

/// Trades: max 30 Minuten in der Vergangenheit (Replay-Buffer)
const REPLAY_HORIZON_MS: i64 = 1_800_000;

/// Maximale Zukunfts-Toleranz: 5 Sekunden (Uhren-Jitter)
const FUTURE_TOLERANCE_MS: i64 = 5_000;

/// L2-Snapshots: bis zu 6 Stunden alt toleriert (gecachte Daten)
const DRIFT_THRESHOLD_L2_MS: i64 = 21_600_000;

#[derive(Debug, Clone, Copy)]
pub enum Source {
    L2,    // Orderbuch-Snapshot (kann gecacht sein)
    Trade, // Live-Trade (Replay-Buffer normal)
    Ctx,   // Context (system_time, kein HL-Timestamp)
}

/// Gibt den zu verwendenden Timestamp zurück, oder None wenn verwerfen.
pub fn validate(raw_ts: i64, source: Source) -> Result<Option<i64>> {
    // Sekunden-Erkennung (Hyperliquid sollte ms liefern, aber Sicherheitsnetz)
    let ts = if raw_ts < 1_000_000_000_000i64 {
        warn!("⚠️ Timestamp könnte in Sekunden sein: {} → ×1000", raw_ts);
        raw_ts * 1000
    } else {
        raw_ts
    };

    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .context("SystemTime failed")?
        .as_millis() as i64;

    // Zukunft: für alle Quellen gleich
    if ts > now + FUTURE_TOLERANCE_MS {
        warn!("⚠️ Timestamp {}ms in der Zukunft, verwerfe.", ts - now);
        return Ok(None);
    }

    match source {
        Source::Trade => {
            if ts < now - REPLAY_HORIZON_MS {
                return Ok(None); // zu alt
            }
            Ok(Some(ts))
        }
        Source::L2 => {
            if ts < now - DRIFT_THRESHOLD_L2_MS {
                // Extrem alt → system_time verwenden statt verwerfen
                warn!("⚠️ L2-Timestamp {}ms alt, nutze system_time.", now - ts);
                return Ok(Some(now));
            }
            Ok(Some(ts))
        }
        Source::Ctx => {
            // Context-Timestamps werden in ws_asset_ctx.rs bereits als system_time gesetzt
            Ok(Some(ts))
        }
    }
}
