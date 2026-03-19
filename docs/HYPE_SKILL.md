---
name: hype-trader
description: >
  Expert context for THE ALLIANCE HYPE-Bot — ein HYPE-only Market-Maker-Bot auf Hyperliquid
  (Rust, Single-Asset). Use this skill whenever the user mentions HYPE-Bot, HypeProfile,
  hype_composite_z, QuantumAnalyzer, absorption_from_levels, ProfileBuilder, quantum_heatmap,
  L2Dna, Probe H1/H2/H3/H4, hype_flow_calibration, hype_ghost_timing, hype_regime_matrix,
  probe_store, probes.db, run_embedded, StateManager, Kalman1D, spawn_blocking,
  PROBE_RETRIGGER_ROWS, tau_long_ms/tau_short_ms für HYPE, ghost_baseline 0.057,
  mlofi_exp Decay, sim_trader, MM-Simulation, SimState, QuoteEngine, FillModel,
  High-Velocity Defense, Momentum Scaling, Inventory Skew, Emergency Responder,
  Circuit Breaker (real-time), Micro-Heartbeat (1s), sim_history.json, USD Metrics,
  Autonomous Weights, Correlation-Audit, Outlier Rejection (IQR), profit_audit,
  Phase 22/23: Cybernetic Dashboard, The Shield, Z-Score Gauge, Regime-Status,
  oder Rust-Compilerfehler in E:\HYPE\. Auch bei SQLite WAL-Checkpoint,
  Graceful-Shutdown (Timeout), Analyzer-Warnungen oder MM-Gate-Logik für HYPE.
  Opportunity Cost Monitoring, Confidence Bridge, Z-Floor, Leverage Safety Belt, Asymmetric Toxicity & Pricing.
  Training Cycle (v3.0.3): Autonomous Weight Refresh (1h/Post-Probe), Graceful Training (Pos<0.01),
  H4 Session Alpha Matrix, Sign Inversion (Alpha-Seek), Asia-Open Weighting (-0.1 offset).
  Hardening v3.0.3: Toxicity-Memory-Latch (60s), Slippage-Gate (2bps), Drawdown-Lock (15bps Peak-Trailing).
  Always read this skill before answering any HYPE-Bot question.
---

# HYPE-Bot Skill
## THE ALLIANCE — HYPE-only Market Maker (Rust)

---

## Project Overview

Single-Asset Market-Maker-Bot für HYPE/USD Perpetuals auf Hyperliquid.

