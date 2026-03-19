// HYPE/src/session.rs
//! Session-Zustand — Zentrale State-Verwaltung für main.rs

use std::collections::VecDeque;
use crate::analyzers::l2book_analyzer::L2Row;

// ── L2-Snapshot für Dubletten-Check ─────────────────────────────────────────
#[derive(Debug, Clone)]
pub struct L2Last {
    pub bids: Vec<(f64, f64)>,
    pub asks: Vec<(f64, f64)>,
    pub ts_ms: i64,
}

// ── Context-Snapshot ────────────────────────────────────────────────────────
#[derive(Debug, Clone)]
pub struct CtxLast {
    pub mark_px: f64,
    pub funding_rate: f64,
    pub open_interest: f64,
    pub day_volume: f64,
}

// ── Session-Zähler ──────────────────────────────────────────────────────────
#[derive(Debug, Clone, Default)]
pub struct SessionCounters {
    pub count_l2: u64,
    pub count_tr: u64,
    pub count_ctx: u64,
    pub last_probe_at_l2: u64,
}

// ── Rolling Windows ─────────────────────────────────────────────────────────
pub struct RollingWindows {
    pub ofi_window: VecDeque<(u64, f64)>,
    pub price_history: VecDeque<f64>,
    pub sim_l2_window: VecDeque<L2Row>,
}

impl Default for RollingWindows {
    fn default() -> Self {
        Self {
            ofi_window: VecDeque::new(),
            price_history: VecDeque::with_capacity(10),
            sim_l2_window: VecDeque::with_capacity(50),
        }
    }
}

impl RollingWindows {
    pub fn push_ofi(&mut self, ts_ms: u64, ofi: f64, window_ms: u64) {
        self.ofi_window.push_back((ts_ms, ofi));
        while self.ofi_window.front().map_or(false, |&(front_ts, _)| ts_ms.saturating_sub(front_ts) > window_ms) {
            self.ofi_window.pop_front();
        }
    }

    pub fn mlofi_window(&self) -> f64 {
        if self.ofi_window.is_empty() { return 0.0; }
        let sum: f64 = self.ofi_window.iter().map(|(_, v)| v).sum();
        (sum / self.ofi_window.len() as f64).clamp(-1.0, 1.0)
    }

    pub fn push_price(&mut self, price: f64) {
        self.price_history.push_back(price);
        if self.price_history.len() > 10 { self.price_history.pop_front(); }
    }

    pub fn price_slope(&self) -> f64 {
        if self.price_history.len() < 2 { return 0.0; }
        let first = *self.price_history.front().unwrap();
        let last = *self.price_history.back().unwrap();
        (last - first) / self.price_history.len() as f64
    }

    pub fn push_l2_row(&mut self, row: L2Row) {
        self.sim_l2_window.push_back(row);
        if self.sim_l2_window.len() > 50 { self.sim_l2_window.pop_front(); }
    }

    pub fn clear(&mut self) {
        self.ofi_window.clear();
        self.price_history.clear();
        self.sim_l2_window.clear();
    }
}

// ── Session-Flags ───────────────────────────────────────────────────────────
#[derive(Debug, Clone, Default)]
pub struct SessionFlags {
    pub probe_running: bool,
    pub is_stopped: bool,
    pub reset_pending_size: bool,
}

// ── Vollständiger Session-State ─────────────────────────────────────────────
pub struct SessionState {
    pub l2_last: Option<L2Last>,
    pub ctx_last: Option<CtxLast>,
    pub counters: SessionCounters,
    pub windows: RollingWindows,
    pub flags: SessionFlags,
    pub mlofi_exp: f64,
    pub initial_pnl: f64,
}

impl Default for SessionState {
    fn default() -> Self {
        Self {
            l2_last: None,
            ctx_last: None,
            counters: SessionCounters::default(),
            windows: RollingWindows::default(),
            flags: SessionFlags::default(),
            mlofi_exp: 0.0,
            initial_pnl: 0.0,
        }
    }
}

impl SessionState {
    pub fn new() -> Self { Self::default() }
    pub fn with_initial_pnl(initial_pnl: f64) -> Self { Self { initial_pnl, ..Default::default() } }

    pub fn is_l2_duplicate(&self, bids: &[(f64, f64)], asks: &[(f64, f64)]) -> bool {
        match &self.l2_last {
            Some(last) => last.bids == bids && last.asks == asks,
            None => false,
        }
    }

    pub fn update_l2_last(&mut self, bids: Vec<(f64, f64)>, asks: Vec<(f64, f64)>, ts_ms: i64) {
        self.l2_last = Some(L2Last { bids, asks, ts_ms });
    }

    pub fn update_ctx_last(&mut self, mark_px: f64, funding_rate: f64, open_interest: f64, day_volume: f64) {
        self.ctx_last = Some(CtxLast { mark_px, funding_rate, open_interest, day_volume });
    }

    pub fn increment_l2(&mut self, probe_retrigger_rows: u64) -> bool {
        self.counters.count_l2 += 1;
        let should_trigger = !self.flags.probe_running
            && self.counters.count_l2 >= probe_retrigger_rows
            && self.counters.count_l2 - self.counters.last_probe_at_l2 >= probe_retrigger_rows;
        if should_trigger { self.counters.last_probe_at_l2 = self.counters.count_l2; }
        should_trigger
    }

    pub fn increment_trades(&mut self, count: u64) { self.counters.count_tr += count; }
    pub fn increment_ctx(&mut self) { self.counters.count_ctx += 1; }
    pub fn session_pnl(&self, current_pnl: f64) -> f64 { current_pnl - self.initial_pnl }
    pub fn trigger_circuit_breaker(&mut self) { self.flags.is_stopped = true; }

    pub fn reset_trading_state(&mut self) {
        self.flags.is_stopped = false;
        self.flags.reset_pending_size = false;
        self.mlofi_exp = 0.0;
        self.windows.clear();
        self.l2_last = None;
    }

    pub fn to_heartbeat_string(&self, builder_l2: u64, builder_tr: u64) -> String {
        format!(
            "💓 L2:{} | Trades:{} | Ctx:{} | Builder: L2={} TR={} | Probe: {}",
            self.counters.count_l2, self.counters.count_tr, self.counters.count_ctx,
            builder_l2, builder_tr,
            if self.flags.probe_running { "🔬 läuft" } else { "✅ idle" }
        )
    }
}

// ── Watchdog-State ──────────────────────────────────────────────────────────
pub struct WatchdogState {
    pub wd_last_l2: u64,
    pub wd_stale_s: u64,
}

impl Default for WatchdogState {
    fn default() -> Self { Self { wd_last_l2: 0, wd_stale_s: 0 } }
}

impl WatchdogState {
    pub fn new() -> Self { Self::default() }
    pub fn check(&mut self, count_l2: u64, stale_threshold_s: u64) -> Option<String> {
        if count_l2 == self.wd_last_l2 {
            self.wd_stale_s += 10;
            if self.wd_stale_s >= stale_threshold_s {
                return Some(format!("🚨 WATCHDOG: Keine neuen L2-Daten seit {}s.", self.wd_stale_s));
            }
        } else {
            self.wd_last_l2 = count_l2;
            self.wd_stale_s = 0;
        }
        None
    }
}