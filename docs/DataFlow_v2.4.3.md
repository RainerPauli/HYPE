# THE ALLIANCE – HYPE-DataFlow v2.4.3
## Vollständige Datenfluss-Dokumentation | Researcher v2.4.3 + Cybernetic MM
## Basis: Konsolidierte Infrastruktur [PS1] (probe_suite integriert, TickMetrics harmonisiert)

---

## 0. Crate-Topologie & Verzeichnisstruktur

```
E:\HYPE\
│
├── Cargo.toml                      ← Binaries: hype, hype_probes, hype_audit
├── data/
│   ├── hype.db                     ← Rohdaten (SQLite WAL: L2/Trades/Context)
│   ├── probes/
│   │   ├── probes.db               ← Analyse-Ergebnisse (run_id basiert)
│   │   └── hype_profile.json       ← Aktuelle Markt-DNA
│   └── weights_config.json         ← Autonome Signal-Gewichtung
│
├── src/
│   ├── main.rs                     ← Orchestrator (WebSocket → Heartbeat → MM)
│   ├── lib.rs                      ← Core Library Exports
│   ├── config.rs                   ← Pfad-Management & Static Config
│   ├── types.rs                    ← Zentralisierte Event-Typen (L2, Trades, Ctx)
│   ├── storage.rs                  ← DB-Layer (WAL Truncate Invariant)
│   ├── profile_builder.rs          ← Weight-Refresh & Alpha-Seek logic
│   ├── sim_trader.rs               ← Convex Scaling & House-Money Engine
│   ├── sim_feedback.rs             ← Cybernetische Feedback-Regelung
│   │
│   ├── analyzers/                  ← Real-time Analyse (L2/Trade Stream)
│   │   ├── book_integrity.rs       ← ghost_z Baseline=0.057
│   │   ├── quantum_heatmap.rs      ← Absorption-Levels (v2.4.0)
│   │   └── adverse_selection.rs    ← Kalman-Input Generator
│   │
│   ├── filters/
│   │   ├── kalman.rs               ← 1D-Kalman (Baseline/Noise Tracking)
│   │   └── state_manager.rs        ← Prior-Loading aus probes.db
│   │
│   ├── probe_suite/                ← [PS1] Konsolidierte Analyse (Offline/Embedded)
│   │   ├── main.rs                 ← CLI: cargo run --bin hype_probes
│   │   ├── mod.rs                  ← embedded entry point (run_embedded)
│   │   ├── common.rs               ← Harmonisiert: TickMetrics & DB-Loader
│   │   ├── s_shlong.rs             ← Modul S: Feature-Extraction
│   │   ├── m_decay.rs              ← Module M1-M5: Edge/MAE/MFE
│   │   ├── o_objection.rs          ← Module O1-O7: Exit/Tau Simulation
│   │   ├── a_orderflow.rs          ← Module A-D: Orderflow/Book Shape
│   │   ├── mm_market.rs            ← Modul MM: Adverse Selection / Kalman Export
│   │   ├── h1_flow_calibration.rs  ← Adaptive mlofi
│   │   ├── h2_ghost_timing.rs      ← Ghost-Quantil Schwellen
│   │   ├── h3_regime_edge.rs       ← Regime x Funding Matrix
│   │   └── h4_session_edge.rs      ← UTC Alpha-Matrix (Asia-Open Bonus)
│   │
│   ├── ws_l2book.rs                ← WebSocket L2 Handler
│   ├── ws_trades.rs                ← WebSocket Trades (Deduplication)
│   └── ws_asset_ctx.rs             ← WebSocket Asset Context
│
└── dashboard/                      ← Visualizer (ApexCharts)
```

**Cargo.toml Binaries:**
- `hype`: Der Haupt-Bot.
- `hype_probes`: Die Analyse-Suite (CLI).
- `hype_audit`: Das Korrelations-Audit Tool.

---

## 1. Daten-Ingestion & Handler-Kette

```
Hyperliquid WebSocket
│
├── ws_l2book.rs::L2BookWs
│   parse_l2book → L2Snapshot
│   → handlers::process_l2_event()
│       ├─ Storage::write_l2() → hype.db
│       ├─ ProfileBuilder::process_l2()
│       └─ Dashboard Export (alle 15 L2-Ticks)
│
├── ws_trades.rs::TradesWs
│   [H1] trade_id Deduplication → hype.db
│   → handlers::process_trade_event()
│
└── ws_asset_ctx.rs::AssetCtxWs
    → handlers::process_ctx_event() → hype.db (MarkPx/OI/Funding)
```

---

## 2. Der Kybernetische Regelkreis (v2.4.3)

```
[MESSUNG]
    analyzers/ → Regime, Kalman, Ghost_Z, VPIN, Informed_Pressure
[BEWERTUNG]
    profile_builder.rs → compute_confidence_score()
    (Sign-Aware Correlation: Invertiert Faktoren bei negativem Alpha)
[SCHEIDUNG]
    sim_feedback.rs → evaluate() (Hysterese-Check)
    → gated_ghost_z_threshold
[HANDLUNG]
    sim_trader.rs → on_tick()
    ├─ Convex Scaling (Boost bis 2.5x)
    ├─ House Money Turbo (Boost 1.7x bei Session PnL > 0)
    └─ Emergency Responder (Sofort-Härtung bei Drawdown)
```

---

## 3. Probe Suite [PS1] – Konsolidation

Das Refactoring v2.4.3 hat alle Analyse-Tools in eine gemeinsame Struktur überführt:

- **Abhängigkeit erzwungen**: Modul S (shlong) muss vor A-D laufen.
- **TickMetrics Superset**: Eine Struktur für alle Proben.
- **Embedded Mode**: `run_embedded()` löst periodisch (alle 15k L2-Rows) die Module MM, H1, H2, H3 aus.
- **Alpha-Seek Invariants**: Inversion von Faktoren wird explizit geloggt.

---

## 4. Wichtige Konstanten (HYPE-Fingerprint)

| Konstante | Wert | Beschreibung |
|-----------|------|--------------|
| `MLOFI_WINDOW_MS` | 468ms | 2x HYPE Avg Tick Gap |
| `GHOST_Z_BASE` | 0.057 | Statisches Rauschen-Baseline |
| `GHOST_Z_FLOOR` | 1.5 | Mindest-Z für Timing-Events |
| `ASIA_OPEN_OFFSET`| -0.1 | 00:00-01:00 UTC Bonus |
| `MIN_AUDIT_TRADES`| 100 | Hürde für Weight-Refresh |

---
*Dokumentation generiert am 2026-03-18 | Protokoll der Echten Heilung v2.4.3 abgeschlossen.*
