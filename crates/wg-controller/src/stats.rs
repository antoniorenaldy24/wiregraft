//! Stats scraper with latching and reset detection (REQ-CT-02, task 5).
//!
//! Scrapes every 1 s, every 10 ms while an activation is in progress. Each counter is latched: when a raw
//! value goes down (an Envoy restart or VM reload reset it), the previous raw value is added to an offset,
//! so the latched total never decreases and a reload cannot erase a veto. A drop in `server.uptime` resets
//! every counter at once, which also catches a counter that grew past its old value between two scrapes.

use std::collections::BTreeMap;

pub const SCRAPE_INTERVAL_MS: u64 = 1_000;
pub const SCRAPE_INTERVAL_ACTIVATION_MS: u64 = 10;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Latch {
    last_raw: Option<u64>,
    offset: u64,
    pub resets: u64,
}

impl Latch {
    /// Feed a raw value; returns true when a reset was detected.
    pub fn observe(&mut self, raw: u64, forced_reset: bool) -> bool {
        let reset = match self.last_raw {
            Some(prev) if raw < prev || forced_reset => {
                self.offset = self.offset.saturating_add(prev);
                true
            }
            _ => false,
        };
        if reset {
            self.resets = self.resets.saturating_add(1);
        }
        self.last_raw = Some(raw);
        reset
    }

    /// Monotonic total across resets.
    pub fn total(&self) -> u64 {
        self.offset.saturating_add(self.last_raw.unwrap_or(0))
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ScrapeReport {
    /// Counters whose raw value went down.
    pub resets: Vec<String>,
    /// Envoy restarted (uptime went down).
    pub restart: bool,
}

#[derive(Debug, Clone, Default)]
pub struct Scraper {
    latches: BTreeMap<String, Latch>,
    last_uptime: Option<u64>,
    last_scrape_ms: Option<u64>,
    pub scrapes: u64,
    pub restarts: u64,
}

impl Scraper {
    pub fn interval_ms(activation_in_progress: bool) -> u64 {
        if activation_in_progress {
            SCRAPE_INTERVAL_ACTIVATION_MS
        } else {
            SCRAPE_INTERVAL_MS
        }
    }

    pub fn due(&self, now_ms: u64, activation_in_progress: bool) -> bool {
        self.last_scrape_ms.is_none_or(|t| now_ms.saturating_sub(t) >= Self::interval_ms(activation_in_progress))
    }

    /// Latch one scrape. Counters missing from `raw` keep their last value (a stat that disappears does not reset).
    pub fn ingest(&mut self, now_ms: u64, raw: &BTreeMap<String, u64>, uptime_name: &str) -> ScrapeReport {
        let mut rep = ScrapeReport::default();
        if let Some(up) = raw.get(uptime_name).copied() {
            if self.last_uptime.is_some_and(|prev| up < prev) {
                rep.restart = true;
                self.restarts = self.restarts.saturating_add(1);
            }
            self.last_uptime = Some(up);
        }
        for (name, v) in raw {
            if name == uptime_name {
                continue;
            }
            if self.latches.entry(name.clone()).or_default().observe(*v, rep.restart) {
                rep.resets.push(name.clone());
            }
        }
        if rep.restart {
            // Counters absent from this scrape restarted too.
            for (name, l) in self.latches.iter_mut() {
                if !raw.contains_key(name) && l.last_raw.is_some() {
                    l.observe(0, true);
                    rep.resets.push(name.clone());
                }
            }
        }
        self.last_scrape_ms = Some(now_ms);
        self.scrapes = self.scrapes.saturating_add(1);
        rep
    }

    pub fn total(&self, name: &str) -> u64 {
        self.latches.get(name).map(Latch::total).unwrap_or(0)
    }

    /// Latched totals of `names`, for a window baseline.
    pub fn snapshot(&self, names: &[String]) -> BTreeMap<String, u64> {
        names.iter().map(|n| (n.clone(), self.total(n))).collect()
    }

    pub fn resets(&self, name: &str) -> u64 {
        self.latches.get(name).map(|l| l.resets).unwrap_or(0)
    }
}
