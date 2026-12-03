//! Approvals per `schemas/approval.json` (§4.4, REQ-T-04): A1 `ENTER_OBSERVE` and A2 `PROMOTE_ENFORCE`,
//! classes `keyed`, `sandbox_demo`, `auto_demo`, pairing codes and the nonce store.
//!
//! The schema's rules are split by the Layer 2 check that owns them, so each failure carries its listed code:
//! - phase rules (A2 needs `promotion_record_sha256`, A1 must not carry one) → check 5 `APPROVAL_PHASE`;
//! - shape, signature, bindings, TTL, nonce, approver ≠ requester → check 6 `APPROVAL_INVALID`;
//! - demo scope (`sandbox_demo` audience and `catalog_only`, `auto_demo` phase and profile) → check 11
//!   `DEMO_APPROVAL_OUT_OF_SCOPE`.
//!
//! An approval that passes all three is valid against `schemas/approval.json` (tested).

use std::collections::BTreeMap;

use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use ed25519_dalek::{Signature, Verifier};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::types::Mode;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Phase {
    #[serde(rename = "ENTER_OBSERVE")]
    EnterObserve,
    #[serde(rename = "PROMOTE_ENFORCE")]
    PromoteEnforce,
}

impl Phase {
    pub fn mode(self) -> Mode {
        match self {
            Phase::EnterObserve => Mode::Observe,
            Phase::PromoteEnforce => Mode::Enforce,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Phase::EnterObserve => "ENTER_OBSERVE",
            Phase::PromoteEnforce => "PROMOTE_ENFORCE",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ApproverClass {
    Keyed,
    SandboxDemo,
    AutoDemo,
}

impl ApproverClass {
    pub fn as_str(self) -> &'static str {
        match self {
            ApproverClass::Keyed => "keyed",
            ApproverClass::SandboxDemo => "sandbox_demo",
            ApproverClass::AutoDemo => "auto_demo",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ApprovalSignature {
    pub keyid: String,
    pub sig: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Approval {
    pub phase: Phase,
    pub cert_sha256: String,
    pub plugin_config_sha256: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub promotion_record_sha256: Option<String>,
    pub approver_class: ApproverClass,
    pub approver_id: String,
    pub audience: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub catalog_only: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub room_session: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pairing_code: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub challenge: Option<String>,
    pub ts: String,
    pub nonce: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub signature: Option<ApprovalSignature>,
}

/// Characters of a pairing code: `[A-HJ-NP-Z2-9]`, 32 symbols, so a random byte maps without bias.
pub const PAIRING_ALPHABET: &[u8; 32] = b"ABCDEFGHJKLMNPQRSTUVWXYZ23456789";

pub fn is_pairing_code(s: &str) -> bool {
    s.len() == 6 && s.bytes().all(|b| PAIRING_ALPHABET.contains(&b))
}

pub fn new_pairing_code() -> Result<String, String> {
    let mut b = [0u8; 6];
    getrandom::getrandom(&mut b).map_err(|e| format!("no CSPRNG: {e}"))?;
    Ok(b.iter().map(|x| char::from(*PAIRING_ALPHABET.get(usize::from(*x) % 32).unwrap_or(&b'A'))).collect())
}

/// `^room-[0-9]+:[0-9a-f]{4,}$`
pub fn is_room_session(s: &str) -> bool {
    let Some(rest) = s.strip_prefix("room-") else { return false };
    let Some((n, hex)) = rest.split_once(':') else { return false };
    !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()) && hex.len() >= 4 && hex.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

/// `^sandbox-room-[0-9]+$`
pub fn is_sandbox_audience(s: &str) -> bool {
    s.strip_prefix("sandbox-room-").is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
}

/// The room number of a room session or a sandbox audience.
pub fn room_number(s: &str) -> Option<&str> {
    s.strip_prefix("sandbox-room-").or_else(|| s.strip_prefix("room-").and_then(|r| r.split_once(':').map(|(n, _)| n)))
}

fn is_hex(s: &str, n: usize) -> bool {
    s.len() == n && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

impl Approval {
    /// Parse a JSON value. Unknown fields and `null` values are refused (the schema allows neither).
    pub fn from_value(v: &Value) -> Result<Approval, String> {
        let obj = v.as_object().ok_or("an approval is a JSON object")?;
        if let Some((k, _)) = obj.iter().find(|(_, x)| x.is_null()) {
            return Err(format!("{k} is null"));
        }
        serde_json::from_value(v.clone()).map_err(|e| format!("approval: {e}"))
    }

    pub fn to_value(&self) -> Value {
        serde_json::to_value(self).unwrap_or(Value::Null)
    }

    /// The bytes a keyed approver signs: the JCS form of every other field.
    pub fn signing_bytes(&self) -> Result<Vec<u8>, String> {
        let mut v = self.to_value();
        if let Value::Object(m) = &mut v {
            m.remove("signature");
        }
        graft_ir::to_jcs(&v).map_err(|e| e.to_string())
    }

    /// Shape rules of the schema that are not about phase or demo scope (check 6).
    pub fn check_shape(&self) -> Result<(), String> {
        for (k, h) in [("cert_sha256", &self.cert_sha256), ("plugin_config_sha256", &self.plugin_config_sha256)] {
            if !crate::canon::is_hex64(h) {
                return Err(format!("{k} is not a lowercase SHA-256 (or is the empty-input digest)"));
            }
        }
        if let Some(p) = &self.promotion_record_sha256 {
            if !crate::canon::is_hex64(p) {
                return Err("promotion_record_sha256 is not a lowercase SHA-256".into());
            }
        }
        if self.approver_id.is_empty() || self.audience.is_empty() {
            return Err("approver_id and audience must not be empty".into());
        }
        if crate::time::parse_utc(&self.ts).is_none() {
            return Err("ts is not a UTC date-time".into());
        }
        if !is_hex(&self.nonce, 32) {
            return Err("nonce must be 128 bits as 32 lowercase hex characters".into());
        }
        if self.room_session.as_deref().is_some_and(|s| !is_room_session(s)) {
            return Err("room_session does not match room-<n>:<hex>".into());
        }
        if self.pairing_code.as_deref().is_some_and(|s| !is_pairing_code(s)) {
            return Err("pairing_code must be 6 characters of [A-HJ-NP-Z2-9]".into());
        }
        if self.challenge.as_deref().is_some_and(|s| s.len() != 6 || !s.bytes().all(|b| b.is_ascii_uppercase() || b.is_ascii_digit())) {
            return Err("challenge must be 6 characters of [A-Z0-9]".into());
        }
        if let Some(s) = &self.signature {
            if s.keyid.is_empty() || s.sig.is_empty() || STANDARD.decode(&s.sig).is_err() {
                return Err("signature needs a keyid and a base64 sig".into());
            }
        }
        match self.approver_class {
            ApproverClass::Keyed if self.signature.is_none() => Err("a keyed approval carries a signature".into()),
            ApproverClass::SandboxDemo if self.signature.is_some() => Err("a sandbox_demo approval carries no signature".into()),
            ApproverClass::SandboxDemo if self.room_session.is_none() || self.pairing_code.is_none() || self.catalog_only.is_none() => {
                Err("a sandbox_demo approval carries room_session, pairing_code and catalog_only".into())
            }
            ApproverClass::AutoDemo if self.signature.is_some() || self.pairing_code.is_some() => {
                Err("an auto_demo approval carries neither a signature nor a pairing code".into())
            }
            _ => Ok(()),
        }
    }

    /// Phase rules (check 5): the approval's phase must be the one for `mode`.
    pub fn check_phase(&self, mode: Mode) -> Result<(), String> {
        match (self.phase, mode) {
            (Phase::EnterObserve, Mode::Observe) if self.promotion_record_sha256.is_none() => Ok(()),
            (Phase::EnterObserve, Mode::Observe) => Err("an A1 approval does not carry promotion_record_sha256".into()),
            (Phase::PromoteEnforce, Mode::Enforce) if self.promotion_record_sha256.is_some() => Ok(()),
            (Phase::PromoteEnforce, Mode::Enforce) => Err("an A2 approval needs promotion_record_sha256".into()),
            (p, m) => Err(format!("a {} approval cannot activate mode {}", p.as_str(), m.as_str())),
        }
    }

    /// Verify a keyed signature with `key`.
    pub fn verify_signature(&self, key: &ed25519_dalek::VerifyingKey) -> Result<(), String> {
        let s = self.signature.as_ref().ok_or("no signature")?;
        let raw = STANDARD.decode(&s.sig).map_err(|_| "sig is not base64".to_string())?;
        let arr = <[u8; 64]>::try_from(raw.as_slice()).map_err(|_| "sig must be 64 bytes".to_string())?;
        key.verify(&self.signing_bytes()?, &Signature::from_bytes(&arr)).map_err(|_| "signature does not verify".to_string())
    }
}

/// Nonces seen in accepted approvals. An entry is kept until its approval could no longer pass the TTL.
#[derive(Debug, Clone, Default)]
pub struct NonceStore {
    used: BTreeMap<String, u64>,
}

impl NonceStore {
    pub fn is_used(&self, nonce: &str) -> bool {
        self.used.contains_key(nonce)
    }

    pub fn consume(&mut self, nonce: &str, forget_after_s: u64) {
        self.used.insert(nonce.to_string(), forget_after_s);
    }

    pub fn purge(&mut self, now_s: u64) {
        self.used.retain(|_, until| *until > now_s);
    }

    pub fn len(&self) -> usize {
        self.used.len()
    }

    pub fn is_empty(&self) -> bool {
        self.used.is_empty()
    }
}
