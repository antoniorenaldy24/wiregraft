//! Graft certificates (REQ-V-05, REQ-V-07, REQ-V-08; design §6.10): build the `GraftEvidence` payload,
//! validate it against `schemas/graft-cert.json`, and sign it only when every check passed.

use graft_ir::sha256_hex;
use serde_json::{json, Map, Value};

use crate::backend::{self, BackendPair, BackendReport};
use crate::checks::{run_graft_evidence, Env, EvidenceInputs, EvidenceReport};
use crate::custody::Custody;
use crate::dsse::{self, Envelope, GRAFT_PAYLOAD_TYPE};
use crate::error::VerifyError;
use crate::gen::{Corpus, GenSpec};
use crate::interp::{is_hex64, is_image_digest, is_utc_timestamp};
use crate::intake::Admitted;
use crate::model::{BlockTrigger, DEFAULT_MAX_BODY};
use crate::pipeline::Pipeline;
use crate::policy::{NormalizationPolicy, ResponsePolicy};
use crate::rng::{fresh_nonce, fresh_seed};

/// `policy.min_cases` for the demo profile.
pub const DEMO_MIN_CASES: u64 = 10_000;

/// Facts about the Envoy that ran the evidence. Values come from the GO-14 pin, not from the verifier.
#[derive(Debug, Clone)]
pub struct RuntimeFacts {
    pub envoy_image_digest: String,
    pub envoy_build_version: String,
    pub v8_version: String,
}

#[derive(Debug, Clone)]
pub struct Lifecycle {
    pub not_before: String,
    pub expires_at: String,
}

#[derive(Debug, Clone)]
pub struct PluginConfigHashes {
    pub off: String,
    pub observe: String,
    pub enforce: String,
}

#[derive(Debug, Clone)]
pub struct Audience {
    pub envoy_cluster: String,
    pub listener: String,
}

/// What produced the traffic. A certificate from `NativeModel` evidence says nothing about real Envoy.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HarnessKind {
    NativeModel,
    Envoy,
}

pub struct Harness<'a> {
    pub kind: HarnessKind,
    pub graft: &'a dyn Pipeline,
    pub reference: &'a dyn Pipeline,
    pub with_expiry: &'a dyn Fn(u64) -> Box<dyn Pipeline>,
    pub backend: &'a mut dyn BackendPair,
}

pub struct CertifyConfig<'a> {
    pub runtime: RuntimeFacts,
    pub lifecycle: Lifecycle,
    pub plugin_config: PluginConfigHashes,
    pub audience: Audience,
    pub normalization: &'a NormalizationPolicy,
    pub response: &'a ResponsePolicy,
    pub corpus: &'a Corpus,
    pub n_iid: u64,
    pub min_cases: u64,
    pub max_shrink_calls: usize,
    /// Sign evidence that came from `HarnessKind::NativeModel`. Tests and the sandbox demo only; the
    /// production binary never sets it.
    pub allow_native_model: bool,
}

/// "0 counterexamples in N_iid = 10,000 independent cases (95% bound ≈ 0.03%) + D directed + R corpus (no bound)."
/// The bound is stated for `n_iid` only (REQ-V-07).
pub fn statistical_statement(n_iid: u64, n_directed: u64, n_corpus: u64) -> String {
    fn group(n: u64) -> String {
        let s = n.to_string();
        let mut out = String::new();
        for (i, c) in s.chars().enumerate() {
            if i > 0 && (s.len() - i).is_multiple_of(3) {
                out.push(',');
            }
            out.push(c);
        }
        out
    }
    let pct = if n_iid == 0 { 100.0 } else { 300.0 / n_iid as f64 };
    format!(
        "0 counterexamples in N_iid = {} independent cases (95% bound ≈ {pct:.2}%) + {} directed + {} corpus (no bound).",
        group(n_iid),
        group(n_directed),
        group(n_corpus)
    )
}

fn h64(name: &str, v: &str) -> Result<(), VerifyError> {
    if is_hex64(v) {
        Ok(())
    } else {
        Err(VerifyError::BadRequest(format!("{name} is not a lowercase SHA-256 or is the empty-input digest")))
    }
}

