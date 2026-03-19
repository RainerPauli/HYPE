---
name: HYPE-Trade
description: High-grade Market Maker Simulation & Visualizer for HYPE
---

# HYPE-Trade Skill (v0.1.2)

This skill encompasses the operational logic, cybernetic safety protocols, and visualization suites of the HYPE Performance Bot.

## Core Features
- **Cybernetic Feedback**: Adaptive spread and ghost-filtering based on real-time market regimes.
- **High-Velocity Defense**: Real-time Circuit Breaker and momentum-based spread scaling (per-tick).
- **SimTrader**: Low-latency virtual order execution for risk-free strategy testing.
- **Premium Dashboard**: Glassmorphism UI with real-time ApexCharts integration (USD metrics).

## Parameters (`sim_config.toml`)
| Parameter | Default | Description |
|-----------|---------|-------------|
| `sim_size` | 1.0 | Batch size in HYPE per fill. |
| `spread_multiplier` | 1.5 | Scaling for the Kalman-filtered Adverse Selection. |
| `min_half_spread_bps` | 2.5 | Safety floor for the half-spread. |
| `max_position` | 5.0 | Virtual inventory cap (bid/ask skip). |
| `max_loss_bps_session` | 500.0 | Circuit breaker threshold (5% capital). |

## Operational Commands
- **Compile & Run**: `cargo run --bin hype --release`
- **Dashboard**: Open `dashboard/index.html` in any modern browser.

## Logic Flow
1. **L2 Ticks**: Ingested from WebSocket (~3/s).
2. **Reflex Check**: Immediate circuit-breaker and momentum analysis.
3. **Cybernetic Filter**: Kalman-filtered adverse selection determines quote width.
4. **Responder (1s)**: Emergency PnL-shock mitigation.
5. **Stabilizer (60s)**: Long-term parameter tuning.

---
*Created by Antigravity for HYPE Project Performance Analysis.*
