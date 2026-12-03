//! Promotion rule and promotion records (design §6.6, REQ-O-03, REQ-CT-14; `schemas/promotion-record.json`).
//!
//! A record is built and signed only when every condition holds for the active profile. `vetoes > 0` is
//! never signed ("Upstream disagreed"); `(undetermined + aborted) / requests_seen > 2%` is `EVIDENCE_INVALID`.

use ed25519_dalek::VerifyingKey;
use serde_json::{json, Value};
use wg_verifier::dsse::{self, Envelope};

use crate::canon::sha256_hex;
use crate::profile::Profile;

pub const PROMOTION_PAYLOAD_TYPE: &str = "application/vnd.wiregraft.promotion-record.v1+json";

/// Counts of one dry-run window (latched totals minus the window's baseline).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct WindowCounts {
    pub window_s: u64,
    pub requests_seen: u64,
    pub would_act_decided: u64,
    pub vetoes: u64,
    pub accepted_not_acted: u64,
    pub undetermined: u64,
    pub aborted: u64,
    /// `(method, media_type, count)` for every scope pair of the route.
    pub healthy_per_scope: Vec<(String, String, u64)>,
    pub distinct_client_sources: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Decision {
    /// Every condition holds: this payload may be signed.
    Ready(Value),
    /// Thresholds not reached yet; the reasons say which.
    NotYet(Vec<String>),
    /// A decided request the graft would act on got an upstream outcome outside F.
    Vetoed(u64),
    /// More than 2% undetermined + aborted.
    EvidenceInvalid { per_mille: u64 },
}

/// Apply the §6.6 rule. Order: veto, evidence validity, then the thresholds.
pub fn evaluate(c: &WindowCounts, p: &Profile, cert_sha256: &str, ts: &str) -> Decision {
    if c.vetoes > 0 {
        return Decision::Vetoed(c.vetoes);
    }
    let bad = c.undetermined.saturating_add(c.aborted);
    if c.requests_seen > 0 && bad.saturating_mul(1000) > p.max_undetermined_per_mille.saturating_mul(c.requests_seen) {
        return Decision::EvidenceInvalid { per_mille: bad.saturating_mul(1000) / c.requests_seen };
    }
    let mut missing = Vec::new();
    if c.window_s < p.t_min_s {
        missing.push(format!("window {} s < T_min {} s", c.window_s, p.t_min_s));
    }
    if c.would_act_decided < p.v_min {
        missing.push(format!("would_act_decided {} < V_min {}", c.would_act_decided, p.v_min));
    }
    if c.requests_seen < p.s_min {
        missing.push(format!("requests_seen {} < S_min {}", c.requests_seen, p.s_min));
    }
    if c.accepted_not_acted < p.h_min {
        missing.push(format!("accepted_not_acted {} < H_min {}", c.accepted_not_acted, p.h_min));
    }
    if c.healthy_per_scope.is_empty() {
        missing.push("no scope pairs".into());
    }
    for (m, mt, n) in &c.healthy_per_scope {
        if *n == 0 {
            missing.push(format!("no healthy request for {m} {mt}"));
        }
    }
    let sources = c.distinct_client_sources.unwrap_or(0);
    if sources < p.min_distinct_sources {
        missing.push(format!("{sources} distinct client sources < {}", p.min_distinct_sources));
    }
    if c.requests_seen == 0 {
        missing.push("no requests seen".into());
    }
    if !missing.is_empty() {
        return Decision::NotYet(missing);
    }
    let mut v = json!({
        "cert_sha256": cert_sha256,
        "profile": p.name.as_str(),
        "window_s": c.window_s,
        "requests_seen": c.requests_seen,
        "would_act_decided": c.would_act_decided,
        "vetoes": 0,
        "accepted_not_acted": c.accepted_not_acted,
        "undetermined": c.undetermined,
        "aborted": c.aborted,
        "healthy_per_scope": c.healthy_per_scope.iter().map(|(m, mt, n)| json!({"method": m, "media_type": mt, "count": n})).collect::<Vec<_>>(),
        "traffic_label": p.traffic_label,
        "ts": ts,
    });
    if let (Some(n), Value::Object(m)) = (c.distinct_client_sources, &mut v) {
        m.insert("distinct_client_sources".into(), json!(n));
    }
    Decision::Ready(v)
}