/// The payload of `schemas/graft-cert.json#/$defs/GraftEvidence`.
pub fn build_payload(
    adm: &Admitted,
    rep: &EvidenceReport,
    backend_rep: &BackendReport,
    setup: &backend::BackendSetup,
    cfg: &CertifyConfig<'_>,
    nonce: &str,
) -> Result<Value, VerifyError> {
    for (n, v) in [
        ("OFF", &cfg.plugin_config.off),
        ("OBSERVE", &cfg.plugin_config.observe),
        ("ENFORCE", &cfg.plugin_config.enforce),
    ] {
        h64(&format!("plugin_config_sha256.{n}"), v)?;
    }
    h64("envoy_effective_config_sha256", &adm.envoy_effective_config_sha256)?;
    let corpus_sha = cfg.corpus.sha256()?;
    let irv = graft_ir::ir_value(&adm.ir).map_err(|e| VerifyError::IrInvalid(e.to_string()))?;
    let route = irv.get("route_scope").cloned().unwrap_or(Value::Null);
    let method = route.get("method").and_then(Value::as_str).unwrap_or("");
    let path = route.get("path").and_then(Value::as_str).unwrap_or("");
    let mut parsers = rep.parsers_checked.clone();
    parsers.push(backend_rep.parser.clone());
    let mut p = Map::new();
    p.insert("graft_id".into(), json!(adm.graft_id));
    p.insert("semantic_ir_sha256".into(), json!(adm.semantic_ir_sha256));
    p.insert("tier".into(), json!(adm.tier.as_str()));
    p.insert(
        "interpreter".into(),
        json!({"module_sha256": adm.interpreter.module_sha256, "interpreter_cert_sha256": adm.interpreter.cert_sha256, "abi_path": adm.interpreter.abi_path}),
    );
    p.insert(
        "plugin_config_sha256".into(),
        json!({"OFF": cfg.plugin_config.off, "OBSERVE": cfg.plugin_config.observe, "ENFORCE": cfg.plugin_config.enforce}),
    );
    p.insert("envoy_effective_config_sha256".into(), json!(adm.envoy_effective_config_sha256));
    p.insert(
        "runtime".into(),
        json!({
            "envoy_image_digest": cfg.runtime.envoy_image_digest,
            "envoy_build_version": cfg.runtime.envoy_build_version,
            "v8_version": cfg.runtime.v8_version,
            "runtime_guard_forward_added_data_on_continue": true,
            "normalization_policy_sha256": cfg.normalization.sha256,
            "response_normalization_sha256": cfg.response.sha256,
        }),
    );
    p.insert("openapi_spec_sha256".into(), json!(adm.openapi_spec_sha256));
    p.insert("media_types".into(), irv.get("media_types").cloned().unwrap_or(json!([])));
    p.insert("route_scope".into(), route.clone());
    p.insert("audience".into(), json!({"envoy_cluster": cfg.audience.envoy_cluster, "listener": cfg.audience.listener}));
    p.insert("backend".into(), json!({"image_digest": setup.image_digest, "commit": setup.commit, "label": setup.label}));
    p.insert(
        "verification".into(),
        json!({
            "seed_source": "verifier_csprng",
            "seed": rep.seed,
            "n_iid": rep.n_iid,
            "n_directed": rep.n_directed,
            "n_corpus": rep.n_corpus,
            "counterexamples": 0,
            // Only for n_iid (REQ-V-07): directed and corpus cases carry no bound.
            "iid_upper_bound_95": format!("3/{}", rep.n_iid),
            "envoy_diff_mismatches": 0,
            "backend_diff_failures": backend_rep.failures,
            "framing_violations": 0,
            "matrix_cells": {"passed": rep.matrix.passed, "envoy_rejects": rep.matrix.envoy_rejects},
            "modes_tested": ["OBSERVE", "ENFORCE"],
            "parsers_checked": parsers,
            "unsupported_schema_keywords": [],
        }),
    );
    p.insert("corpus".into(), json!({"provenance": cfg.corpus.provenance.as_str(), "corpus_sha256": corpus_sha, "count": cfg.corpus.items.len()}));
    p.insert("schema_amendment".into(), irv.get("schema_amendment").cloned().unwrap_or(Value::Null));
    p.insert(
        "lifecycle".into(),
        json!({
            "not_before": cfg.lifecycle.not_before,
            "expires_at": cfg.lifecycle.expires_at,
            "max_renewals": 2,
            "renewal_key": format!("{}:{method}:{path}", adm.semantic_ir_sha256),
        }),
    );
    p.insert("nonce".into(), json!(nonce));
    let payload = Value::Object(p);
    validate_graft_payload(&payload).map_err(VerifyError::CertificateInvalid)?;
    Ok(payload)
}