**Workspace:** `E:\HYPE\`
**DB:** `data/hype.db` (SQLite WAL, ~108 L2-Rows/min bei 234ms Takt)
**Probes-DB:** `data/probes/probes.db` (SQLite WAL, Probe-Ergebnisse akkumulieren über Läufe)
**Profile:** `data/probes/hype_profile.json` (alle 5 Min, ab 5000 L2-Rows)
**Weights:** `data/weights_config.json` (Autonomous Weights, alle 4h / 50k Ticks)
**Symbol:** HYPE (hardcoded, kein Filter nötig)

---

## Strategischer Hintergrund

Experimente 1–5 (Directional/Taker) scheiterten alle (WR 9–22%, PF 0.24).
**Experiment 6 (Market Maker):** ✅ ERSTER PROFIT
- HYPE | Vol: $3.120 | Net PnL: +$0.69 (~2.2 bps) | Fills: 2.217

### HYPE-Fingerprint (empirisch)
| Parameter | Wert |
|-----------|------|
| `avg_tick_gap_ms` | ~234ms |
| `oscillatory_probability` | 99.99% |
| `mee_score` | 98.88 |
| `ghost_baseline` | 0.057 |
| `tau_long_ms` | 225.000ms (~225s) |
| `tau_short_ms` | 270.000ms (~270s) |
| `mlofi_exp decay` | 0.1 (O5-Probe-Gewinner) |
| **`mlofi_window_ms`** | **468ms (2× HYPE-Tick) — H1-Probe-Gewinner** |
| `MM viable_rate` | ~74–77% (MM-Probe) |
| `ghost_z_threshold` | 0.8 (v1.6.0 Default) |
| `PROBE_RETRIGGER_ROWS` | 5.000 (Phase 12: Cybernetic Acceleration) |
| `Autonomous Alpha` | +149.5 bps (Alpha vs. Classic in profit_audit) |
| **`v3.0.3 Alpha Gain`** | **+152.0 bps (v3.0.3 Hardening vs. Classic v0.1.1)** |
| `Size Multiplier` | Up to 2.5x (Convex Scaling) |
| `House Money Turbo` | 1.7x (if oc_ratio < 0.80 & Latch inactive) |
| `Toxicity Latch` | 60s cooldown period (memory for danger) |
| `Drawdown Lock` | -15 bps from Session High (Equity-Peak-Trailing) |
| `Weight Floor` | 5% (Anti-Noise Filter) |
| `EMA Damping` | 70/30 (Weight smoothing) |
| `Audit Threshold` | 100 trades |
| **`v3.0.3 Feature`** | **Cybernetic Hardening v3.0.3+ (Ahrimal-Sicher)** |
| `Asia-Open Offset` | -0.1 ghost_z_threshold (00:00-01:00 UTC) |
| `Cybernetic Factors` | 5 (Regime, Kalman, Velocity, VPIN, Informed Pressure) |

---

## Vollständige Projektstruktur

```
E:\hype\
├── Cargo.toml           ← 2 Binaries: hype + hype_probes
├── data/
│   ├── hype.db          ← SQLite WAL (L2/Trades/Context)
│   ├── probes/
│   │   ├── probes.db        ← SQLite WAL (Probe-Ergebnisse, akkumuliert)
│   │   ├── hype_profile.json
│   │   └── kalman_config_mm.json
│   ├── sim_history.json     ← ⬅ NEU (Phase 9): JSON Zeitreihen-Export
│   └── sim_history.js       ← ⬅ NEU (Phase 9.1): file://-Support für Dashboard
├── sim_config.toml          ← Cybernetisches Gedächtnis (Config + State)
├── dashboard/               ← ⬅ NEU (Phase 9): Premium Visualizer Frontend
│   ├── index.html           ← ApexCharts Integration + USD Metrics
│   ├── dashboard.js         ← Berechnung USD-PnL & Equity ($200 Start)
│   └── dashboard.css        ← Glassmorphism Design
└── src/
    ├── main.rs              ← v5.3: Real-time Circuit Breaker + Micro-Heartbeat (1s)
    ├── config.rs            ← PathBuf (kein Path!)
    ├── types.rs             ← L2Snapshot OHNE symbol-Feld
    ├── storage.rs           ← Drop → wal_checkpoint(TRUNCATE)
    ├── timestamp.rs
    ├── profile_builder.rs   ← v2.4.3: Autonomous Weight Loading + Sign-Awareness
    ├── ws_l2book.rs
    ├── ws_trades.rs
    ├── ws_asset_ctx.rs
    ├── profit_audit.rs      ← v2.4.3: Correlation Persistence + proposed weights
    ├── sim_trader.rs        ← v2.3.1: Convex Scaling (House Money + Margin Safety)
    ├── sim_feedback.rs      ← v1.6.0: Adaptive Regellogik + Hysterese
    ├── analyzers/
    │   ├── mod.rs
    │   ├── l2book_analyzer.rs
    │   ├── trades_analyzer.rs
    │   ├── ctx_analyzer.rs
    │   ├── regime_analyzer.rs
    │   ├── book_integrity.rs    ← ghost_z Baseline=0.057
    │   ├── jump_detector.rs
    │   ├── adverse_selection.rs
    │   ├── exit_analyzer.rs
    │   └── quantum_heatmap.rs   ← absorption_from_levels() (KEIN absorption_density()!)
    ├── filters/
    │   ├── mod.rs               ← pub use state_manager::StateManager
    │   ├── kalman.rs            ← Kalman1D { x, p, q, r } predict/update/step
    │   └── state_manager.rs     ← lädt Priors aus probes.db, reload_priors()
    └── probe_suite/             ← [PS1] Konsolidierte Analyse-Infrastruktur
        ├── mod.rs               ← pub fn run_embedded(probes_db_path, l2_rows_used)
        ├── main.rs              ← CLI: cargo run --bin hype_probes
        ├── probe_store.rs       ← probes.db Schema + Read/Write API
        ├── common.rs            ← RawTick, TickMetrics (Zentralisiert), load_ticks_raw()
        ├── s_shlong.rs          ← Feature-Extraktion (run_with_store)
        ├── m_decay.rs           ← Module M1–M5
        ├── o_objection.rs       ← Module O1–O7 (Exit/Tau simulation)
        ├── a_orderflow.rs       ← Module A–D
        ├── mm_market.rs         ← adverse_selection + Kalman-Export
        ├── h1_flow_calibration.rs 
        ├── h2_ghost_timing.rs   
        ├── h3_regime_edge.rs    
        └── h4_session_edge.rs   
    └── lib.rs               ← Exponiert ProfileBuilder, SimTrader, FeedbackCollector, Storage
```

---

## main.rs v5 — Aktueller Stand

**Rolling mlofi_window (468ms) implementiert:**
```rust
const MLOFI_WINDOW_MS: u64 = 468;
const MLOFI_DECAY: f64 = 0.1;  // O5-Probe-Gewinner

let mut ofi_window: VecDeque<(u64, f64)> = VecDeque::new();
let mut mlofi_exp: f64 = 0.0;

