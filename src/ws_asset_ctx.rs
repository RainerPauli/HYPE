// HYPE/src/ws_asset_ctx.rs
// Sonde 3 — Context (HYPE-only)
// Liefert: funding_rate, open_interest, mark_price, day_volume

use futures_util::{SinkExt, StreamExt};
use serde_json::{json, Value};
use tokio::sync::mpsc;
use tokio_tungstenite::{connect_async, tungstenite::protocol::Message};
use tokio::time::{sleep, Duration};
use tracing::{info, error, warn};
use rust_decimal::Decimal;
use std::str::FromStr;

const SYMBOL: &str = "HYPE";
const WS_URL: &str = "wss://api.hyperliquid.xyz/ws";

#[derive(Debug, Clone)]
pub struct CtxEvent {
    pub timestamp:    u64,
    pub mark_px:      Decimal,
    pub funding_rate: Decimal,
    pub open_interest: Decimal,
    pub day_volume:   Decimal,
}

pub struct AssetCtxWs {
    rx: mpsc::UnboundedReceiver<CtxEvent>,
}

impl AssetCtxWs {
    pub async fn new() -> Self {
        let (tx, rx) = mpsc::unbounded_channel();
        tokio::spawn(run_loop(tx));
        Self { rx }
    }

    pub async fn next(&mut self) -> Option<CtxEvent> {
        self.rx.recv().await
    }
}

async fn run_loop(tx: mpsc::UnboundedSender<CtxEvent>) {
    let mut attempt = 0u32;

    loop {
        sleep(Duration::from_secs((attempt.min(30)) as u64)).await;

        let (ws_stream, _) = match connect_async(WS_URL).await {
            Ok(v) => { attempt = 0; v }
            Err(e) => {
                attempt += 1;
                if attempt >= 3 {
                    warn!("⚠️ Ctx: Verbindung fehlgeschlagen (Versuch {}): {}", attempt, e);
                } else {
                    error!("❌ Ctx: {}", e);
                }
                continue;
            }
        };

        info!("✅ Ctx-Sonde verbunden.");
        sleep(Duration::from_millis(200)).await;

        let (mut write, mut read) = ws_stream.split();

        let sub = json!({
            "method": "subscribe",
            "subscription": { "type": "activeAssetCtx", "coin": SYMBOL }
        });

        if write.send(Message::Text(sub.to_string())).await.is_err() {
            attempt += 1;
            continue;
        }

        info!("📡 Ctx-Sonde: HYPE abonniert.");

        loop {
            tokio::select! {
                msg = read.next() => {
                    match msg {
                        Some(Ok(Message::Text(text))) => {
                            if let Ok(v) = serde_json::from_str::<Value>(&text) {
                                let ch = v["channel"].as_str().unwrap_or("");
                                if ch == "activeAssetCtx" {
                                    if let Some(event) = parse_ctx(&v["data"]) {
                                        if tx.send(event).is_err() { return; }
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
        warn!("🔄 Ctx: Verbindung unterbrochen, reconnect...");
    }
}

fn parse_ctx(data: &Value) -> Option<CtxEvent> {
    // Filtere alles was nicht HYPE ist
    if data["coin"].as_str() != Some(SYMBOL) { return None; }

    let ctx = data["ctx"].as_object()?;

    let mark_px = Decimal::from_str(ctx["markPx"].as_str()?).ok()?;
    if mark_px <= Decimal::ZERO {
        warn!("⚠️ Ctx: mark_px=0 für HYPE, verwerfe Paket.");
        return None;
    }

    let funding_rate  = ctx["funding"].as_str()
        .and_then(|s| Decimal::from_str(s).ok())
        .unwrap_or(Decimal::ZERO);

    let open_interest = ctx["openInterest"].as_str()
        .and_then(|s| Decimal::from_str(s).ok())
        .unwrap_or(Decimal::ZERO);

    let day_volume    = ctx["dayBaseVlm"].as_str()
        .and_then(|s| Decimal::from_str(s).ok())
        .unwrap_or(Decimal::ZERO);

    let timestamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64;

    Some(CtxEvent { timestamp, mark_px, funding_rate, open_interest, day_volume })
}
