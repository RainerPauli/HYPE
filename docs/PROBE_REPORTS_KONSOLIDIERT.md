# THE ALLIANCE — Konsolidierte Probe-Reports
## Vollständige empirische Erkenntnisse aller 5 Auswertungen
### Stand: 2026-03-11 | Datenbasis: ~4,2 Mio. Ticks, 15 Assets

---

## Übersicht: Welche Proben liefern was

| Probe | Datenbasis | Liefert | Status |
|-------|-----------|---------|--------|
| **SHLONG v4.0** | 4.197.854 Zeilen | OFI/Vel-Schwellen, Ghost-Richtung, 3-Filter-Ortho | ✅ |
| **MM Probe** | 699.906 Zeilen | Market-Maker-Eignung per Asset | ✅ |
| **Decay Probe** | 48.677 Zeilen × 5 Module | Stop-Loss, Tau-Baseline, Signal-Persistenz, Buchtiefe | ✅ |
| **Objection Probe** | 9 CSVs | Tau-Peak (Long/Short), Exit-Simulation, Ghost-Buckets, Maker-Feasibility | ✅ |
| **Orderflow Probe** | Long/Short Feinraster | Tau ×0.75 operativ, mlofi_exp Decay per Asset, CTX-Filter | ✅ |

---

## A. EXIT-ZEIT (tau_ms) — Operativ kalibriert, Long/Short getrennt

**Quelle:** Orderflow Probe Modul A (Feinraster 2s–600s) + O1 als Referenz.  
**Operative Formel:** `op_tau = peak_ms × 0.75`

> **Kritisch:** 9 von 15 Assets haben sehr asymmetrische Long/Short Tau-Werte (⚠). Ein einziger tau_ms-Wert pro Asset ist statistisch falsch — er trifft weder Long noch Short richtig.

| Asset | Long Peak | Op. Long | Short Peak | Op. Short | Asymmetrie |
|-------|-----------|----------|-----------|----------|-----------|
| APT | 55.000ms | **41.250ms** | 80.000ms | **60.000ms** | moderat |
| DOT | 300.000ms | **225.000ms** | 300.000ms | **225.000ms** | symmetrisch |
| ENA | 600.000ms | **450.000ms** | 80.000ms | **60.000ms** | ⚠ stark |
| HYPE | 300.000ms | **225.000ms** | 360.000ms | **270.000ms** | moderat |
| LIT | 150.000ms | **112.500ms** | 240.000ms | **180.000ms** | moderat |
| MORPHO | 25.000ms | **18.750ms** | 30.000ms | **22.500ms** | gering |
| PENGU | 480.000ms | **360.000ms** | 540.000ms | **405.000ms** | gering |
| POL | 480.000ms | **360.000ms** | 180.000ms | **135.000ms** | ⚠ stark |
| PUMP | 8.000ms | **6.000ms** | 40.000ms | **30.000ms** | ⚠ stark |
| SUI | 15.000ms | **11.250ms** | 40.000ms | **30.000ms** | ⚠ stark |
| VVV | 180.000ms | **135.000ms** | 360.000ms | **270.000ms** | moderat |
| XPL | 105.000ms | **78.750ms** | 600.000ms | **450.000ms** | ⚠ stark |
| ZRO | 180.000ms | **135.000ms** | 50.000ms | **37.500ms** | ⚠ stark |
| kPEPE | 540.000ms | **405.000ms** | 90.000ms | **67.500ms** | ⚠ stark |
| LINEA | — | — | — | — | ⚠ keine Daten |

**Warum LINEA fehlt:** OFI-Spalte in shlong_results.csv für LINEA immer 0 → zu wenige Ticks oder Datenfehler. DB-Check empfohlen.

**Für `warmup.rs`:** `exit_time_tau` bei ActiveTrade-Erstellung:
```rust
exit_time_tau: ev.timestamp + if ev.signal > 0.0 {
    qa.thresholds.tau_ms_long as i64
} else {
    qa.thresholds.tau_ms_short as i64
},
```

---

## B. STOP-LOSS — Per Asset, preis-basiert (nicht leverage-multipliziert)