// Pro L2-Tick: push_back → pop_front (älter als 468ms) → Durchschnitt clamp(-1,1)
// Kalman-Input: mlofi_window.abs() * spread_bps * 0.5
// mlofi_exp (Decay=0.1) läuft parallel weiter (StateManager-Fallback)
// Logging alle 500 Ticks: mlofi_win=... exp=... win_len=...
```

---

## Kybernetischer Loop — Architektur

```
hype.db (L2/Trades/Context)
    ↓  alle 15.000 neue L2-Rows (PROBE_RETRIGGER_ROWS)
spawn_blocking → probe_suite::run_embedded()
    ↓  alle Module: MM, H1, H2, H3
probes.db (akkumuliert, run_id pro Lauf)
    ↓  StateManager::reload_priors() → Kalman1D
    ↓  sim_trader::SimTrader::on_tick() (Sim-Engine)
    ↓  sim_feedback::evaluate() (Cybernetisches Feedback)
sim_config.toml (Persistierter State: PnL, Position, Builder-Fortschritt)

---

## Phase 12: High-Velocity Defense (Cybernetic Acceleration)

**Latenz-Minimierung:** Umstellung von 60s Heartbeat-Reaktion auf **Echtzeit-Reflexe**.

- **Real-time Circuit Breaker:** Checkt `session_pnl` bei JEDEM L2-Tick. Stoppt im Millisekundenbereich bei Schwellen-Überschreitung.
- **Momentum-based Spread Scaling:**
  - Berechnet `price_slope` über die letzten 10 Ticks.
  - Formel: `momentum_mult = 1.0 + (slope.abs() / mid * 10_000.0).powf(1.5).min(5.0)`
  - Effekt: Spreads weiten sich bei "Vertical Moves" (Fahnenstangen) bis zu 6-fach aus.
- **Inventory Skewing:**
  - Zieht Quotes weg von der gefährdeten Seite.
  - `bid_px = mid * (1.0 - (half_spread * bid_skew) / 10_000.0)`
  - `bid_skew = (1.0 + pos_ratio).powi(2)` (wenn Long).
- **Dual-Frequency Feedback:**
  - **Responder (1s):** Prüft sekündlich auf PnL-Shocks (>50bps/min) → Sofort-Härtung.
  - **Stabilizer (60s):** Langfristige Parameter-Optimierung.


## Phase 21: Autonomous Weights Calibration (v2.4.0)

**Ziel:** Vollständiger cybernetischer Loop durch automatische Refinierung der Signal-Gewichtung (`active_weights`) basierend auf PnL-Korrelationen.

- **profit_audit.rs:** Führt Korrelations-Analysen zwischen Marktfaktoren (`Regime`, `Kalman`, `Z-Velocity`) und realisiertem PnL durch.
- **Persistence:** Speichert Ergebnisse (`regime_corr`, `kalman_corr`, `velocity_corr`, `num_trades`) in `data/weights_config.json`.
- **Dynamic Loader (`ProfileBuilder`):**
    - **Safety Threshold:** Lädt Gewichte nur, wenn der Audit > 100 Trades umfasst.
    - **Anti-Noise Floor:** Jeder Faktor erhält ein Mindestgewicht von **5%** (`max(0.05)`), um Sensoren auch bei geringer Korrelation "wach" zu halten.
    - **Normalization:** $\sum Weight_i = 1.0$.
    - **EMA Damping:** `new_weight = (old_weight * 0.7) + (audit_weight * 0.3)`. Verhindert "Jumping Weights" bei volatilen Audit-Fenstern.
    - **Correlation Sign Awareness:** Invertiert Faktoren automatisch, falls die Korrelation mit dem PnL negativ ist (`if sign < 0 { 1.0 - factor }`).
        - *Beispiel:* Wenn `z_velocity` negativ korreliert (niedrige Velocity = besserer PnL), erhöht ein niedriger Wert den `confidence_score`.

---

## Phase 23: Convex Scaling Engine (v2.3.0)

**Logic:** Dynamische Positionsanpassung zur Maximierung von Alpha-Phasen.

- **Confidence Score:** Berechnet aus gewichteten Faktoren (Regime, Kalman, Z-Velocity, VPIN, Informed Pressure).
- **Convex Sizing:** Skaliert die Ordergröße bis zu **2.5x** basierend auf der Konfidenz.
- **House Money Turbo:**
    - Wenn `session_pnl > 0`: Der Konfidenz-Boost wird um den Faktor **1.7x** verstärkt.
    - Wenn `session_pnl < 0`: Boost wird gedämpft (0.5x) oder nur bei extremer Konfidenz (>0.85) erlaubt.
- **Sensitive Exits:** Wenn `multiplier > 1.5`, werden `TP-Threshold` (1.0 bps) und `Gravity-Stop` (50% Puffer) verschärft, um "Big Bets" schneller zu sichern.
- **Margin Safety:** Hard-Cap bei 90% der verfügbaren Margin (`balance * leverage * 0.9`).

---


## Phase 27: Training Cycle & H4 Prep (v2.4.3)

