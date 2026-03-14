// HYPE/src/ws_l2book.rs
// Sonde 1 — Orderbuch (HYPE-only)

use futures_util::{SinkExt, StreamExt};
use serde_json::{json, Value};
use tokio::sync::mpsc;
use tokio_tungstenite::{connect_async, tungstenite::protocol::Message};
use tokio::time::{sleep, Duration};
use tracing::{info, error, warn};
use rust_decimal::Decimal;
use std::str::FromStr;
use crate::types::{L2Snapshot, L2Level};

const SYMBOL: &str = "HYPE";
const WS_URL: &str = "wss://api.hyperliquid.xyz/ws";
const LEVELS: usize = 20;

#[derive(Debug, Clone)]
pub struct L2BookEvent(pub L2Snapshot);

pub struct L2BookWs {
    rx: mpsc::UnboundedReceiver<L2BookEvent>,
}

impl L2BookWs {
    pub async fn new() -> Self {
        let (tx, rx) = mpsc::unbounded_channel();
        tokio::spawn(run_loop(tx));
        Self { rx }
    }

    pub async fn next(&mut self) -> Option<L2BookEvent> {
        self.rx.recv().await
    }
}

async fn run_loop(tx: mpsc::UnboundedSender<L2BookEvent>) {
    let mut attempt = 0u32;

    loop {
        sleep(Duration::from_secs((attempt.min(30)) as u64)).await;

        let (ws_stream, _) = match connect_async(WS_URL).await {
            Ok(v) => { attempt = 0; v }
            Err(e) => {
                attempt += 1;
                if attempt >= 3 {
                    warn!("⚠️ L2Book: Verbindung fehlgeschlagen (Versuch {}): {}", attempt, e);
                } else {
                    error!("❌ L2Book: {}", e);
                }
                continue;
            }
        };

        info!("✅ L2Book-Sonde verbunden.");
        sleep(Duration::from_millis(200)).await;

        let (mut write, mut read) = ws_stream.split();

        let sub = json!({
            "method": "subscribe",
            "subscription": { "type": "l2Book", "coin": SYMBOL }
        });

        if write.send(Message::Text(sub.to_string())).await.is_err() {
            attempt += 1;
            continue;
        }

        info!("📡 L2Book-Sonde: HYPE abonniert.");

        loop {
            tokio::select! {
                msg = read.next() => {
                    match msg {
                        Some(Ok(Message::Text(text))) => {
                            if let Ok(v) = serde_json::from_str::<Value>(&text) {
                                if v["channel"].as_str() == Some("l2Book") {
                                    if let Some(snap) = parse_snapshot(&v["data"]) {
                                        if tx.send(L2BookEvent(snap)).is_err() { return; }
                                    }
                                }
                            }
                        }
                        Some(Ok(Message::Ping(p))) => { let _ = write.send(Message::Pong(p)).await; }
                        _ => break,
                    }
                }
                _ = sleep(Duration::from_secs(20)) => {
                    let ping = json!({ "method": "ping" });
                    if write.send(Message::Text(ping.to_string())).await.is_err() { break; }
                }
            }
        }

        attempt += 1;
        warn!("🔄 L2Book: Verbindung unterbrochen, reconnect...");
    }
}

fn parse_snapshot(data: &Value) -> Option<L2Snapshot> {
    // Filtere alles was nicht HYPE ist (Sicherheitsnetz)
    if data["coin"].as_str() != Some(SYMBOL) { return None; }

    let timestamp = data["time"].as_u64().unwrap_or(0);
    let levels = data["levels"].as_array()?;

    let parse_side = |arr: &Value| -> Vec<L2Level> {
        arr.as_array()
            .map(|v| v.iter()
                .take(LEVELS)
                .filter_map(|l| {
                    let price = Decimal::from_str(l["px"].as_str()?).ok()?;
                    let size  = Decimal::from_str(l["sz"].as_str()?).ok()?;
                    Some(L2Level { price, size })
                })
                .collect()
            )
            .unwrap_or_default()
    };

    let bids = parse_side(levels.get(0)?);
    let asks = parse_side(levels.get(1)?);

    // Mindest-Validierung: brauchen wenigstens L1 auf beiden Seiten
    if bids.is_empty() || asks.is_empty() { return None; }

    Some(L2Snapshot {
        timestamp,
        bids,
        asks,
    })
}