/// Mirrors `schemas/graft-cert.json#/$defs/GraftEvidence` (a test checks both agree on good and bad payloads).
pub fn validate_graft_payload(v: &Value) -> Result<(), String> {
    let o = v.as_object().ok_or("payload is not an object")?;
    const KEYS: [&str; 17] = [
        "graft_id",
        "semantic_ir_sha256",
        "tier",
        "interpreter",
        "plugin_config_sha256",
        "envoy_effective_config_sha256",
        "runtime",
        "openapi_spec_sha256",
        "media_types",
        "route_scope",
        "audience",
        "backend",
        "verification",
        "corpus",
        "schema_amendment",
        "lifecycle",
        "nonce",
    ];
    if let Some(k) = o.keys().find(|k| !KEYS.contains(&k.as_str())) {
        return Err(format!("unknown field {k}"));
    }
    if let Some(k) = KEYS.iter().find(|k| !o.contains_key(**k)) {
        return Err(format!("missing field {k}"));
    }
    let obj = |k: &str| o.get(k).and_then(Value::as_object).ok_or_else(|| format!("{k} is not an object"));
    let exact = |m: &Map<String, Value>, keys: &[&str], what: &str| -> Result<(), String> {
        if m.len() != keys.len() || keys.iter().any(|k| !m.contains_key(*k)) {
            return Err(format!("{what} has the wrong fields"));
        }
        Ok(())
    };
    let hex = |m: &Map<String, Value>, k: &str| -> Result<(), String> {
        if m.get(k).and_then(Value::as_str).is_some_and(is_hex64) {
            Ok(())
        } else {
            Err(format!("{k} is not a usable SHA-256"))
        }
    };
    let top_hex = |k: &str| -> Result<(), String> { hex(o, k) };
    top_hex("semantic_ir_sha256")?;
    top_hex("envoy_effective_config_sha256")?;
    top_hex("openapi_spec_sha256")?;
    if !matches!(o.get("tier").and_then(Value::as_str), Some("NORMALIZE" | "BLOCK")) {
        return Err("tier".into());
    }
    if !o.get("graft_id").is_some_and(Value::is_string) {
        return Err("graft_id".into());
    }
    let i = obj("interpreter")?;
    exact(i, &["module_sha256", "interpreter_cert_sha256", "abi_path"], "interpreter")?;
    hex(i, "module_sha256")?;
    hex(i, "interpreter_cert_sha256")?;
    if !matches!(i.get("abi_path").and_then(Value::as_str), Some("R" | "S")) {
        return Err("interpreter.abi_path".into());
    }
    let pc = obj("plugin_config_sha256")?;
    exact(pc, &["OFF", "OBSERVE", "ENFORCE"], "plugin_config_sha256")?;
    for k in ["OFF", "OBSERVE", "ENFORCE"] {
        hex(pc, k)?;
    }
    let rt = obj("runtime")?;
    exact(
        rt,
        &["envoy_image_digest", "envoy_build_version", "v8_version", "runtime_guard_forward_added_data_on_continue", "normalization_policy_sha256", "response_normalization_sha256"],
        "runtime",
    )?;
    if !rt.get("envoy_image_digest").and_then(Value::as_str).is_some_and(is_image_digest) {
        return Err("runtime.envoy_image_digest".into());
    }
    if rt.get("runtime_guard_forward_added_data_on_continue") != Some(&Value::Bool(true)) {
        return Err("runtime guard filter_manager_forward_added_data_on_continue must be true".into());
    }
    hex(rt, "normalization_policy_sha256")?;
    hex(rt, "response_normalization_sha256")?;
    if !o.get("media_types").and_then(Value::as_array).is_some_and(|a| a.iter().all(Value::is_string)) {
        return Err("media_types".into());
    }
    let rs = obj("route_scope")?;
    exact(rs, &["method", "path"], "route_scope")?;
    let b = obj("backend")?;
    exact(b, &["image_digest", "commit", "label"], "backend")?;
    if !b.get("image_digest").and_then(Value::as_str).is_some_and(is_image_digest) || !matches!(b.get("label").and_then(Value::as_str), Some("real-oss" | "our-test-backend")) {
        return Err("backend".into());
    }
    let a = obj("audience")?;
    exact(a, &["envoy_cluster", "listener"], "audience")?;
    let ver = obj("verification")?;
    exact(
        ver,
        &[
            "seed_source",
            "seed",
            "n_iid",
            "n_directed",
            "n_corpus",
            "counterexamples",
            "iid_upper_bound_95",
            "envoy_diff_mismatches",
            "backend_diff_failures",
            "framing_violations",
            "matrix_cells",
            "modes_tested",
            "parsers_checked",
            "unsupported_schema_keywords",
        ],
        "verification",
    )?;
    if ver.get("seed_source").and_then(Value::as_str) != Some("verifier_csprng") {
        return Err("verification.seed_source".into());
    }
    if !ver.get("seed").is_some_and(Value::is_u64) || !ver.get("n_directed").is_some_and(Value::is_u64) || !ver.get("n_corpus").is_some_and(Value::is_u64) {
        return Err("verification counts".into());
    }
    if !ver.get("n_iid").and_then(Value::as_u64).is_some_and(|n| n >= DEMO_MIN_CASES) {
        return Err(format!("verification.n_iid must be at least {DEMO_MIN_CASES}"));
    }
    for k in ["counterexamples", "envoy_diff_mismatches", "backend_diff_failures", "framing_violations"] {
        if ver.get(k).and_then(Value::as_u64) != Some(0) {
            return Err(format!("verification.{k} must be 0"));
        }
    }
    if !ver.get("iid_upper_bound_95").is_some_and(Value::is_string) {
        return Err("iid_upper_bound_95".into());
    }
    let mc = ver.get("matrix_cells").and_then(Value::as_object).ok_or("matrix_cells")?;
    exact(mc, &["passed", "envoy_rejects"], "matrix_cells")?;
    let modes: Vec<&str> = ver.get("modes_tested").and_then(Value::as_array).map(|a| a.iter().filter_map(Value::as_str).collect()).unwrap_or_default();
    if modes.len() != 2 || !modes.contains(&"OBSERVE") || !modes.contains(&"ENFORCE") {
        return Err("modes_tested must be OBSERVE and ENFORCE".into());
    }
    if !ver.get("parsers_checked").and_then(Value::as_array).is_some_and(|a| a.iter().any(|x| x == "serde_json")) {
        return Err("parsers_checked must contain serde_json".into());
    }
    if ver.get("unsupported_schema_keywords").and_then(Value::as_array).is_none_or(|a| !a.is_empty()) {
        return Err("unsupported_schema_keywords must be empty".into());
    }
    let c = obj("corpus")?;
    exact(c, &["provenance", "corpus_sha256", "count"], "corpus")?;
    hex(c, "corpus_sha256")?;
    if !matches!(c.get("provenance").and_then(Value::as_str), Some("live_ram_ring" | "synthetic_sandbox")) || !c.get("count").is_some_and(Value::is_u64) {
        return Err("corpus".into());
    }
    match o.get("schema_amendment") {
        Some(Value::Null) | Some(Value::Object(_)) => {}
        _ => return Err("schema_amendment".into()),
    }
    let lc = obj("lifecycle")?;
    exact(lc, &["not_before", "expires_at", "max_renewals", "renewal_key"], "lifecycle")?;
    let (nb, ex) = (lc.get("not_before").and_then(Value::as_str).unwrap_or(""), lc.get("expires_at").and_then(Value::as_str).unwrap_or(""));
    if !is_utc_timestamp(nb) || !is_utc_timestamp(ex) || nb >= ex {
        return Err("lifecycle timestamps must be UTC and not_before < expires_at".into());
    }
    if !lc.get("max_renewals").and_then(Value::as_u64).is_some_and(|n| n <= 2) || !lc.get("renewal_key").is_some_and(Value::is_string) {
        return Err("lifecycle.max_renewals / renewal_key".into());
    }
    let nonce = o.get("nonce").and_then(Value::as_str).unwrap_or("");
    if nonce.len() != 32 || !nonce.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')) {
        return Err("nonce must be 128 bits as 32 lowercase hex characters".into());
    }
    Ok(())
}