**Quelle:** Decay Probe M2 (MAE p75 aus 48.677 Trades).  
**O2-Befund:** Stop-only schlägt Time-only (−4.67 vs −5.72 bps). Stop-Loss ist wichtiger als Time-Exit.  
**Kritisch:** Aktuelles `STOP_LOSS_PCT = 0.005` (50 bps) ist 4–10× zu weit.

| Asset | MAE p75 (bps) | Stop-Loss Pct | Notiz |
|-------|--------------|--------------|-------|
| POL | 4.6 | **0.00046** | engster Stop |
| MORPHO | 5.8 | **0.00058** | |
| DOT | 5.9 | **0.00059** | |
| ENA | 6.9 | **0.00069** | |
| APT | 7.3 | **0.00073** | |
| kPEPE | 7.6 | **0.00076** | |
| PUMP | 7.7 | **0.00077** | |
| ZRO | 8.1 | **0.00081** | |
| HYPE | 8.9 | **0.00089** | |
| LINEA | 9.0 | **0.00090** | |
| SUI | 9.6 | **0.00096** | |
| LIT | 9.7 | **0.00097** | |
| XPL | 11.4 | **0.00114** | |
| PENGU | 11.2 | **0.00112** | |
| VVV | 13.3 | **0.00133** | breitester Stop |

**Implementierung in `should_exit()`:**
```rust
// raw_pnl = Preisveränderung als Anteil (nicht leverage-multipliziert)
if raw_pnl < -(thresholds.stop_loss_pct) {
    return (true, "🛑 Stop-Loss");
}
```

**Trailing-Stop (SHLONG D):** p75 Adverse = 0 für die meisten Assets → Trailing-Stop nicht kalibrierbar. Time-Exit dominiert.

---

## C. OPTIMALES ENTRY-SIGNAL — Per Asset (imb_l1 vs mlofi_exp)

**Quellen:** Objection Probe O5 + Decay M4.

### O5-Ergebnis (bestes Signal je Asset):

| Asset | Bestes Signal | Lift | Notiz |
|-------|--------------|------|-------|
| APT | **imb_l1** | 2.68x | |
| DOT | **imb_l1** | 2.53x | |
| ENA | **imb_l1** | 2.52x | |
| HYPE | **mlofi_exp** | 2.77x | mlofi_exp = exponentiell gewichtet über 20 Ebenen |
| LINEA | **mlofi_exp** | 3.14x | |
| LIT | **mlofi_exp** | 3.39x | |
| MORPHO | **imb_l1** | 3.90x | |
| PENGU | **mlofi_exp** | 2.36x | |
| POL | **imb_l1** | 1.83x | |
| PUMP | **mlofi_exp** | 4.55x | |
| SUI | **imb_l1** | 2.50x | |
| VVV | **imb_l1** | 5.08x | |
| XPL | **imb_l1** | 2.55x | |
| ZRO | **imb_l1** | 3.71x | |
| kPEPE | **imb_l3** | 4.04x | L3, nicht L1 |

**Wichtig:** L10 ≠ mlofi_exp. Decay M4 hatte HYPE/LIT mit L10 gelistet — O5 korrigiert das. mlofi_exp (Decay 0.3 global, s. Modul E für per-Asset) ist besser.

---

## D. mlofi_exp DECAY-PARAMETER — Per Asset optimiert

**Quelle:** Orderflow Probe Modul B.  
**Aktuell:** Hardcoded Decay = 0.3 global.

| Asset | Aktuell | Optimal | Änderung |
|-------|---------|---------|---------|
| APT | 0.3 | **0.1** | ⚠ ÄNDERN |
| DOT | 0.3 | **0.1** | ⚠ ÄNDERN |
| ENA | 0.3 | **0.2** | ⚠ ÄNDERN |
| HYPE | 0.3 | **0.1** | ⚠ ÄNDERN |
| LIT | 0.3 | **1.0** | ⚠ ÄNDERN |
| MORPHO | 0.3 | **1.0** | ⚠ ÄNDERN |
| PENGU | 0.3 | **0.2** | ⚠ ÄNDERN |
| POL | 0.3 | **0.2** | ⚠ ÄNDERN |
| PUMP | 0.3 | **0.1** | ⚠ ÄNDERN |
| SUI | 0.3 | **0.2** | ⚠ ÄNDERN |
| VVV | 0.3 | **0.2** | ⚠ ÄNDERN |
| XPL | 0.3 | **0.3** | ✓ optimal |
| ZRO | 0.3 | **0.2** | ⚠ ÄNDERN |
| kPEPE | 0.3 | **0.1** | ⚠ ÄNDERN |

