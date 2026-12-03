//! Graft and interpreter certificates as Layer 2 sees them (checks 1 and 10). The controller holds only
//! verifier *public* keys (the allowlist); it never signs a certificate.

use ed25519_dalek::VerifyingKey;
use graft_ir::Tier;
use serde_json::Value;
use wg_verifier::dsse::{Envelope, INTERPRETER_PAYLOAD_TYPE};

use crate::canon::sha256_hex;
use crate::policyfile::Revocations;
use crate::time::parse_utc;
use crate::types::Mode;

/// Verifier public keys the controller accepts (§4.1).
#[derive(Debug, Clone, Default)]
pub struct VerifierAllowlist {
    pub keys: Vec<(String, VerifyingKey)>,
}

impl VerifierAllowlist {
    pub fn new(keys: Vec<(String, VerifyingKey)>) -> VerifierAllowlist {
        VerifierAllowlist { keys }
    }

    pub fn contains_key(&self, k: &VerifyingKey) -> bool {
        self.keys.iter().any(|(_, x)| x == k)
    }
}

/// The fields of a graft certificate the controller acts on.
#[derive(Debug, Clone)]
pub struct VerifiedCert {
    pub payload: Value,
    /// SHA-256 of the JCS payload: what approvals and promotion records bind.
    pub cert_sha256: String,
    pub keyid: String,
    pub graft_id: String,
    pub tier: Tier,
    pub semantic_ir_sha256: String,
    pub plugin_config_off: String,
    pub plugin_config_observe: String,
    pub plugin_config_enforce: String,
    pub envoy_effective_config_sha256: String,
    pub module_sha256: String,
    pub interpreter_cert_sha256: String,
    pub abi_path: String,
    pub method: String,
    pub path: String,
    pub audience: String,
    pub media_types: Vec<String>,
    pub not_before_s: u64,
    pub expires_at_s: u64,
}

impl VerifiedCert {
    pub fn plugin_config_sha256(&self, mode: Mode) -> &str {
        match mode {
            Mode::Off => &self.plugin_config_off,
            Mode::Observe => &self.plugin_config_observe,
            Mode::Enforce => &self.plugin_config_enforce,
        }
    }
}

fn s(v: &Value, p: &str) -> String {
    v.pointer(p).and_then(Value::as_str).unwrap_or("").to_string()
}

/// Check 1: DSSE valid, signed by an allowlisted key that is not revoked, payload valid against
/// `schemas/graft-cert.json#/$defs/GraftEvidence`, and `not_before <= now < expires_at`.
pub fn verify_graft_cert(env: &Envelope, allow: &VerifierAllowlist, revoked: &Revocations, now_s: u64) -> Result<VerifiedCert, String> {
    let mut last = "no signature by an allowlisted verifier key".to_string();
    for (keyid, key) in &allow.keys {
        if !env.signatures.iter().any(|(k, _)| k == keyid) {
            continue;
        }
        if revoked.key_ids.contains(keyid) {
            last = format!("verifier key {keyid} is revoked");
            continue;
        }
        match wg_verifier::cert::verify_graft_cert(env, keyid, key) {
            Ok(payload) => {
                let bytes = env.payload_bytes().map_err(|e| e.to_string())?;
                let tier = match s(&payload, "/tier").as_str() {
                    "NORMALIZE" => Tier::Normalize,
                    "BLOCK" => Tier::Block,
                    other => return Err(format!("certificate tier {other}")),
                };
                let not_before_s = parse_utc(&s(&payload, "/lifecycle/not_before")).ok_or("lifecycle.not_before")?;
                let expires_at_s = parse_utc(&s(&payload, "/lifecycle/expires_at")).ok_or("lifecycle.expires_at")?;
                if now_s < not_before_s {
                    return Err("certificate is not valid yet (not_before)".into());
                }
                if now_s >= expires_at_s {
                    return Err("certificate has expired".into());
                }
                return Ok(VerifiedCert {
                    cert_sha256: sha256_hex(&bytes),
                    keyid: keyid.clone(),
                    graft_id: s(&payload, "/graft_id"),
                    tier,
                    semantic_ir_sha256: s(&payload, "/semantic_ir_sha256"),
                    plugin_config_off: s(&payload, "/plugin_config_sha256/OFF"),
                    plugin_config_observe: s(&payload, "/plugin_config_sha256/OBSERVE"),
                    plugin_config_enforce: s(&payload, "/plugin_config_sha256/ENFORCE"),
                    envoy_effective_config_sha256: s(&payload, "/envoy_effective_config_sha256"),
                    module_sha256: s(&payload, "/interpreter/module_sha256"),
                    interpreter_cert_sha256: s(&payload, "/interpreter/interpreter_cert_sha256"),
                    abi_path: s(&payload, "/interpreter/abi_path"),
                    method: s(&payload, "/route_scope/method"),
                    path: s(&payload, "/route_scope/path"),
                    audience: s(&payload, "/audience/envoy_cluster"),
                    media_types: payload
                        .get("media_types")
                        .and_then(Value::as_array)
                        .map(|a| a.iter().filter_map(|m| m.as_str().map(str::to_string)).collect())
                        .unwrap_or_default(),
                    not_before_s,
                    expires_at_s,
                    payload,
                });
            }
            Err(e) => last = e.to_string(),
        }
    }
    Err(last)
}