/// The generator spec and route facts for an admitted graft.
pub fn build_gen_spec(adm: &Admitted) -> Result<(GenSpec, String, String, Vec<String>), VerifyError> {
    let v = graft_ir::ir_value(&adm.ir).map_err(|e| VerifyError::IrInvalid(e.to_string()))?;
    let s = |p: &str| v.pointer(p).and_then(Value::as_str).unwrap_or("").to_string();
    let transforms: Vec<String> = v
        .get("transforms")
        .and_then(Value::as_array)
        .map(|a| a.iter().filter_map(|t| t.get("json_pointer").and_then(Value::as_str).map(str::to_string)).collect())
        .unwrap_or_default();
    let trigger = v.get("trigger").and_then(|t| {
        let kind = t.get("kind").and_then(Value::as_str)?.to_string();
        let status = graft_ir::BLOCK_TABLE.iter().find(|e| serde_json::to_value(e.kind).ok().and_then(|k| k.as_str().map(|x| x == kind)).unwrap_or(false))?.status;
        Some(BlockTrigger { kind, pointer: t.get("json_pointer").and_then(Value::as_str).map(str::to_string), limit: t.get("limit").and_then(Value::as_u64), status })
    });
    let spec = GenSpec {
        schema: adm.schema.clone(),
        pointers: transforms,
        max_spans: usize::try_from(v.pointer("/policy/max_spans").and_then(Value::as_u64).unwrap_or(1)).unwrap_or(1),
        trigger,
    };
    let media: Vec<String> = v.get("media_types").and_then(Value::as_array).map(|a| a.iter().filter_map(|m| m.as_str().map(str::to_string)).collect()).unwrap_or_default();
    Ok((spec, s("/route_scope/method"), s("/route_scope/path"), media))
}