**Status:** Noch nicht implementiert. Betrifft `registry.rs::ghost_liquidity_ratio_20` und `mlofi_20`. Niedriger Decay = flachere Gewichtung über Buchebenen; höherer Decay = stärkere Konzentration auf L1.

---

## E. OFI/VEL ENTRY-SCHWELLEN — Per Asset (Nelder-Mead-Kandidaten)

**Quelle:** SHLONG Probe Sektion N.2 (beste Grid-Kombination per Asset und Regime).

### MM-Assets (9 Assets):

| Asset | OFI Min (d1) | Vel Min (d2) | n | Lift | Kombination |
|-------|-------------|-------------|---|------|------------|
| APT | 0.503 | 1.575 | 647 | 2.017x | ofi_q=0.90, vel_q=0.90 |
| DOT | 0.520 | 1.439 | 750 | 3.087x | ofi_q=0.90, vel_q=0.90 |
| ENA | 0.541 | 0.257 | 2.115 | 2.089x | ofi_q=0.90, vel_q=0.70 |
| MORPHO | 0.469 | 1.533 | 702 | 2.303x | ofi_q=0.90, vel_q=0.90 |
| PENGU | 0.488 | 1.558 | 840 | 2.026x | ofi_q=0.90, vel_q=0.90 |
| POL | 0.441 | 1.504 | 663 | 1.617x | ofi_q=0.90, vel_q=0.90 |
| PUMP | 0.537 | 0.294 | 2.970 | 2.335x | ofi_q=0.80, vel_q=0.80 |
| XPL | 0.523 | 1.457 | 1.377 | 3.784x | ofi_q=0.90, vel_q=0.90 |
| kPEPE | 0.550 | 0.890 | 1.485 | 2.666x | ofi_q=0.90, vel_q=0.80 |

### DIRECTIONAL-Assets (5 Assets):

| Asset | OFI Min (d1) | Vel Min (d2) | n | Lift | Kombination |
|-------|-------------|-------------|---|------|------------|
| HYPE | 0.523 | 1.658 | 1.727 | 11.649x | ofi_q=0.80, vel_q=0.90 |
| LIT | 0.505 | 1.477 | 1.562 | 4.542x | ofi_q=0.90, vel_q=0.90 |
| SUI | 0.558 | 1.688 | 756 | 6.728x | ofi_q=0.90, vel_q=0.90 |
| VVV | 0.507 | 1.609 | 660 | 3.016x | ofi_q=0.90, vel_q=0.90 |
| ZRO | 0.490 | 1.602 | 729 | 4.997x | ofi_q=0.90, vel_q=0.90 |

**Implementierung:** `ofi_min_entry` und `vel_min_entry` als `AssetThresholds`-Felder. Kandidaten für Nelder-Mead (außer tau und stop_loss — diese werden direkt gesetzt).

---

## F. GHOST-RATIO RICHTUNG — Per Asset

**Quelle:** Objection Probe O3 + SHLONG Sektion L (3-Filter Ortho).

**Globale Regel:** Höherer Ghost = stärker direktionaler Move (Täuschungsmanöver großer Spieler).

| Ghost Bucket | Ø Lift (global) |
|-------------|----------------|
| 0.0–0.1 | 1.94x |
| 0.1–0.2 | 1.80x |
| 0.2–0.4 | 2.44x |
| 0.4–0.6 | 3.20x |
| **>0.6** | **4.96x** |

### Ghost-Ausnahmen (invertierte Logik):

| Asset | Optimaler Bucket | Max Lift | Logik |
|-------|-----------------|---------|-------|
| VVV | **0.0–0.1** | 8.47x | invertiert — niedriger Ghost besser |
| POL | **0.4–0.6** | 2.33x | mittelgünstig |
| LINEA | **0.1–0.2** | 4.98x | invertiert |
| Alle anderen | **>0.6** | variabel | Standard |