/// Thresholds an interpreter certificate must meet (§4.5).
#[derive(Debug, Clone)]
pub struct InterpreterThresholds {
    pub min_fuzz_cpu_hours: f64,
    pub required_properties: Vec<String>,
}

impl Default for InterpreterThresholds {
    fn default() -> Self {
        InterpreterThresholds { min_fuzz_cpu_hours: 2.0, required_properties: vec!["I-4".into(), "I-15".into(), "I-16".into()] }
    }
}

#[derive(Debug, Clone)]
pub struct VerifiedInterpreter {
    pub cert_sha256: String,
    pub module_sha256: String,
    pub module_name: String,
    pub abi_path: String,
    pub keyid: String,
}

/// Why an interpreter certificate is refused (check 10 has two codes).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InterpreterFault {
    Revoked(String),
    Invalid(String),
}

/// Check 10: the interpreter certificate is a valid DSSE from an allowlisted key, its payload is
/// canonical and schema-valid, it is `active`, meets the thresholds, names `module_sha256`, and neither the
/// module, the certificate nor its key id is revoked.
pub fn verify_interpreter_cert(
    env: &Envelope,
    allow: &VerifierAllowlist,
    revoked: &Revocations,
    module_sha256: &str,
    thresholds: &InterpreterThresholds,
) -> Result<VerifiedInterpreter, InterpreterFault> {
    let inv = |m: String| InterpreterFault::Invalid(m);
    let mut found = None;
    for (keyid, key) in &allow.keys {
        if env.signatures.iter().any(|(k, _)| k == keyid) {
            if let Ok(bytes) = env.verify(INTERPRETER_PAYLOAD_TYPE, keyid, key) {
                found = Some((keyid.clone(), bytes));
                break;
            }
        }
    }
    let (keyid, bytes) = found.ok_or_else(|| inv("no valid signature by an allowlisted verifier key".into()))?;
    let cert_sha256 = sha256_hex(&bytes);
    let v = graft_ir::parse_strict(&bytes).map_err(|e| inv(format!("payload: {e}")))?;
    if wg_verifier::dsse::canonical_json(&v).map_err(|e| inv(e.to_string()))? != bytes {
        return Err(inv("payload is not canonical JSON".into()));
    }
    wg_verifier::interp::validate_interpreter_payload(&v).map_err(inv)?;
    let module = s(&v, "/module_sha256");
    if revoked.key_ids.contains(&keyid) {
        return Err(InterpreterFault::Revoked(format!("verifier key {keyid} is revoked")));
    }
    if revoked.digest(&module) || revoked.digest(&cert_sha256) {
        return Err(InterpreterFault::Revoked(format!("interpreter {module} is revoked")));
    }
    if module != module_sha256 {
        return Err(inv("the certificate names a different module than the one about to be pushed".into()));
    }
    if s(&v, "/status") != "active" {
        return Err(inv("the interpreter certificate is deprecated".into()));
    }
    let hours = v.get("fuzz_cpu_hours").and_then(Value::as_f64).unwrap_or(0.0);
    if hours < thresholds.min_fuzz_cpu_hours {
        return Err(inv(format!("fuzzing {hours} CPU-hours, {} required", thresholds.min_fuzz_cpu_hours)));
    }
    let props: Vec<&str> = v.get("properties_passed").and_then(Value::as_array).map(|a| a.iter().filter_map(Value::as_str).collect()).unwrap_or_default();
    if let Some(p) = thresholds.required_properties.iter().find(|p| !props.contains(&p.as_str())) {
        return Err(inv(format!("property {p} did not pass")));
    }
    Ok(VerifiedInterpreter { cert_sha256, module_sha256: module, module_name: s(&v, "/module_name"), abi_path: s(&v, "/abi_path"), keyid })
}