/// The gate between evidence and a signature (REQ-V-08.1): every check ran, every counter is 0.
pub fn certify_graft(adm: &Admitted, harness: Harness<'_>, cfg: &CertifyConfig<'_>, custody: &Custody) -> Result<Envelope, VerifyError> {
    let seed = fresh_seed()?;
    certify_graft_with_seed(adm, harness, cfg, custody, seed)
}

/// Same as `certify_graft`, replaying a recorded seed (for example to reproduce a failure).
pub fn certify_graft_with_seed(adm: &Admitted, harness: Harness<'_>, cfg: &CertifyConfig<'_>, custody: &Custody, seed: u64) -> Result<Envelope, VerifyError> {
    if harness.kind == HarnessKind::NativeModel && !cfg.allow_native_model {
        return Err(VerifyError::BackendSetup("the evidence harness is the native model; real Envoy is required to sign (GO-2)".into()));
    }
    if cfg.n_iid < cfg.min_cases || cfg.n_iid < DEMO_MIN_CASES {
        return Err(VerifyError::InsufficientCases { requested: cfg.n_iid, min: cfg.min_cases.max(DEMO_MIN_CASES) });
    }
    let (spec, method, path, media) = build_gen_spec(adm)?;
    let env = Env {
        graft: harness.graft,
        reference: harness.reference,
        with_expiry: harness.with_expiry,
        policy: cfg.normalization,
        spec: &spec,
        tier: adm.tier,
        method: method.clone(),
        path: path.clone(),
        media: media.clone(),
        max_body: DEFAULT_MAX_BODY,
    };
    let rep = run_graft_evidence(&EvidenceInputs { admitted: adm, env, corpus: cfg.corpus, seed, n_iid: cfg.n_iid, min_cases: cfg.min_cases, max_shrink_calls: cfg.max_shrink_calls })?;
    let setup = harness.backend.setup();
    let backend_rep = backend::run_backend_differential(
        harness.backend,
        &spec,
        adm.tier,
        &method,
        &path,
        media.first().map(String::as_str).unwrap_or("application/json"),
        cfg.corpus,
        cfg.response,
        seed,
        300,
        50,
    )?;
    if backend_rep.failures != 0 {
        return Err(VerifyError::BackendSetup("backend differential failures are not zero".into()));
    }
    let nonce = fresh_nonce()?;
    let payload = build_payload(adm, &rep, &backend_rep, &setup, cfg, &nonce)?;
    let jcs = dsse::canonical_json(&payload)?;
    if sha256_hex(&jcs).is_err() {
        return Err(VerifyError::BadDigest("empty certificate payload"));
    }
    Ok(dsse::sign(GRAFT_PAYLOAD_TYPE, &jcs, custody.keyid(), custody.signing_key()))
}

/// Verify a graft certificate envelope: signature, payload type, canonical payload and shape.
pub fn verify_graft_cert(env: &Envelope, keyid: &str, key: &ed25519_dalek::VerifyingKey) -> Result<Value, VerifyError> {
    let bytes = env.verify(GRAFT_PAYLOAD_TYPE, keyid, key)?;
    let v = graft_ir::parse_strict(&bytes).map_err(|e| VerifyError::CertificateInvalid(e.to_string()))?;
    if dsse::canonical_json(&v)? != bytes {
        return Err(VerifyError::CertificateInvalid("payload is not canonical JSON".into()));
    }
    validate_graft_payload(&v).map_err(VerifyError::CertificateInvalid)?;
    Ok(v)
}
