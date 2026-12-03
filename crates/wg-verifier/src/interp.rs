//! Interpreter certificates: the registry intake uses (design §4.2 step 4, §4.5) and interpreter
//! certification (§6.2, REQ-V-05).
//!
//! Certification here runs the native property checks (I-4, I-15, I-16 over `Gen_ir`) against the
//! tokenizer crate and its host model and gates on the facts the build pipeline reports (imports,
//! panic sites, strip provenance, features, fuzz hours, fault behavior, cost model). The equivalence of
//! the Wasm module to the native crates, V8 timing and GO-12 fault behavior come from the caller and are
//! `[VERIFY-BUILD]` until a GO-2 run measures them on the pinned Envoy.

use std::collections::BTreeSet;

use ed25519_dalek::VerifyingKey;
use graft_ir::{reject_empty_digest, sha256_hex, EMPTY_SHA256_HEX};
use serde_json::{json, Map, Value};

use crate::custody::Custody;
use crate::dsse::{self, Envelope, INTERPRETER_PAYLOAD_TYPE};
use crate::error::VerifyError;
use crate::policy::Revocations;

pub const MODULES: [&str; 3] = ["wg-normalize", "wg-block", "wg-passthrough"];

/// Lowercase hex SHA-256 that is not the empty-input digest.
pub fn is_hex64(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')) && s != EMPTY_SHA256_HEX
}

pub fn is_image_digest(s: &str) -> bool {
    s.strip_prefix("sha256:").is_some_and(|h| h.len() == 64 && h.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')))
}

/// `YYYY-MM-DDTHH:MM:SSZ` only. Fixed width, so string order is time order.
pub fn is_utc_timestamp(s: &str) -> bool {
    let b = s.as_bytes();
    b.len() == 20
        && b.iter().enumerate().all(|(i, &c)| match i {
            4 | 7 => c == b'-',
            10 => c == b'T',
            13 | 16 => c == b':',
            19 => c == b'Z',
            _ => c.is_ascii_digit(),
        })
}

const CERT_KEYS: [&str; 17] = [
    "module_name",
    "module_sha256",
    "unstripped_sha256",
    "source_commit",
    "cargo_lock_sha256",
    "toolchain_image_digest",
    "imports_sha256",
    "imports",
    "memory_max_pages",
    "abi_path",
    "fuzz_cpu_hours",
    "fuel_model",
    "v8_timing",
    "properties_passed",
    "issued_at",
    "status",
    "panic_sites_inventory_sha256",
];

/// Checks an interpreter certificate payload against `schemas/interpreter-cert.json#/$defs/InterpreterCert`
/// (a test cross-checks this function with the real schema).
pub fn validate_interpreter_payload(v: &Value) -> Result<(), String> {
    let o = v.as_object().ok_or("payload is not an object")?;
    if let Some(k) = o.keys().find(|k| !CERT_KEYS.contains(&k.as_str())) {
        return Err(format!("unknown field {k}"));
    }
    for k in CERT_KEYS.iter().take(16) {
        if !o.contains_key(*k) {
            return Err(format!("missing field {k}"));
        }
    }
    let s = |k: &str| o.get(k).and_then(Value::as_str).unwrap_or("");
    if !MODULES.contains(&s("module_name")) {
        return Err("module_name".into());
    }
    for k in ["module_sha256", "unstripped_sha256", "cargo_lock_sha256", "imports_sha256"] {
        if !is_hex64(s(k)) {
            return Err(format!("{k} is not a lowercase SHA-256 (or is the empty-input digest)"));
        }
    }
    if s("source_commit").len() != 40 || !s("source_commit").bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')) {
        return Err("source_commit".into());
    }
    if !is_image_digest(s("toolchain_image_digest")) {
        return Err("toolchain_image_digest".into());
    }
    let imports = o.get("imports").and_then(Value::as_array).ok_or("imports")?;
    let names: BTreeSet<&str> = imports.iter().filter_map(Value::as_str).collect();
    if names.len() != imports.len() || !names.iter().all(|n| n.starts_with("proxy_") && n.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')) {
        return Err("imports".into());
    }
    match o.get("memory_max_pages").and_then(Value::as_u64) {
        Some(1..=65536) => {}
        _ => return Err("memory_max_pages".into()),
    }
    if !matches!(s("abi_path"), "R" | "S") {
        return Err("abi_path".into());
    }
    if s("abi_path") == "S" && !o.get("panic_sites_inventory_sha256").and_then(Value::as_str).is_some_and(is_hex64) {
        return Err("panic_sites_inventory_sha256 is required for abi_path S".into());
    }
    if o.get("panic_sites_inventory_sha256").is_some_and(|x| !x.as_str().is_some_and(is_hex64)) {
        return Err("panic_sites_inventory_sha256".into());
    }
    if !o.get("fuzz_cpu_hours").and_then(Value::as_f64).is_some_and(|h| h >= 0.0) {
        return Err("fuzz_cpu_hours".into());
    }
    let fm = o.get("fuel_model").and_then(Value::as_object).ok_or("fuel_model")?;
    if fm.len() != 3 || fm.get("unit").and_then(Value::as_str) != Some("fuel_per_byte") || !fm.get("a").is_some_and(Value::is_number) || !fm.get("b").is_some_and(Value::is_number) {
        return Err("fuel_model".into());
    }
    for t in o.get("v8_timing").and_then(Value::as_array).ok_or("v8_timing")? {
        let t = t.as_object().ok_or("v8_timing entry")?;
        if t.len() != 2 || !t.get("size_class").is_some_and(Value::is_string) || !t.get("p99_us").and_then(Value::as_f64).is_some_and(|x| x >= 0.0) {
            return Err("v8_timing entry".into());
        }
    }
    let props = o.get("properties_passed").and_then(Value::as_array).ok_or("properties_passed")?;
    if !props.iter().all(|p| p.as_str().is_some_and(|p| p.starts_with("I-") && p.len() > 2)) {
        return Err("properties_passed".into());
    }
    if !is_utc_timestamp(s("issued_at")) {
        return Err("issued_at".into());
    }
    if !matches!(s("status"), "active" | "deprecated") {
        return Err("status".into());
    }
    Ok(())
}