**SHLONG L — Ghost als 3. Filter (Δlift nach Hinzufügen von ghost_ratio > X):**
- HYPE: ghost > 0.60 → +19.25x Lift (größter einzelner Booster im gesamten Report)
- ZRO: ghost > 0.60 → +2.67x Δlift
- ENA: ghost > 0.40 → +2.43x Δlift
- LIT: ghost > 0.55 → +3.00x Δlift
- SUI: ghost > 0.80 → +3.22x Δlift
- kPEPE: ghost > 0.05 → +4.45x Δlift (sehr niedrige Schwelle!)

**Widerspruch aufgelöst:** MM-Report (r=−0.17) bezieht sich auf Maker-Strategie (niedriger Ghost = echte Liquidität = besser für MM). SHLONG bezieht sich auf direktionale Taker-Strategie (hoher Ghost = Täuschung = bevorstehende Bewegung). Kein Widerspruch — verschiedene Strategien.

---

## G. SIGNAL-PERSISTENZ (Consec-Filter)

**Quelle:** Decay Probe M3.

**Fazit aus O6:** Median-Delay zwischen konsekutiven Signalen = ~9s (Range: 6.5–14.3s). 500ms-Guard als Mindestschutz vertretbar. Echter Consec-Lift muss Spread-Kosten decken.

| Asset | Lift bei consec≥1 | Aktivierungsrate | Urteil |
|-------|------------------|----------------|--------|
| MORPHO | +87% | 11% | **WARTEN EMPFOHLEN** |
| ZRO | +75% | 11% | **WARTEN EMPFOHLEN** |
| kPEPE | +45% | 11% | **WARTEN EMPFOHLEN** |
| POL | +134% | 7% | GRENZWERTIG |
| DOT | +120% | 6% | GRENZWERTIG |
| LINEA | +103% | 3% | GRENZWERTIG |
| SUI | +101% | 7% | GRENZWERTIG |
| XPL | +89% | 9% | GRENZWERTIG |
| LIT | +81% | 9% | GRENZWERTIG |
| APT | +80% | 7% | GRENZWERTIG |
| VVV | +72% | 8% | GRENZWERTIG |
| ENA | +45% | 9% | GRENZWERTIG |
| PENGU | +61% | 7% | GRENZWERTIG |
| HYPE | +64% | 4% | GRENZWERTIG |
| PUMP | **+8%** | 7% | **KEIN WARTEN** |

**Achtung:** Bei MORPHO: nach 7.7s warten bleiben noch 22.5s bis tau-Peak. Machbar aber eng. Consec-Filter noch nicht implementiert — 500ms-Mindestguard in `should_enter()` als erster Schritt.

---

## H. MAKER-ENTRY FEASIBILITY

**Quelle:** Objection Probe O7.

**Ergebnis:** Maker-Entry (BEP senkt sich von 9 auf 4.5 bps) nur sinnvoll für:

| Asset | Eff. Return (500ms) | Urteil |
|-------|--------------------|----|
| **ZRO** | +2.250 | ✅ Maker-Entry sinnvoll (max 500ms) |
| **kPEPE** | +1.541 | ✅ Maker-Entry sinnvoll (max 500ms) |
| Alle anderen | negativ | ❌ Taker-Entry |

**MORPHO:** fill_prob nur 6.5%, post-fill outcome −1.079 → **zwingend Taker-Entry** (entgegen früherer Vermutung).

**Regel:** Assets mit fill_rate < 0.20 → Taker-Entry. Nur ZRO und kPEPE profitieren von Maker-Entry bei ≤500ms Fenster.

---

## I. MARKET-MAKER EIGNUNG (Passives Quoting)

**Quelle:** MM Probe (699.906 Zeilen, 14 Assets).

**Top-Korrela­tionen mit mm_edge_bps:**
- mm_edge_ask_bps (r=+0.355), spread_bps (r=+0.192), ghost_ratio (r=−0.171), micro_price_lead (r=−0.122)