**Ziel:** Vollständige Autonomie durch periodische Selbst-Korrektur und Session-Awareness.

- **Graceful Training Cycle**: 
    - **Trigger**: Jede Stunde (`training_heartbeat`) oder nach jedem erfolgreichen `H1-H4` Probe-Lauf.
    - **Safety**: Refresh der Gewichte erfolgt NUR, wenn `position.abs() < 0.01`, um "Spread-Jumping" im Trade zu verhindern.
- **H4 Session-Edge-Matrix**: 
    - Analysiert MLOFI-Edge und Volatilität pro UTC-Stunde.
    - **Asia-Open Bonus**: Subtrahiert pünktlich von 00:00 bis 01:00 UTC einen Offset von **0.1** vom `ghost_z_threshold`, um die Liquiditäts-Welle der Eröffnung aggressiv abzugreifen.
- **5-Factor Cybernetic Engine**: 
    - Integration von **VPIN** und **Informed Trade Pressure** in den Confidence-Score.
- **Sign Inversion Logging**: 
    - Explizites Logging von "Factor Inversion", wenn ein Sensor negatives Alpha liefert und in einen "Alpha-Seek" Vektor gedreht wird.

---

## Phase 26: Cybernetic Enhancement (v1.6.0)

Umfassendes Upgrade zur Behebung von Inaktivität (Paralyse) und Optimierung der Performance basierend auf Marktregimen.

### 1. Opportunity Cost Monitoring (OC)
Der Bot trackt nun Quotes, die durch das Gate blockiert wurden ("Skips").
- **VirtualFillMonitor:** Prüft, ob blockierte Preise innerhalb von 10s gehandelt werden.
- **OC Feedback Loop:** Wenn `OC-Ratio > 0.60` über 5 Min, wird `ghost_z_threshold` automatisch um 0.05 gesenkt (Heilung).
- **Tau-Adjustment:** Bei extrem hohem OC (>0.70) werden `tau_ms` Werte temporär um 10% gesenkt, um Liquidität aggressiver zu suchen.

### 2. Confidence Bridge & Z-Floor
Übergang von binärer Filter-Logik zu einem vertrauensbasierten Modell.
- **Boosters:** Hoher `stationary_score` (+0.3) und `mee_score` (>80.0, +0.25) senken die effektive Gate-Schwelle.
- **Z-Floor:** Garantiert ein Mindest-Aktivitätslevel (`z_floor = 0.35`) bei hoher Stationarität oder Gravity, um Total-Lockout zu verhindern.

### 3. Leverage Safety Belt
Dynamische Skalierung der Ordergröße basierend auf Konfidenz und Risiko.
- **Formel:** `effective_leverage = base_leverage * (1.0 - inventory_risk_score).max(0.1) * confidence_boost`
- Verhindert Over-Leveraging bei hohem Inventar-Risiko.

### 4. Regime-Specific & Asymmetric Pricing
- **Regime Weights:** Unterschiedliche Gewichtung der Z-Komponenten in Oszillatorisch (MRP/Entropy Fokus), Expansiv (MLOFI Fokus) und Fragmentiert (Ghost/MRP Fokus).
- **Asymmetric Spread/Size:** Engere Spreads und größere Sizes in Trendrichtung (`mlofi_exp`); weiträumigerer Schutz gegen den Trend.
- **Asymmetric Toxicity:** Trend-bewusstes VPIN-Scaling. Kaufdruck ist toxisch bei Aufwärtstrends (Spreads unten weiten, oben verengen).
- **Mean-Reversion-Magnet:** Forciert Verkäufe bei hohem Long-Bestand und steigendem Risiko, gedämpft durch Gravity.

---

## Audit-Ergebnisse (v1.6.0 Final Run)

| Metrik | Classic (v0.1.1) | Cybernetic (v1.6.0) |
|--------|------------------|---------------------|
| Total Fills | 40 | 37 |
| Skip Rate (%) | 0.0% | 0.0% |
| OC-Ratio | 0.00 | 0.00 |
| Net PnL (bps) | −47.224 | **−2.700** |
| **Alpha Gain** | -- | **+44.524 bps (+94.3%)** |

---

## Phase 28: Cybernetic Hardening v3.0.3+ ("Ahrimal-Sicher")

**Ziel:** Vollständiger Schutz vor Flash-Crashes, toxischen Flows und Equity-Blutungen.

- **Toxicity-Memory-Latch (60s):** Wenn `OC-Ratio > 0.80`, wird ein globaler Zeitstempel gesetzt. Der Bot bleibt für **60 Sekunden** im "Defense Mode" (Boost gedrosselt auf 0.1x), um den Orderbuch-Flip abzuwarten.
- **Slippage-Gate (Protect-Mode):** Aktiv bei `realized_pnl > +100 bps`. Wenn `estimated_slippage > 2.0 bps`, wird das Quoting sofort eingestellt. Wir schützen Gewinne durch Untätigkeit.
- **Drawdown-Lock (Equity-Peak-Trailing):** Wenn der PnL um mehr als **15 bps** vom Peak abweicht, erfolgt eine `emergency_liquidation` und ein vollständiger `trading_lock`.
    