/// A certificate the registry has verified.
#[derive(Debug, Clone)]
pub struct Selected {
    pub payload: Value,
    /// SHA-256 of the JCS payload: `interpreter_cert_sha256` in graft certificates.
    pub cert_sha256: String,
    pub module_sha256: String,
    pub module_name: String,
    pub abi_path: String,
}

/// Interpreter certificates signed by the verifier key (§4.5).
#[derive(Debug, Clone)]
pub struct InterpreterRegistry {
    key: VerifyingKey,
    keyid: String,
    certs: Vec<Selected>,
}

impl InterpreterRegistry {
    pub fn new(key: VerifyingKey, keyid: &str) -> InterpreterRegistry {
        InterpreterRegistry { key, keyid: keyid.to_string(), certs: Vec::new() }
    }

    /// Verify the DSSE envelope, require a canonical payload, validate its shape and store it.
    pub fn add(&mut self, env: &Envelope) -> Result<Selected, VerifyError> {
        let bytes = env.verify(INTERPRETER_PAYLOAD_TYPE, &self.keyid, &self.key)?;
        let bad = |m: String| VerifyError::CertificateInvalid(m);
        let v = graft_ir::parse_strict(&bytes).map_err(|e| bad(format!("payload: {e}")))?;
        if dsse::canonical_json(&v)? != bytes {
            return Err(bad("payload is not canonical JSON".into()));
        }
        validate_interpreter_payload(&v).map_err(bad)?;
        let get = |k: &str| v.get(k).and_then(Value::as_str).unwrap_or("").to_string();
        let sel = Selected {
            cert_sha256: sha256_hex(&bytes).map_err(|_| VerifyError::BadDigest("interpreter certificate"))?,
            module_sha256: get("module_sha256"),
            module_name: get("module_name"),
            abi_path: get("abi_path"),
            payload: v,
        };
        self.certs.push(sel.clone());
        Ok(sel)
    }