### MM-geeignet (mean_edge > 0):

| Asset | Mean Edge (bps) | Fill-Prob | viable% |
|-------|----------------|----------|--------|
| **PUMP** | +0.1689 | 0.088 | 96.3% |
| **kPEPE** | +0.1366 | 0.044 | 95.3% |
| **DOT** | +0.1144 | 0.065 | 94.6% |
| **ENA** | +0.1116 | 0.049 | 94.6% |
| **POL** | +0.0861 | 0.038 | 93.9% |
| **PENGU** | +0.0654 | 0.040 | 93.3% |
| **MORPHO** | +0.0606 | 0.065 | 93.1% |
| **APT** | +0.0547 | 0.052 | 93.0% |
| **XPL** | +0.0440 | 0.121 | 92.6% |

### MM-ungeeignet (mean_edge < 0):

| Asset | Mean Edge (bps) | Ursache |
|-------|----------------|---------|
| LIT | −0.029 | hohe fill_prob = adverse selection |
| VVV | −0.077 | hohe adverse_sel_bps |
| ZRO | −0.115 | hohe reversion_bps |
| SUI | −0.450 | Mean-Reversion dominiert |
| HYPE | −0.554 | fill_prob=0.63 → sehr adverse |

**Für die MM-Komponente in `warmup.rs`:** MM-Stack nur für PUMP, kPEPE, DOT, ENA, POL, PENGU, MORPHO, APT, XPL aktivieren. HYPE, SUI, ZRO, VVV, LIT deaktivieren.

---

## J. CTX-FILTER (Premium / OI-Delta / Funding)

**Quelle:** Orderflow Probe Modul C.

| Feature | Assets mit Edge | Brauchbar? |
|---------|----------------|-----------|
| **OI-Delta** | 14/15 | ✅ als 3. Entry-Filter |
| **Funding** | 14/15 | ✅ als 3. Entry-Filter |
| **Premium** | 0/15 | ❌ kein Edge |

**Implementierung noch ausstehend.** Aktuell wird nur `funding_skew > FUNDING_SKEW_DIRECTIONAL = 0.0002` als binärer Guard genutzt. OI-Delta kann als direktionaler Bestätigungs-Filter dienen (OI wächst in Signalrichtung = Bestätigung, gegen Signalrichtung = Schwächung).

---

## K. BUCHSTRUKTUR (Lensky & Hao Näherung)

**Quelle:** Orderflow Probe Modul D.

**Ergebnis:** Alle Buchzustände (SteepBid/FlatAsk, FlatBid/SteepAsk, SymThin, SymThick, Neutral) zeigen Lift = 1.000x ohne Differenzierung. Die 4-Zustand-Approximation produziert kein verwertbares Signal. Modul D ist für die aktuelle Implementierung **nicht verwertbar**.

**Mögliche Ursache:** Buchstruktur-Zustände in der Probe zu grob definiert. CNN-basierter Ansatz (Original-Paper) würde räumliche Buchstruktur besser erfassen.

---

## L. SIGNALSTÄRKE-RANKING (SHLONG B & G)

**Beste Assets nach BEP-Erreichbarkeit bei 9 bps (Taker-Taker):**

| Asset | Lift | reach_9bps | Regime |
|-------|------|-----------|--------|
| HYPE | ~8.0x | 78.0% | DIRECTIONAL |
| SUI | 3.5x | 59.1% | DIRECTIONAL |
| LIT | 3.3x | 57.8% | DIRECTIONAL |
| ZRO | 3.0x | 56.3% | DIRECTIONAL |
| XPL | 2.8x | 59.9% | MM |
| kPEPE | 2.7x | 62.5% | MM |
| PUMP | 2.3x | 65.2% | MM |
| VVV | 2.2x | 56.6% | DIRECTIONAL |
| MORPHO | 2.1x | 56.9% | MM |
| ENA | 1.8x | 53.2% | MM |
| PENGU | 1.8x | 54.2% | MM |
| DOT | 1.6x | 53.0% | MM |
| APT | 1.6x | 53.0% | MM |

**POL:** Lift nur 1.28x, aber reach_9bps = 54.6% — gehört zu den schwächeren Assets.