**Telemetrie v3.0.3:**
- Vollständiger Export von `mark_px` und `drawdown` an das Dashboard.
- UI-Status: `🔒 LOCKED` bei Drawdown-Hit, `⚠️ DEFENSE` bei Latch-Active.

---

## Phase 25: Shutdown Hardening (Windows Invariants)

**Graceful Shutdown Invariants:**
- **Immediate Save:** `SimPersistence` wird sofort nach `Ctrl+C` gesichert.
- **Probe Timeout:** Der Bot wartet maximal **10 Sekunden** auf eine aktive Probe Suite.
- **Force Exit:** Bei Überschreitung des Timeouts erfolgt ein harter Abbruch, um Hänger zu vermeiden.
- **WAL Checkpoint:** `Storage::drop` erzwingt `PRAGMA wal_checkpoint(TRUNCATE)`.

---

## Cybernetisches Gedächtnis (Phase 4–6)

**sim_config.toml:**
- Enthält `[config]` (Parameter) und `[state]` (Ergebnisse).
- Wird bei jedem Heartbeat (60s) und bei `Ctrl+C` (Graceful Shutdown) gespeichert.
- **Robustheit:** Verwendet `#[serde(default)]`, um Resets bei Schema-Änderungen zu verhindern.

**Adaptive Logik (SimFeedback):**
- **Hysterese (±0.15):** Verhindert Oszillationen des `ghost_z_threshold`.
- **Update-Cooldown:** Parameter werden maximal alle 3 Heartbeats angepasst.
- **Metriken:** Nutzt Gate-Ratio (Skips/Quotes) und PnL-Trends zur Selbstoptimierung.

**Fortschritts-Persistenz:**
- `ProfileBuilder` Zähler (`l2_update_count`) werden im `SimState` gesichert.
- "Profil-Schwelle noch nicht erreicht" startet nach Reboot verlustfrei dort, wo er unterbrochen wurde.

---

## probes.db Schema

```sql
probe_runs        -- run_id PK, started_at, finished_at, l2_rows_used, modules
h1_flow_cal       -- run_id, window_ms, decay, pearson_r, accuracy_1tick, accuracy_5tick,
                  --   edge_bps_mean/p25/p50/p75/p90, sharpe_proxy, n_samples
h2_ghost_timing   -- run_id, ghost_z_threshold, ghost_direction, bin_start_ms, bin_end_ms,
                  --   count, direction_accuracy, median/p25/p75/p90_move_bps, mean_move_bps
h3_regime_edge    -- run_id, regime_label, funding_regime, ghost_direction, ghost_z_bucket,
                  --   count, min_samples_ok, edge_bps_mean/std/p25/p50/p75/p90, win_rate, sharpe_proxy
mm_kalman_priors  -- run_id, recorded_at, baseline_bps, variance, process_noise, sensor_noise, n_samples
```

---

## Probe-Modules — Übersicht

| Modul | Funktion | Output | In probes.db |
|-------|----------|--------|-------------|
| **S** Shlong | Feature-Extraktion | shlong_results.csv | Nein (zu groß) |
| **M** Decay | Edge-Decay, MAE/MFE | m1-m5 CSVs | Nein |
| **O** Objection | Exit-Simulation | o1-o7 CSVs | Nein |
| **A** Orderflow | Buchstruktur-Analyse | orderflow CSVs | Nein |
| **MM** Market | Adverse Selection, Fill-Prob, Kalman-Export | mm_probe_results.csv | ✅ mm_kalman_priors |
| **H1** Flow-Cal | mlofi 12 Fenster × 10 Decays | flow_calibration.csv | ✅ h1_flow_cal |
| **H2** Ghost | Ghost-Timing, dyn. Schwellen, 8 Zeitbins | ghost_timing.csv | ✅ h2_ghost_timing |
| **H3** Regime | Regime×Funding×Ghost 81 Combos | regime_edge.csv | ✅ h3_regime_edge |

**S/M/O/A:** Diagnose-Module, CLI-only, nicht in run_embedded().
**MM/H1/H2/H3:** Kybernetische Kalibrierungs-Module, laufen in run_embedded().

**WICHTIG:** Alle Probe-Module haben nur `run_with_store(conn, out_dir, pconn, run_id)`.
Kein `run()` Wrapper, kein `dummy_pconn()`. `run_id=0` → kein DB-Write.

---

## H1-Ergebnis (empirisch, 84k Ticks)

**Gewinner: window=468ms (2× HYPE-Tick), Decay fast irrelevant**