    /// The newest active certificate for `module_name` that is not revoked. A revoked match is an error
    /// of its own, never silently skipped to an older certificate.
    pub fn select(&self, module_name: &str, pinned_module_sha256: Option<&str>, revoked: &Revocations) -> Result<&Selected, VerifyError> {
        let mut candidates: Vec<&Selected> = self
            .certs
            .iter()
            .filter(|c| c.module_name == module_name)
            .filter(|c| pinned_module_sha256.is_none_or(|p| c.module_sha256 == p))
            .filter(|c| c.payload.get("status").and_then(Value::as_str) == Some("active"))
            .collect();
        candidates.sort_by(|a, b| {
            let ts = |c: &Selected| c.payload.get("issued_at").and_then(Value::as_str).unwrap_or("").to_string();
            ts(a).cmp(&ts(b))
        });
        let chosen = candidates.pop().ok_or_else(|| VerifyError::InterpreterNotCertified(format!("no active certificate for {module_name}")))?;
        if revoked.contains(&chosen.cert_sha256) || revoked.contains(&chosen.module_sha256) {
            return Err(VerifyError::InterpreterRevoked(chosen.module_sha256.clone()));
        }
        Ok(chosen)
    }
}

/// Operator configuration for certification (trusted, not part of the request).
#[derive(Debug, Clone)]
pub struct InterpreterPolicy {
    /// D-13 = R: the module's imports must equal this set exactly.
    pub import_allowlist: BTreeSet<String>,
    pub min_fuzz_cpu_hours: f64,
    /// Seed and size for the native property runs (a fresh CSPRNG seed in production).
    pub seed: u64,
    pub native_cases: u64,
}

/// What the build pipeline and the GO runs report about one module (REQ-V-05).
#[derive(Debug, Clone)]
pub struct InterpreterRequest {
    pub module_name: String,
    pub module_sha256: String,
    pub unstripped_sha256: String,
    /// `sha256` of the module the verifier itself re-stripped from the unstripped file.
    pub restripped_sha256: String,
    pub source_commit: String,
    pub cargo_lock_sha256: String,
    pub toolchain_image_digest: String,
    pub imports: Vec<String>,
    pub memory_max_pages: u64,
    pub abi_path: String,
    /// R: reachable panic sites in the module. S: panic sites in the logic crates.
    pub panic_sites: u64,
    pub panic_sites_inventory_sha256: Option<String>,
    pub wasm_features_valid: bool,
    /// GO-12 outcome (trap and reload behavior).
    pub fault_behavior_passed: bool,
    pub fuzz_cpu_hours: f64,
    pub fuel_a: f64,
    pub fuel_b: f64,
    pub v8_timing: Vec<(String, f64)>,
    pub issued_at: String,
}