/// Mirrors `schemas/promotion-record.json#/$defs/PromotionRecord` (a test checks they agree).
pub fn validate_payload(v: &Value) -> Result<(), String> {
    const REQUIRED: [&str; 12] = [
        "cert_sha256",
        "profile",
        "window_s",
        "requests_seen",
        "would_act_decided",
        "vetoes",
        "accepted_not_acted",
        "undetermined",
        "aborted",
        "healthy_per_scope",
        "traffic_label",
        "ts",
    ];
    let o = v.as_object().ok_or("record is not an object")?;
    if let Some(k) = o.keys().find(|k| !REQUIRED.contains(&k.as_str()) && k.as_str() != "distinct_client_sources") {
        return Err(format!("unknown field {k}"));
    }
    if let Some(k) = REQUIRED.iter().find(|k| !o.contains_key(**k)) {
        return Err(format!("missing field {k}"));
    }
    if !o.get("cert_sha256").and_then(Value::as_str).is_some_and(crate::canon::is_hex64) {
        return Err("cert_sha256".into());
    }
    if !matches!(o.get("profile").and_then(Value::as_str), Some("demo" | "production")) {
        return Err("profile".into());
    }
    if !o.get("window_s").and_then(Value::as_u64).is_some_and(|w| w >= 1) {
        return Err("window_s".into());
    }
    for k in ["requests_seen", "would_act_decided", "accepted_not_acted", "undetermined", "aborted"] {
        if !o.get(k).is_some_and(Value::is_u64) {
            return Err(k.to_string());
        }
    }
    if o.get("vetoes").and_then(Value::as_u64) != Some(0) {
        return Err("vetoes must be 0".into());
    }
    if o.get("distinct_client_sources").is_some_and(|x| !x.is_u64()) {
        return Err("distinct_client_sources".into());
    }
    let scopes = o.get("healthy_per_scope").and_then(Value::as_array).ok_or("healthy_per_scope")?;
    if scopes.is_empty() {
        return Err("healthy_per_scope is empty".into());
    }
    for s in scopes {
        let m = s.as_object().ok_or("scope entry")?;
        if m.len() != 3 || !m.get("method").is_some_and(Value::is_string) || !m.get("media_type").is_some_and(Value::is_string) || !m.get("count").and_then(Value::as_u64).is_some_and(|n| n >= 1) {
            return Err("scope entry".into());
        }
    }
    if !matches!(o.get("traffic_label").and_then(Value::as_str), Some("synthetic" | "live")) {
        return Err("traffic_label".into());
    }
    if !o.get("ts").and_then(Value::as_str).is_some_and(|t| crate::time::parse_utc(t).is_some()) {
        return Err("ts".into());
    }
    Ok(())
}

/// A signed record and the SHA-256 that A2 approvals bind.
#[derive(Debug, Clone)]
pub struct SignedRecord {
    pub envelope: Envelope,
    pub payload: Value,
    pub sha256: String,
}

pub fn sign(payload: &Value, key: &crate::ledger::LedgerKey) -> Result<SignedRecord, String> {
    validate_payload(payload)?;
    let jcs = dsse::canonical_json(payload).map_err(|e| e.to_string())?;
    let envelope = key.sign_dsse(PROMOTION_PAYLOAD_TYPE, &jcs);
    Ok(SignedRecord { sha256: sha256_hex(&jcs), envelope, payload: payload.clone() })
}

pub fn verify(env: &Envelope, keyid: &str, key: &VerifyingKey) -> Result<SignedRecord, String> {
    let bytes = env.verify(PROMOTION_PAYLOAD_TYPE, keyid, key).map_err(|e| e.to_string())?;
    let v: Value = graft_ir::parse_strict(&bytes).map_err(|e| e.to_string())?;
    if dsse::canonical_json(&v).map_err(|e| e.to_string())? != bytes {
        return Err("record payload is not canonical".into());
    }
    validate_payload(&v)?;
    Ok(SignedRecord { sha256: sha256_hex(&bytes), envelope: env.clone(), payload: v })
}
