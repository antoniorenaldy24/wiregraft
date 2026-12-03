//! Certificate cache (REQ-V-09, design §4.2 step 8). Results are keyed by
//! `(semantic_ir_sha256, interpreter_cert_sha256, envoy_effective_config_sha256, backend digest)`.
//! A hit is labeled "Recorded" and carries the original run time. The cache holds signed envelopes
//! only: no raw corpus bytes (REQ-V-10).

use std::collections::BTreeMap;

use crate::dsse::Envelope;
use crate::policy::Revocations;

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct CacheKey {
    pub semantic_ir_sha256: String,
    pub interpreter_cert_sha256: String,
    pub envoy_effective_config_sha256: String,
    pub backend_digest: String,
}

#[derive(Debug, Clone)]
struct Entry {
    envelope: Envelope,
    /// UTC time of the original run.
    original_run_at: String,
    /// The certificate's `expires_at`.
    expires_at: String,
    module_sha256: String,
}

/// What the UI shows for a cache hit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Recorded {
    pub envelope: Envelope,
    /// Always "Recorded".
    pub label: &'static str,
    pub original_run_at: String,
}

#[derive(Debug, Default)]
pub struct CertCache {
    map: BTreeMap<CacheKey, Entry>,
}

impl CertCache {
    pub fn new() -> CertCache {
        CertCache::default()
    }

    pub fn len(&self) -> usize {
        self.map.len()
    }

    pub fn is_empty(&self) -> bool {
        self.map.is_empty()
    }

    pub fn insert(&mut self, key: CacheKey, envelope: Envelope, original_run_at: &str, expires_at: &str, module_sha256: &str) {
        self.map.insert(
            key,
            Entry { envelope, original_run_at: original_run_at.to_string(), expires_at: expires_at.to_string(), module_sha256: module_sha256.to_string() },
        );
    }

    /// A hit unless the entry expired (`now` and `expires_at` are fixed-width UTC strings) or its
    /// interpreter has been revoked since. Stale entries are dropped.
    pub fn lookup(&mut self, key: &CacheKey, now: &str, revoked: &Revocations) -> Option<Recorded> {
        let e = self.map.get(key)?;
        let stale = e.expires_at.as_str() <= now || revoked.contains(&key.interpreter_cert_sha256) || revoked.contains(&e.module_sha256);
        if stale {
            self.map.remove(key);
            return None;
        }
        self.map.get(key).map(|e| Recorded { envelope: e.envelope.clone(), label: "Recorded", original_run_at: e.original_run_at.clone() })
    }

    /// Drop every entry that depends on a revoked interpreter. Returns how many were dropped.
    pub fn purge_revoked(&mut self, revoked: &Revocations) -> usize {
        let before = self.map.len();
        self.map.retain(|k, e| !(revoked.contains(&k.interpreter_cert_sha256) || revoked.contains(&e.module_sha256)));
        before - self.map.len()
    }
}
