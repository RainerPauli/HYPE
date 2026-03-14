// HYPE/src/ws_trades.rs
// Sonde 2 — Trades (HYPE-only)

use futures_util::{SinkExt, StreamExt};
use serde_json::{json, Value};
use tokio::sync::mpsc;
use tokio_tungstenite::{connect_async, tungstenite::protocol::Message};
use tokio::time::{sleep, Duration};
use tracing::{info, error, warn};
use rust_decimal::Decimal;
use std::str::FromStr;
use crate::types::TradeSide;

const SYMBOL: &str = "HYPE";
const WS_URL: &str = "wss://api.hyperliquid.xyz/ws";

#[derive(Debug, Clone)]
pub struct TradeEvent {
    pub timestamp: u64,
    pub side:      TradeSide,
    pub price:     Decimal,
    pub size:      Decimal,
    pub trade_id:  String,
}

pub struct TradesWs {
    rx: mpsc::UnboundedReceiver<Vec<TradeEvent>>,
}

impl TradesWs {
    pub async fn new() -> Self {
        let (tx, rx) = mpsc::unbounded_channel();
        tokio::spawn(run_loop(tx));
        Self { rx }
    }

    pub async fn next(&mut self) -> Option<Vec<TradeEvent>> {
        self.rx.recv().await
    }
}

async fn run_loop(tx: mpsc::UnboundedSender<Vec<TradeEvent>>) {
    let mut attempt = 0u32;

    loop {
        sleep(Duration::from_secs((attempt.min(30)) as u64)).await;

        let (ws_stream, _) = match connect_async(WS_URL).await {
            Ok(v) => { attempt = 0; v }
            Err(e) => {
                attempt += 1;
                if attempt >= 3 {
                    warn!("⚠️ Trades: Verbindung fehlgeschlagen (Versuch {}): {}", attempt, e);
                } else {
                    error!("❌ Trades: {}", e);
                }
                continue;
            }
        };

        info!("✅ Trade-Sonde verbunden.");
        sleep(Duration::from_millis(200)).await;

        let (mut write, mut read) = ws_stream.split();

        let sub = json!({
            "method": "subscribe",
            "subscription": { "type": "trades", "coin": SYMBOL }
        });

        if write.send(Message::Text(sub.to_string())).await.is_err() {
            attempt += 1;
            continue;
        }

        info!("📡 Trade-Sonde: HYPE abonniert.");

        loop {
            tokio::select! {
                msg = read.next() => {
                    match msg {
                        Some(Ok(Message::Text(text))) => {
                            if let Ok(v) = serde_json::from_str::<Value>(&text) {
                                if let Some(events) = parse_trades(&v) {
                                    if !events.is_empty() {
                                        if tx.send(events).is_err() { return; }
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
        warn!("🔄 Trades: Verbindung unterbrochen, reconnect...");
    }
}

fn parse_trades(data: &Value) -> Option<Vec<TradeEvent>> {
    // Hyperliquid schickt trades als: { "channel": "trades", "data": [...] }
    if data["channel"].as_str() != Some("trades") { return None; }

    let trades = data["data"].as_array()?;
    let mut events = Vec::new();

    for t in trades {
        // Filtere alles was nicht HYPE ist
        if t["coin"].as_str() != Some(SYMBOL) { continue; }

        let timestamp = t["time"].as_u64().unwrap_or(0);

        let side = match t["side"].as_str().unwrap_or("") {
            "B" | "buy"  => TradeSide::Buy,
            "A" | "sell" => TradeSide::Sell,
            _             => continue, // unbekannte Seite → verwerfen
        };

        let price = match t["px"].as_str().and_then(|s| Decimal::from_str(s).ok()) {
            Some(p) if p > Decimal::ZERO => p,
            _ => continue,
        };

        let size = match t["sz"].as_str().and_then(|s| Decimal::from_str(s).ok()) {
            Some(s) if s > Decimal::ZERO => s,
            _ => continue,
        };

        // trade_id: bevorzuge "hash", fallback auf "tid"
        let trade_id = t["hash"]
            .as_str()
            .or_else(|| t["tid"].as_str())
            .unwrap_or("unknown")
            .to_string();

        events.push(TradeEvent { timestamp, side, price, size, trade_id });
    }

    Some(events)
}