| window_ms | decay | pearson_r | acc_1tick | acc_5tick | sharpe |
|-----------|-------|-----------|-----------|-----------|--------|
| 468 | 0.50 | 0.2353 | 0.4251 | 0.5415 | 0.2132 |
| 468 | 0.10 | 0.2226 | 0.4194 | 0.5403 | 0.2035 |
| 117/234 | alle | 0.0000 | 0.0000 | 0.0000 | 0.0000 |

→ Fenster < 1 Tick-Zyklus = kein Signal. Fenster > 1s → Signal fällt stark ab.
→ acc_5tick (0.54) > acc_1tick (0.43): Signal sagt 5-Tick-Richtung besser voraus → **Reversion-Charakter**.
→ **Implementiert in main.rs v5** als `VecDeque<(u64, f64)>` Rolling Window.

---

## H2-Erkenntnisse (v2)

**ghost_z-Schwellen:** Effektiver Threshold ist 1.5, nicht 3.0+.
Bei 84k Ticks: ~3.8k Events bei threshold=1.5, 0 Events bei threshold≥3.

**v2-Fix:** `compute_dynamic_thresholds()` aus Quantilen der tatsächlichen ghost_z-Verteilung:
- Feste Untergrenze 1.5 bleibt immer erhalten
- Kandidaten: p50, p75, p90, p95, p99 der Events mit ghost_z ≥ 1.5
- Deduplizierung: Abstand < 0.2 → verworfen
- Zeitbins: `[0, 117, 234, 468, 936, 2000, 5000, 10000]` ms (HYPE-Takt-aligned)

---

## H3-Ergebnisse (v2, run_id=4)

**Valide Kombinationen (min_samples_ok=1): 9 von 81**

| Regime | Funding | Ghost Dir | Bucket | n | Edge bps | Win% | Sharpe |
|--------|---------|-----------|--------|---|----------|------|--------|
| Fragmented | neutral | neutral | low | 4.898 | **+1.800** | 88.8% | **0.804** |
| Expansive | neutral | neutral | low | 2.009 | **+1.167** | 68.1% | 0.694 |
| Oscillatory | neutral | neutral | low | 3.206 | **+0.868** | 64.5% | 0.714 |
| Expansive | neutral | ask | low | 12.299 | +0.154 | 39.0% | 0.081 |
| Oscillatory | neutral | bid | low | 10.568 | +0.029 | 31.8% | 0.019 |
| Fragmented | neutral | bid | low | 13.963 | +0.022 | 44.2% | 0.009 |
| Fragmented | neutral | ask | low | 15.367 | −0.013 | 41.7% | −0.005 |
| Expansive | neutral | bid | low | 8.408 | −0.057 | 31.2% | −0.031 |
| Oscillatory | neutral | ask | low | 13.303 | −0.097 | 28.9% | −0.061 |

**Kernbefund:**
- `ghost_direction=neutral` ist der dominante Edge-Treiber (+0.87 bis +1.80 bps, Sharpe > 0.7)
- `ghost_direction=bid/ask` ist nahezu zufällig (Edge ≈ 0, Sharpe ≈ 0)
- Funding=positive/negative: noch keine Events → Boundaries greifen erst mit mehr Daten (~72h)
- Alle 9 validen Kombos: `bucket=low` (ghost_z 1.5–low-Medium-Bereich, weil Verteilung schmal)

**H3-Quotier-Implikation:**
- Quote normal wenn `ghost_direction=neutral` → Edge vorhanden
- Quote defensiv/skip wenn `ghost_direction=bid` (OFI auf Bid-Seite) → Adverse Selection
- Quote defensiv/skip wenn `ghost_direction=ask` (OFI auf Ask-Seite) → Adverse Selection

---

## Kalman-Filter State

| Lauf | baseline_bps | variance | Q | R |
|------|-------------|----------|---|---|
| run_id=1 | 1.541 | 3.1306 | 0.0313 | 12.522 |
| run_id=2 | 1.393 | 2.7754 | 0.0278 | 11.102 |
| run_id=3 | 1.028 | 1.8464 | 0.0185 | 7.386 |
→ Baseline sinkt mit mehr Daten — Modell wird präziser.

**StateManager reload:** Nur Q und R werden aktualisiert, `x` bleibt erhalten → kein Sprung.
Fallback-Kette: `probes.db` → `kalman_config_mm.json` → Hardcoded Defaults.

---

## Phase 3 & 4: MM-Simulation — Architektur

### Ziel
`sim_trader.rs` — Virtuelle Limit-Order-Simulation parallel zum Live-Loop.
**Cybernetisches Memory:** Parameter passen sich live der Performance an.

### Entschiedene Design-Parameter (Phase 5 optimiert)

**Logik:**
- **Hysterese:** ±0.15 auf Ghost-Z Threshold (Anti-Jitter).
- **Cooldown:** 3 HB zwischen Parameter-Änderungen.
- **Persistenz:** `sim_config.toml` (Config + State).