/// Run the §6.2 checks and sign an interpreter certificate, or refuse with every failed check listed.
pub fn certify_interpreter(req: &InterpreterRequest, policy: &InterpreterPolicy, custody: &Custody) -> Result<Envelope, VerifyError> {
    let mut fails: Vec<String> = Vec::new();
    if !MODULES.contains(&req.module_name.as_str()) {
        fails.push(format!("unknown module {}", req.module_name));
    }
    for (name, h) in [
        ("module_sha256", &req.module_sha256),
        ("unstripped_sha256", &req.unstripped_sha256),
        ("cargo_lock_sha256", &req.cargo_lock_sha256),
    ] {
        if !is_hex64(h) {
            fails.push(format!("{name} is not a usable SHA-256"));
        }
    }
    if reject_empty_digest(&req.module_sha256).is_err() {
        fails.push("module_sha256 is the empty-input digest".into());
    }
    if req.restripped_sha256 != req.module_sha256 {
        fails.push("strip provenance: the re-stripped unstripped module does not hash to module_sha256".into());
    }
    if req.source_commit.len() != 40 || !req.source_commit.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')) {
        fails.push("source_commit is not a 40-hex commit".into());
    }
    if !is_image_digest(&req.toolchain_image_digest) {
        fails.push("toolchain_image_digest".into());
    }
    if !req.wasm_features_valid {
        fails.push("wasm-tools validate failed for the feature set of the pinned V8".into());
    }
    if !req.fault_behavior_passed {
        fails.push("fault behavior (GO-12) has not passed".into());
    }
    let imports: BTreeSet<&str> = req.imports.iter().map(String::as_str).collect();
    if imports.len() != req.imports.len() {
        fails.push("duplicate imports".into());
    }
    match req.abi_path.as_str() {
        "R" => {
            let allow: BTreeSet<&str> = policy.import_allowlist.iter().map(String::as_str).collect();
            if imports != allow {
                let extra: Vec<&&str> = imports.difference(&allow).collect();
                let missing: Vec<&&str> = allow.difference(&imports).collect();
                fails.push(format!("import gate: extra {extra:?}, missing {missing:?}"));
            }
            if req.panic_sites != 0 {
                fails.push(format!("panic gate (R): {} reachable panic sites, 0 required", req.panic_sites));
            }
        }
        "S" => {
            if req.panic_sites != 0 {
                fails.push(format!("panic gate (S): {} panic sites in logic crates, 0 required", req.panic_sites));
            }
            if !req.panic_sites_inventory_sha256.as_deref().is_some_and(is_hex64) {
                fails.push("panic gate (S): docs/panic-sites.md inventory hash is missing".into());
            }
        }
        other => fails.push(format!("abi_path {other:?} is neither R nor S")),
    }
    if req.module_name != "wg-block" && imports.contains("proxy_send_local_response") {
        fails.push("import gate: a non-Block interpreter imports proxy_send_local_response".into());
    }
    if !(1..=65536).contains(&req.memory_max_pages) {
        fails.push("memory_max_pages".into());
    }
    if !(req.fuzz_cpu_hours.is_finite() && req.fuzz_cpu_hours >= policy.min_fuzz_cpu_hours) {
        fails.push(format!("fuzzing: {} CPU-hours recorded, {} required", req.fuzz_cpu_hours, policy.min_fuzz_cpu_hours));
    }
    if !(req.fuel_a.is_finite() && req.fuel_b.is_finite() && req.fuel_b >= 0.0) {
        fails.push("cost model: fuel a + b*n is not finite".into());
    }
    if req.v8_timing.is_empty() || req.v8_timing.iter().any(|(_, p)| !p.is_finite() || *p < 0.0) {
        fails.push("cost model: the V8 p99 table is empty or invalid".into());
    }
    if !is_utc_timestamp(&req.issued_at) {
        fails.push("issued_at is not a UTC timestamp".into());
    }
    let passed = match crate::checks::interpreter_properties(policy.seed, policy.native_cases) {
        Ok(p) => p,
        Err(f) => {
            fails.push(format!("{} failed in {} after shrinking: {}", f.invariant, f.mode, f.detail));
            Vec::new()
        }
    };
    if !fails.is_empty() {
        return Err(VerifyError::InterpreterCheckFailed(fails));
    }
    let mut p = Map::new();
    p.insert("module_name".into(), json!(req.module_name));
    p.insert("module_sha256".into(), json!(req.module_sha256));
    p.insert("unstripped_sha256".into(), json!(req.unstripped_sha256));
    p.insert("source_commit".into(), json!(req.source_commit));
    p.insert("cargo_lock_sha256".into(), json!(req.cargo_lock_sha256));
    p.insert("toolchain_image_digest".into(), json!(req.toolchain_image_digest));
    let sorted: Vec<&str> = imports.iter().copied().collect();
    let imports_text = sorted.join("\n");
    p.insert("imports_sha256".into(), json!(sha256_hex(imports_text.as_bytes()).map_err(|_| VerifyError::BadDigest("an interpreter with no imports cannot be certified"))?));
    p.insert("imports".into(), json!(sorted));
    p.insert("memory_max_pages".into(), json!(req.memory_max_pages));
    p.insert("abi_path".into(), json!(req.abi_path));
    p.insert("fuzz_cpu_hours".into(), json!(req.fuzz_cpu_hours));
    p.insert("fuel_model".into(), json!({"a": req.fuel_a, "b": req.fuel_b, "unit": "fuel_per_byte"}));
    p.insert("v8_timing".into(), Value::Array(req.v8_timing.iter().map(|(s, us)| json!({"size_class": s, "p99_us": us})).collect()));
    p.insert("properties_passed".into(), json!(passed));
    p.insert("issued_at".into(), json!(req.issued_at));
    p.insert("status".into(), json!("active"));
    if let Some(h) = &req.panic_sites_inventory_sha256 {
        p.insert("panic_sites_inventory_sha256".into(), json!(h));
    }
    let payload = Value::Object(p);
    validate_interpreter_payload(&payload).map_err(|m| VerifyError::CertificateInvalid(format!("own payload: {m}")))?;
    let jcs = dsse::canonical_json(&payload)?;
    Ok(dsse::sign(INTERPRETER_PAYLOAD_TYPE, &jcs, custody.keyid(), custody.signing_key()))
}