---

## M. ORTHOGONALITÄTS-MATRIX (Signal-Redundanz)

**Quelle:** SHLONG Sektion M.

**Redundante Paare (|r| > 0.50) — NICHT zusammen als Filter verwenden:**
- imb_l1 ↔ ofi (r=0.987) — fast identisch
- entropy ↔ harmony (r=0.923) — fast identisch
- imb_l5 ↔ mlofi_exp (r=0.882)
- vel ↔ vel_z_10 (r=0.855)
- mlofi_flat ↔ mrp (r=1.000) — identisch

**Orthogonale Paare (|r| < 0.15) — gut für kombinierten Filter:**
- ghost_ratio ↔ ofi (r=0.008) → ideal als 3. Filter
- vpin ↔ vel (r=0.002)
- entropy ↔ vel (r=0.0002)

---

## N. IMPLEMENTIERUNGS-ROADMAP

### Schritt 1: AssetThresholds erweitern (types.rs)

Neue Felder:
```rust
pub tau_ms_long:     u64,   // operatives Long-Tau (peak × 0.75)
pub tau_ms_short:    u64,   // operatives Short-Tau (peak × 0.75)
pub stop_loss_pct:   f64,   // MAE p75 als Preis-Anteil (kein Leverage)
pub ofi_min_entry:   f64,   // per-Asset OFI-Untergrenze
pub vel_min_entry:   f64,   // per-Asset Velocity-Untergrenze
pub ghost_entry_min: f64,   // 0.0 = deaktiviert; >0 = Mindestwert
```

### Schritt 2: threshold_optimizer.rs — Lookup-Tabellen

Empirische Werte werden nach Nelder-Mead als Override gesetzt:
- `tau_ms_long`, `tau_ms_short`, `stop_loss_pct`: direkt aus Tabellen A/B
- `ofi_min_entry`, `vel_min_entry`: aus Tabelle E (Nelder-Mead darf optimieren)
- `ghost_entry_min`: initial 0.0, nach Paper-Phase aktivieren

### Schritt 3: entry_exit.rs anpassen

- Stop-Loss: `raw_pnl < -(thresholds.stop_loss_pct)` (kein `* leverage`)
- OFI-Guard: `ev.report.ofi_deep.abs() < thresholds.ofi_min_entry`
- Vel-Guard: `ev.report.velocity_1s.abs() < thresholds.vel_min_entry` (wenn > 0)
- Ghost-Guard: `ev.ghost < thresholds.ghost_entry_min` (wenn > 0)

### Schritt 4: warmup.rs — Richtungsabhängiges Tau

```rust
exit_time_tau: ev.timestamp + if ev.signal > 0.0 {
    qa.thresholds.tau_ms_long as i64
} else {
    qa.thresholds.tau_ms_short as i64
},
```

### Schritt 5: Später — mlofi_exp Decay per Asset

Betrifft `registry.rs`. Braucht eigenes AssetThresholds-Feld `mlofi_decay: f64`.

### Schritt 6: Später — CTX-Filter (OI-Delta)

Nach Implementierung der Basisschritte. OI-Delta als direktionaler Entry-Guard.

---

## O. OFFENE FRAGEN UND DATENLÜCKEN

| # | Frage | Status |
|---|-------|--------|
| 1 | LINEA — OFI immer 0 in SHLONG. DB-Check nötig (zu wenige Ticks?) | ❌ offen |
| 2 | ENA Long tau = 450s (7.5 Min) — real oder Artefakt? Datenmenge prüfen | ❌ offen |
| 3 | VVV Ghost invertiert (0.0–0.1 besser) — implementieren oder manuell prüfen? | ❌ offen |
| 4 | CTX-Filter (OI-Delta) implementieren | ❌ offen |
| 5 | mlofi_exp Decay per Asset in registry.rs | ❌ offen |
| 6 | Buchstruktur-Modul D — Verfeinerung oder aufgeben? | ❌ aufgeben |
| 7 | Consec-Filter für MORPHO/ZRO/kPEPE — 500ms Mindestguard | ❌ offen |

---

## P. SCHNELL-REFERENZ: Implementierungsfertige Lookup-Tabellen (Rust)