**Quotier-Gate:** Kalman-gesteuert + H3-Ghost-Direction-Gate
```
filtered_adv_sel = state_mgr.tick_adverse_selection(proxy_bps)

Quote-Breite:  half_spread = filtered_adv_sel * SPREAD_MULTIPLIER
Quote-Gate:    if ghost_direction == neutral → quote normal
               if ghost_direction == bid    → skip bid quote (Adverse Selection Guard)
               if ghost_direction == ask    → skip ask quote
               if filtered_adv_sel > ADV_SEL_HARD_CAP → skip both sides
```

**Tracking (vollständig):**
- Virtuelle Limit Orders (bid + ask, je nach Gate)
- Fill-Simulation: Fill wenn `trade.price <= bid_px` (für Bid) / `>= ask_px` (für Ask)
- PnL in USD: `(exit_mid - entry_mid) * size * direction`
- Position-Tracking: Long/Short/Flat, Max Position Cap
- Fill-Prob aus MM-Probe (Referenz, nicht hart verwendet)
- Sim-Heartbeat im Log: alle 500 Ticks

**Architektur: `sim_trader.rs` (inline in main binary)**
```rust
pub struct SimTrader {
    pub position: f64,       // long > 0, short < 0
    pub entry_mid: f64,
    pub realized_pnl: f64,
    pub total_fills: u64,
    pub bid_order: Option<VirtualOrder>,
    pub ask_order: Option<VirtualOrder>,
    // Statistiken:
    pub fills_bid: u64,
    pub fills_ask: u64,
    pub ticks_quoted: u64,
    pub ticks_skipped_gate: u64,
}

pub struct VirtualOrder {
    pub price: f64,
    pub size: f64,
    pub placed_at_ts: u64,
}

impl SimTrader {
    pub fn on_tick(&mut self, mid: f64, spread_bps: f64,
                   filtered_adv_sel: f64, ghost_dir: GhostDirection,
                   trades: &[LiveTrade], ts: u64);
    pub fn log_summary(&self);  // alle 500 Ticks
}
```

**Konstanten (Startpunkt, empirisch anzupassen):**
```rust
const SIM_SIZE: f64 = 1.0;               // HYPE pro Fill
const SPREAD_MULTIPLIER: f64 = 1.5;      // half_spread = adv_sel * 1.5
const ADV_SEL_HARD_CAP: f64 = 3.0;       // bps — über diesem Wert kein Quote
const MAX_POSITION: f64 = 5.0;           // max ±5 HYPE
const ORDER_REFRESH_MS: u64 = 468;       // neu quotieren alle 468ms (= 1 HYPE-Tick)
const MAX_LOSS_BPS_SESSION: f64 = 500.0; // Phase 8: Emergency Stop
const START_CAPITAL_USD: f64 = 200.0;    // Phase 10: Performance-Basis
```

**Integration in main.rs:**
```rust
// Initialisierung:
let mut sim = SimTrader::new();

// Im L2-Tick-Loop (nach Kalman-Update):
let ghost_dir = /* aus book_integrity */ ;
sim.on_tick(mid, spread_bps, filtered_adv_sel, ghost_dir, &recent_trades, ts);

// Im Heartbeat-Log:
// "Sim: pos={:.2} pnl={:.4} fills={} | quoted={} skipped={}"
```

---

## DB-Schema (hype.db)

```sql
-- Alle Tabellen OHNE symbol-Spalte (single-asset)
l2_book:  timestamp PK, mid, spread_bps, ofi,
          b1_px..b20_px, b1_sz..b20_sz,
          a1_px..a20_px, a1_sz..a20_sz
trades:   timestamp, side('B'/'S'), price, size, usd_volume, trade_id PK
          INDEX idx_trades_ts ON trades(timestamp)
context:  timestamp PK, mark_px, funding_rate, open_interest, day_volume
```

**KRITISCH:** NIE `l2_book_deep`, `trades_raw`, `context_raw`.

---

## Architektur-Invarianten

**I — Kybernetisches Prinzip:** Kein `#[allow(dead_code)]`. Jede Struktur instanziiert,
jedes Feld löst eine Operation aus. 0 Warnings = Pflicht.

**II — Dreischritt bei Warnungen:**
1. Struktur-Check: Was fehlt der Datei um ihren Zweck zu erfüllen?
2. Aktive Instanziierung: Konstruktor / Process-Loop
3. Funktionaler Nachweis: Mindestens ein Feld löst eine Operation aus

**III — SQL:** Immer `l2_book`, `trades`, `context`. Nie _deep, _raw.

**IV — HYPE-only:** Kein `symbol`-Filter in SQL, kein `symbol`-Feld in `L2Snapshot`.

**V — WAL-Shutdown:** `Storage::drop()` → `PRAGMA wal_checkpoint(TRUNCATE)`.
`main.rs` fängt `ctrl_c()` → wartet auf laufende Probe → `break` → Drop.

