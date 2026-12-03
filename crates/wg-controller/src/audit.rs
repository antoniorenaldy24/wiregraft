//! Audit log of anonymous rejections (design §8.5, REQ-CT-07.2): unsigned, size-capped, rotated, with
//! per-IP quotas, so an attacker cannot grow the signed ledger or fill memory.
//!
//! Entries hold typed fields only. Free text from the request is reduced to printable ASCII and cut to
//! `MAX_FIELD` characters, and request bodies are never stored.

use std::collections::{BTreeMap, VecDeque};
use std::io::Write;
use std::path::Path;

use serde::Serialize;

pub const MAX_FIELD: usize = 96;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct AuditEntry {
    pub ts: String,
    pub ip: String,
    pub endpoint: String,
    pub status: u16,
    pub code: String,
    pub detail: String,
}

impl AuditEntry {
    pub fn line(&self) -> String {
        serde_json::to_string(self).unwrap_or_default()
    }

    fn size(&self) -> usize {
        self.line().len() + 1
    }
}

/// Printable ASCII only, at most `MAX_FIELD` characters.
pub fn sanitize(s: &str) -> String {
    s.chars().filter(|c| c.is_ascii_graphic() || *c == ' ').take(MAX_FIELD).collect()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AuditLimits {
    /// Bytes across the current and the rotated segment.
    pub max_bytes: usize,
    pub per_ip_per_window: u32,
    pub window_ms: u64,
    /// Distinct IPs tracked for quotas before the oldest window is forgotten.
    pub max_tracked_ips: usize,
}

impl Default for AuditLimits {
    fn default() -> Self {
        AuditLimits { max_bytes: 1 << 20, per_ip_per_window: 20, window_ms: 60_000, max_tracked_ips: 10_000 }
    }
}

#[derive(Debug, Clone, Default)]
pub struct AuditLog {
    limits: AuditLimits,
    current: VecDeque<AuditEntry>,
    current_bytes: usize,
    rotated: VecDeque<AuditEntry>,
    rotated_bytes: usize,
    quotas: BTreeMap<String, (u64, u32)>,
    pub dropped_by_quota: u64,
    pub rotations: u64,
}

impl AuditLog {
    pub fn new(limits: AuditLimits) -> AuditLog {
        AuditLog { limits, ..Default::default() }
    }

    pub fn limits(&self) -> AuditLimits {
        self.limits
    }

    /// Record a rejection. Returns false when the IP's quota for this window is used up.
    pub fn record(&mut self, now_ms: u64, ip: &str, endpoint: &str, status: u16, code: &str, detail: &str) -> bool {
        let ip = sanitize(ip);
        let window = self.limits.window_ms.max(1);
        if !self.quotas.contains_key(&ip) && self.quotas.len() >= self.limits.max_tracked_ips {
            // Forget windows that have ended; if none has, drop the oldest one.
            self.quotas.retain(|_, (start, _)| now_ms.saturating_sub(*start) < window);
            if self.quotas.len() >= self.limits.max_tracked_ips {
                if let Some(k) = self.quotas.iter().min_by_key(|(_, (s, _))| *s).map(|(k, _)| k.clone()) {
                    self.quotas.remove(&k);
                }
            }
        }
        let slot = self.quotas.entry(ip.clone()).or_insert((now_ms, 0));
        if now_ms.saturating_sub(slot.0) >= window {
            *slot = (now_ms, 0);
        }
        if slot.1 >= self.limits.per_ip_per_window {
            self.dropped_by_quota = self.dropped_by_quota.saturating_add(1);
            return false;
        }
        slot.1 += 1;
        let e = AuditEntry {
            ts: crate::time::utc_ms(now_ms),
            ip,
            endpoint: sanitize(endpoint),
            status,
            code: sanitize(code),
            detail: sanitize(detail),
        };
        let size = e.size();
        let half = self.limits.max_bytes / 2;
        if size > half {
            return false;
        }
        if self.current_bytes + size > half {
            // Rotate: the current segment becomes the rotated one; the old rotated segment is dropped.
            self.rotated = std::mem::take(&mut self.current);
            self.rotated_bytes = self.current_bytes;
            self.current_bytes = 0;
            self.rotations = self.rotations.saturating_add(1);
        }
        self.current_bytes += size;
        self.current.push_back(e);
        true
    }

    pub fn bytes(&self) -> usize {
        self.current_bytes + self.rotated_bytes
    }

    /// Oldest first.
    pub fn entries(&self) -> Vec<&AuditEntry> {
        self.rotated.iter().chain(self.current.iter()).collect()
    }

    /// Write `audit.log` (current) and `audit.log.1` (rotated) to `dir`.
    pub fn write_to(&self, dir: &Path) -> std::io::Result<()> {
        for (name, seg) in [("audit.log", &self.current), ("audit.log.1", &self.rotated)] {
            let mut f = std::fs::File::create(dir.join(name))?;
            for e in seg {
                writeln!(f, "{}", e.line())?;
            }
        }
        Ok(())
    }
}