### tau_ms_long per Asset:
```rust
fn empirical_tau_long(symbol: &str) -> u64 {
    match symbol {
        "APT"    =>  41_250, "DOT"   => 225_000, "ENA"   => 450_000,
        "HYPE"   => 225_000, "LIT"   => 112_500, "MORPHO" =>  18_750,
        "PENGU"  => 360_000, "POL"   => 360_000, "PUMP"   =>   6_000,
        "SUI"    =>  11_250, "VVV"   => 135_000, "XPL"    =>  78_750,
        "ZRO"    => 135_000, "kPEPE" => 405_000,
        _        =>  60_000,
    }
}
```

### tau_ms_short per Asset:
```rust
fn empirical_tau_short(symbol: &str) -> u64 {
    match symbol {
        "APT"    =>  60_000, "DOT"   => 225_000, "ENA"   =>  60_000,
        "HYPE"   => 270_000, "LIT"   => 180_000, "MORPHO" =>  22_500,
        "PENGU"  => 405_000, "POL"   => 135_000, "PUMP"   =>  30_000,
        "SUI"    =>  30_000, "VVV"   => 270_000, "XPL"    => 450_000,
        "ZRO"    =>  37_500, "kPEPE" =>  67_500,
        _        =>  60_000,
    }
}
```

### stop_loss_pct per Asset:
```rust
fn empirical_stop_loss_pct(symbol: &str) -> f64 {
    match symbol {
        "APT"    => 0.00073, "DOT"   => 0.00059, "ENA"   => 0.00069,
        "HYPE"   => 0.00089, "LINEA" => 0.00090, "LIT"   => 0.00097,
        "MORPHO" => 0.00058, "PENGU" => 0.00112, "POL"   => 0.00046,
        "PUMP"   => 0.00077, "SUI"   => 0.00096, "VVV"   => 0.00133,
        "XPL"    => 0.00114, "ZRO"   => 0.00081, "kPEPE" => 0.00076,
        _        => 0.00080,
    }
}
```

### ofi_min_entry per Asset:
```rust
fn empirical_ofi_min(symbol: &str) -> f64 {
    match symbol {
        "APT"    => 0.503, "DOT"   => 0.520, "ENA"   => 0.541,
        "HYPE"   => 0.523, "LIT"   => 0.505, "MORPHO" => 0.469,
        "PENGU"  => 0.488, "POL"   => 0.441, "PUMP"   => 0.537,
        "SUI"    => 0.558, "VVV"   => 0.507, "XPL"    => 0.523,
        "ZRO"    => 0.490, "kPEPE" => 0.550,
        _        => 0.500,
    }
}
```

### vel_min_entry per Asset:
```rust
fn empirical_vel_min(symbol: &str) -> f64 {
    match symbol {
        "APT"    => 1.575, "DOT"   => 1.439, "ENA"   => 0.257,
        "HYPE"   => 1.658, "LIT"   => 1.477, "MORPHO" => 1.533,
        "PENGU"  => 1.558, "POL"   => 1.504, "PUMP"   => 0.294,
        "SUI"    => 1.688, "VVV"   => 1.609, "XPL"    => 1.457,
        "ZRO"    => 1.602, "kPEPE" => 0.890,
        _        => 0.0,   // 0.0 = deaktiviert
    }
}
```

### mlofi_exp Decay per Asset:
```rust
fn empirical_mlofi_decay(symbol: &str) -> f64 {
    match symbol {
        "APT"    => 0.1, "DOT"   => 0.1, "ENA"   => 0.2,
        "HYPE"   => 0.1, "LIT"   => 1.0, "MORPHO" => 1.0,
        "PENGU"  => 0.2, "POL"   => 0.2, "PUMP"   => 0.1,
        "SUI"    => 0.2, "VVV"   => 0.2, "XPL"    => 0.3,
        "ZRO"    => 0.2, "kPEPE" => 0.1,
        _        => 0.3,
    }
}
```

---

*Erstellt aus: analyze_mm_probe_report.txt, analyze_shlong_report.txt, decay_probe.txt, objection_probe_report.txt, analyze_orderflow_probe_report.txt*