**VI — QuantumAnalyzer:**
```rust
let quantum = QuantumAnalyzer::new(1000.0);
let ofi = quantum.calculate_energy_state(b1_sz, a1_sz, dt);
let absorption = QuantumAnalyzer::absorption_from_levels(&new_bids, &new_asks);
// NICHT: absorption_density() — existiert nicht mehr!
```

**VII — Probe-Module:** Nur `run_with_store(conn, out_dir, pconn, run_id)`.
Kein `run()` Wrapper, kein `dummy_pconn()`.

**VIII — Windows OS Error 32:** Tritt auf wenn hype-Binary läuft und hype_probes
gleichzeitig in denselben `target/release/` schreibt. Fix: Bot stoppen vor `cargo build`.

**IX — probes_db_path ist ein Verzeichnis:**
```rust
// main.rs: probes_db_path = "data/probes"   ← Verzeichnis
// probe_store::open_probes_db_at() hängt "/probes.db" selbst an
// NIEMALS "data/probes.db" übergeben
```

**X — Dashboard Export:**
Erfolgt alle 15 L2-Ticks (~5s) in `data/sim_history.json` und `data/sim_history.js`.
Enthält: `timestamp`, `realized_pnl`, `unrealized_pnl`, `position`, `fills`, `gate_ratio`, `mark_px`, `confidence`, `z_score`, `regime`, `avoided_loss`.

---

## hype_composite_z — Formel

```rust
let impact_penalty = (normalized_impact * 2.0).clamp(0.0, 0.15);
let jump_penalty   = (jump.avg_jump_size * 10.0).clamp(0.0, 0.10);
let ghost_z_norm   = (integrity.ghost_z / 10.0).clamp(0.0, 1.0);
let entropy_inv    = 1.0 - regime.entropy_z;

let hype_composite_z = (
    0.40 * mlofi_exp.clamp(-1.0, 1.0).abs()
  + 0.25 * ghost_z_norm
  + 0.20 * entropy_inv
  + 0.15 * regime.mean_reversion_pressure
  - impact_penalty
  - jump_penalty
).clamp(0.0, 1.0);
```

---

## Bekannte Fallstricke

### 1. `absorption_density()` existiert nicht
```rust
// FALSCH: QuantumAnalyzer::absorption_density(&row)
// RICHTIG: QuantumAnalyzer::absorption_from_levels(&new_bids, &new_asks)
```

### 2. L2Snapshot hat kein `symbol`-Feld
```rust
// FALSCH: L2Snapshot { symbol: "HYPE".to_string(), timestamp, bids, asks }
// RICHTIG: L2Snapshot { timestamp, bids, asks }
```

### 3. probes_db_path ist Verzeichnis, nicht Datei
```rust
// RICHTIG: probes_db_path = "data/probes"
// FALSCH:  probes_db_path = "data/probes.db"  ← probe_store hängt /probes.db selbst an
```

### 4. Ambiguous float literals
```rust
// FALSCH:  (1.0 / (1.0 + x)).clamp(0.1, 0.99)
// RICHTIG: (1.0_f64 / (1.0_f64 + x)).clamp(0.1, 0.99)
```

### 5. config.rs — nur PathBuf
```rust
use std::path::PathBuf;  // RICHTIG — Path nie direkt nutzen
```

### 6. H3 load_funding_map Lifetime
```rust
// FALSCH: stmt.query_map(...).unwrap_or_else(|_| Box::new(std::iter::empty()))
// RICHTIG: let x = match stmt.query_map(...) { Ok(r) => r.filter_map(...).collect(), Err(_) => vec![] }; x
```

---

## Offene Punkte / Nächste Schritte

| Priorität | Aufgabe | Status |
|-----------|---------|--------|
| 🔴 | **H4 hype_session_edge** — hour_utc × weekday Edge-Matrix | NÄCHSTE AUFGABE |
| 🟡 | **Continuous Calibration** — Trigger für `profit_audit` in `main.rs` integrieren | PENDING |
| 🟢 | **H3 Funding-Gate** — positive/negative greifen erst mit ±Funding-Events | Wächst mit Zeit |

---

## Laufstatus / Datenrate

- ~108 L2-Rows/min (bei 234ms avg tick gap)
- ~5.000 L2-Rows / 45min (PROBE_RETRIGGER_ROWS)
- Probe-Trigger: alle 5.000 neue L2-Rows → spawn_blocking
- Probe-Laufzeit: ~58s für alle 8 Module auf 84k Ticks
- Log-Format Heartbeat: `L2:N | Trades:N | Ctx:N | Builder: L2=N TR=N | Probe: ✅/🔬`
- Log-Format Sim (geplant): `Sim: pos={:.2} pnl={:.4}bps fills={} | quoted={} skipped={}`
