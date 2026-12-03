//! Task 6 (DSSE graft certificate per `schemas/graft-cert.json`, structured counterexample output) and
//! task 7 (certificate cache labeled Recorded).
//!
//! The evidence behind these certificates comes from the native model (`HarnessKind::NativeModel`), so
//! the tests set `allow_native_model`. The production path refuses that harness.

mod common;

use std::sync::OnceLock;

use common::*;
use serde_json::{json, Value};
use wg_verifier::backend::{ModelBackend, ModelBackendPair};
use wg_verifier::cache::{CacheKey, CertCache};
use wg_verifier::cert::{
    certify_graft, certify_graft_with_seed, statistical_statement, validate_graft_payload, verify_graft_cert, Audience, CertifyConfig,
    Harness, HarnessKind, Lifecycle, PluginConfigHashes, RuntimeFacts, DEMO_MIN_CASES,
};
use wg_verifier::custody::Custody;
use wg_verifier::dsse::{self, Envelope, GRAFT_PAYLOAD_TYPE};
use wg_verifier::error::VerifyError;
use wg_verifier::fixtures::{hex_of, Sandbox};
use wg_verifier::gen::Corpus;
use wg_verifier::intake::Admitted;
use wg_verifier::model::Fault;
use wg_verifier::pipeline::Pipeline;
use wg_verifier::policy::{NormalizationPolicy, ResponsePolicy, Revocations, DEFAULT_NORMALIZATION, DEFAULT_RESPONSE_NORMALIZATION};

fn runtime() -> RuntimeFacts {
    RuntimeFacts { envoy_image_digest: format!("sha256:{}", hex_of('1')), envoy_build_version: "1.39.1".into(), v8_version: "fixture-v8".into() }
}

fn certify(
    adm: &Admitted,
    sb: &Sandbox,
    fault: Fault,
    n_iid: u64,
    seed: Option<u64>,
    allow_native: bool,
    tweak: impl FnOnce(&mut ModelBackendPair),
) -> Result<Envelope, VerifyError> {
    let r = rig(adm);
    let graft = r.base.clone().with_fault(fault);
    let factory = r.base.clone().with_fault(fault);
    let with_expiry = move |e: u64| -> Box<dyn Pipeline> { Box::new(factory.clone().with_expiry(e)) };
    let mut pair = ModelBackendPair::new(ModelBackend::new(adm.schema.clone(), "b"), r.base.clone());
    tweak(&mut pair);
    let normalization = NormalizationPolicy::parse(DEFAULT_NORMALIZATION).expect("policy");
    let response = ResponsePolicy::parse(DEFAULT_RESPONSE_NORMALIZATION).expect("policy");
    let corpus = Corpus::synthetic(&r.spec, 7, 30);
    let cfg = CertifyConfig {
        runtime: runtime(),
        lifecycle: Lifecycle { not_before: "2026-12-03T00:10:00Z".into(), expires_at: "2026-12-03T01:10:00Z".into() },
        plugin_config: PluginConfigHashes { off: hex_of('2'), observe: hex_of('3'), enforce: hex_of('4') },
        audience: Audience { envoy_cluster: "sandbox-room-1".into(), listener: "ingress_http".into() },
        normalization: &normalization,
        response: &response,
        corpus: &corpus,
        n_iid,
        min_cases: DEMO_MIN_CASES,
        max_shrink_calls: 300,
        allow_native_model: allow_native,
    };
    let harness = Harness { kind: HarnessKind::NativeModel, graft: &graft, reference: &r.reference, with_expiry: &with_expiry, backend: &mut pair };
    match seed {
        Some(s) => certify_graft_with_seed(adm, harness, &cfg, &sb.custody, s),
        None => certify_graft(adm, harness, &cfg, &sb.custody),
    }
}

/// One full 10,000-case Normalize certificate, shared by the tests below.
fn normalize_cert() -> &'static (Envelope, Value) {
    static CERT: OnceLock<(Envelope, Value)> = OnceLock::new();
    CERT.get_or_init(|| {
        let sb = sandbox();
        let adm = sb.normalize().expect("adm");
        let env = certify(&adm, &sb, Fault::None, 10_000, Some(2026_1203), true, |_| {}).expect("a certificate");
        let payload = verify_graft_cert(&env, sb.custody.keyid(), &sb.custody.verifying_key()).expect("verifies");
        (env, payload)
    })
}

#[test]
fn the_certificate_matches_the_schema_and_records_the_evidence() {
    let (env, p) = normalize_cert();
    let v = schema_validator("graft-cert.json", "GraftEvidence");
    assert!(v.is_valid(p), "{:?}", errors_of(&v, p));
    assert_eq!(env.payload_type, GRAFT_PAYLOAD_TYPE);
    assert_eq!(env.signatures.len(), 1);
    assert_eq!(env.signatures[0].0, "wg-verifier-fixture");
    // The envelope itself has exactly the DSSE fields.
    let j = env.to_json();
    assert_eq!(j.as_object().map(|o| o.len()), Some(3));
    let ver = &p["verification"];
    assert_eq!(ver["seed_source"], "verifier_csprng");
    assert_eq!(ver["seed"], json!(2026_1203u64));
    assert_eq!(ver["n_iid"], 10_000);
    assert!(ver["n_directed"].as_u64().unwrap_or(0) > 100);
    assert_eq!(ver["n_corpus"], 30);
    for k in ["counterexamples", "envoy_diff_mismatches", "backend_diff_failures", "framing_violations"] {
        assert_eq!(ver[k], 0, "{k}");
    }
    assert_eq!(ver["iid_upper_bound_95"], "3/10000", "the bound is computed from n_iid only");
    assert_eq!(ver["modes_tested"], json!(["OBSERVE", "ENFORCE"]));
    assert_eq!(ver["unsupported_schema_keywords"], json!([]));
    let parsers: Vec<&str> = ver["parsers_checked"].as_array().expect("parsers").iter().filter_map(Value::as_str).collect();
    assert!(parsers.contains(&"serde_json") && parsers.iter().any(|p| p.contains("model-backend")), "{parsers:?}");
    assert_eq!(ver["matrix_cells"]["envoy_rejects"], 0);
    assert_eq!(ver["matrix_cells"]["passed"], 8 * 3 * 7 * 2 * 2 * 2);
    assert_eq!(p["tier"], "NORMALIZE");
    assert_eq!(p["runtime"]["runtime_guard_forward_added_data_on_continue"], true);
    assert_eq!(p["runtime"]["normalization_policy_sha256"], NormalizationPolicy::parse(DEFAULT_NORMALIZATION).expect("p").sha256);
    assert_eq!(p["runtime"]["response_normalization_sha256"], ResponsePolicy::parse(DEFAULT_RESPONSE_NORMALIZATION).expect("p").sha256);
    assert_eq!(p["corpus"]["provenance"], "synthetic_sandbox");
    assert_eq!(p["corpus"]["count"], 30);
    assert_eq!(p["backend"]["label"], "our-test-backend");
    assert_eq!(p["schema_amendment"], Value::Null);
    assert_eq!(p["audience"]["envoy_cluster"], "sandbox-room-1");
    assert_eq!(p["lifecycle"]["max_renewals"], 2);
    assert!(p["lifecycle"]["renewal_key"].as_str().unwrap_or("").ends_with(":POST:/api/v1/items"));
    assert_eq!(p["route_scope"], json!({"method": "POST", "path": "/api/v1/items"}));
    assert_eq!(p["interpreter"]["abi_path"], "R");
    // No raw corpus bytes anywhere in the payload (REQ-V-10).
    let text = String::from_utf8_lossy(&env.payload_bytes().expect("b64")).to_string();
    let r = rig(&sandbox().normalize().expect("adm"));
    for item in Corpus::synthetic(&r.spec, 7, 30).items.iter().take(5) {
        assert!(!text.contains(&String::from_utf8_lossy(item).to_string()));
    }
    // Hashes are never the empty-input digest.
    assert!(!text.contains(graft_ir::EMPTY_SHA256_HEX));
}

#[test]
fn the_payload_is_canonical_json_and_the_signature_covers_the_pae() {
    let sb = sandbox();
    let (env, p) = normalize_cert();
    let bytes = env.payload_bytes().expect("b64");
    assert_eq!(dsse::canonical_json(p).expect("jcs"), bytes);
    let pae = dsse::pae(&env.payload_type, &bytes);
    assert!(pae.starts_with(format!("DSSEv1 {} {} {} ", GRAFT_PAYLOAD_TYPE.len(), GRAFT_PAYLOAD_TYPE, bytes.len()).as_bytes()));
    assert!(env.verify(GRAFT_PAYLOAD_TYPE, sb.custody.keyid(), &sb.custody.verifying_key()).is_ok());
}

#[test]
fn verification_fails_for_other_keys_other_ids_and_tampered_payloads() {
    let sb = sandbox();
    let (env, _) = normalize_cert();
    let other = Custody::from_seed([42u8; 32], "x");
    assert!(verify_graft_cert(env, sb.custody.keyid(), &other.verifying_key()).is_err());
    assert!(verify_graft_cert(env, "other-key-id", &sb.custody.verifying_key()).is_err());
    let mut t = env.clone();
    let mut b = t.payload_bytes().expect("b64");
    let at = b.iter().position(|&c| c == b'N').expect("N");
    b[at] = b'B';
    t.payload = base64::Engine::encode(&base64::engine::general_purpose::STANDARD, &b);
    assert!(verify_graft_cert(&t, sb.custody.keyid(), &sb.custody.verifying_key()).is_err());
    let mut wrong_type = env.clone();
    wrong_type.payload_type = "application/vnd.wiregraft.interpreter-cert.v1+json".into();
    assert!(verify_graft_cert(&wrong_type, sb.custody.keyid(), &sb.custody.verifying_key()).is_err());
    // Envelope JSON round-trips and rejects unknown fields.
    assert_eq!(&Envelope::from_json(&env.to_json()).expect("round trip"), env);
    let mut j = env.to_json();
    j["extra"] = json!(1);
    assert!(Envelope::from_json(&j).is_err());
}

#[test]
fn nothing_is_signed_unless_every_check_passed() {
    let sb = sandbox();
    let adm = sb.normalize().expect("adm");
    // A wrong interpreter: the first failing invariant is returned with a shrunk counterexample, no envelope.
    let e = certify(&adm, &sb, Fault::OffByOneSplice, 10_000, Some(1), true, |_| {}).expect_err("no certificate");
    let f = failure_of(e);
    assert_eq!(f.invariant, "I-2B");
    let ce = f.counterexample.as_ref().expect("counterexample");
    assert!(ce.input.len() < 60, "shrunk to {} bytes", ce.input.len());
    let j = f.to_json();
    assert_eq!(j["error"], "EVIDENCE_FAILED");
    assert_eq!(j["invariant"], "I-2B");
    assert_eq!(j["mode"], "ENFORCE");
    assert!(j["counterexample"]["shrunk_input"].is_string() && j["counterexample"]["len"].is_u64());
    assert_eq!(j["seed"], 1);
    // A backend that disagrees blocks the signature too.
    let e = certify(&adm, &sb, Fault::None, 10_000, Some(1), true, |p| p.direct_instance.max_body = 10).expect_err("backend");
    assert_eq!(failure_of(e).invariant, "I-14");
}

#[test]
fn the_native_model_cannot_sign_in_production_and_case_counts_are_enforced() {
    let sb = sandbox();
    let adm = sb.normalize().expect("adm");
    let e = certify(&adm, &sb, Fault::None, 10_000, Some(1), false, |_| {}).expect_err("refused");
    assert_eq!(e.code(), "BACKEND_SETUP");
    assert!(e.to_string().contains("native model"));
    let e = certify(&adm, &sb, Fault::None, 9_999, Some(1), true, |_| {}).expect_err("too few");
    assert_eq!(e, VerifyError::InsufficientCases { requested: 9_999, min: 10_000 });
}

#[test]
fn every_run_draws_a_fresh_seed_from_the_csprng_and_records_it_in_the_failure() {
    let sb = sandbox();
    let adm = sb.normalize().expect("adm");
    let seeds: Vec<u64> = (0..3)
        .map(|_| failure_of(certify(&adm, &sb, Fault::OffByOneSplice, 10_000, None, true, |_| {}).expect_err("fails")).seed.expect("seed"))
        .collect();
    assert!(seeds[0] != seeds[1] && seeds[1] != seeds[2], "{seeds:?}");
    assert!(seeds.iter().all(|s| *s < (1 << 53)));
}

#[test]
fn block_grafts_are_certified_too() {
    let sb = sandbox();
    let adm = sb.block_a2("json_depth_exceeds", Some(8), None).expect("adm");
    let env = certify(&adm, &sb, Fault::None, 10_000, Some(8), true, |_| {}).expect("certificate");
    let p = verify_graft_cert(&env, sb.custody.keyid(), &sb.custody.verifying_key()).expect("verifies");
    let v = schema_validator("graft-cert.json", "GraftEvidence");
    assert!(v.is_valid(&p), "{:?}", errors_of(&v, &p));
    assert_eq!(p["tier"], "BLOCK");
    // The signed amendment travels with the certificate and matches the graft-ir schema (inlined by the validator).
    assert_eq!(p["schema_amendment"]["signer"], "approver-1");
    assert_eq!(p["interpreter"]["module_sha256"], hex_of('b'));
}

#[test]
fn the_validator_and_the_json_schema_agree_on_bad_payloads() {
    let (_, good) = normalize_cert();
    let v = schema_validator("graft-cert.json", "GraftEvidence");
    assert!(v.is_valid(good) && validate_graft_payload(good).is_ok());
    type Edit = (&'static str, fn(&mut Value));
    let edits: [Edit; 18] = [
        ("n_iid below 10000", |p| p["verification"]["n_iid"] = json!(9_999)),
        ("counterexamples 1", |p| p["verification"]["counterexamples"] = json!(1)),
        ("backend failures 1", |p| p["verification"]["backend_diff_failures"] = json!(1)),
        ("framing violations 1", |p| p["verification"]["framing_violations"] = json!(2)),
        ("one mode", |p| p["verification"]["modes_tested"] = json!(["ENFORCE"])),
        ("no serde_json", |p| p["verification"]["parsers_checked"] = json!(["backend"])),
        ("unsupported keywords", |p| p["verification"]["unsupported_schema_keywords"] = json!(["oneOf"])),
        ("short nonce", |p| p["nonce"] = json!("abcd")),
        ("empty-input digest", |p| p["semantic_ir_sha256"] = json!(graft_ir::EMPTY_SHA256_HEX)),
        ("uppercase digest", |p| p["envoy_effective_config_sha256"] = json!("A".repeat(64))),
        ("runtime guard false", |p| p["runtime"]["runtime_guard_forward_added_data_on_continue"] = json!(false)),
        ("extra field", |p| p["surprise"] = json!(1)),
        ("missing field", |p| {
            p.as_object_mut().map(|o| o.remove("corpus"));
        }),
        ("tier REFUSE", |p| p["tier"] = json!("REFUSE")),
        ("backend label", |p| p["backend"]["label"] = json!("real backend")),
        ("renewals 3", |p| p["lifecycle"]["max_renewals"] = json!(3)),
        ("image digest", |p| p["runtime"]["envoy_image_digest"] = json!("latest")),
        ("amendment string", |p| p["schema_amendment"] = json!("x")),
    ];
    for (label, edit) in edits {
        let mut p = good.clone();
        edit(&mut p);
        assert!(!v.is_valid(&p), "{label}: the JSON Schema accepts it");
        assert!(validate_graft_payload(&p).is_err(), "{label}: the verifier's own validator accepts it");
    }
}

#[test]
fn statistical_honesty_the_bound_is_for_n_iid_only() {
    let s = statistical_statement(10_000, 412, 30);
    assert_eq!(s, "0 counterexamples in N_iid = 10,000 independent cases (95% bound ≈ 0.03%) + 412 directed + 30 corpus (no bound).");
    assert_eq!(s.matches('%').count(), 2, "one percentage, for N_iid only: {s}");
    assert!(statistical_statement(50_000, 0, 0).contains("≈ 0.01%"));
    assert!(statistical_statement(1_234_567, 1, 1).contains("1,234,567"));
    let (_, p) = normalize_cert();
    assert!(p["verification"].get("directed_upper_bound").is_none() && p["verification"].get("corpus_upper_bound").is_none());
}

// ---------------------------------------------------------------- task 7: cache

fn key(i: u8) -> CacheKey {
    CacheKey {
        semantic_ir_sha256: hex_of('a'),
        interpreter_cert_sha256: hex_of('b'),
        envoy_effective_config_sha256: hex_of('c'),
        backend_digest: format!("sha256:{}", hex_of((b'0' + i) as char)),
    }
}

#[test]
fn a_cache_hit_is_labeled_recorded_with_the_original_run_time() {
    let (env, _) = normalize_cert();
    let mut c = CertCache::new();
    c.insert(key(1), env.clone(), "2026-12-03T00:11:00Z", "2026-12-03T01:10:00Z", &hex_of('a'));
    let hit = c.lookup(&key(1), "2026-12-03T00:30:00Z", &Revocations::default()).expect("hit");
    assert_eq!((hit.label, hit.original_run_at.as_str()), ("Recorded", "2026-12-03T00:11:00Z"));
    assert_eq!(&hit.envelope, env);
    // Each component of the key matters.
    let mut k = key(1);
    k.semantic_ir_sha256 = hex_of('d');
    assert!(c.lookup(&k, "2026-12-03T00:30:00Z", &Revocations::default()).is_none());
    let mut k = key(1);
    k.interpreter_cert_sha256 = hex_of('d');
    assert!(c.lookup(&k, "2026-12-03T00:30:00Z", &Revocations::default()).is_none());
    let mut k = key(1);
    k.envoy_effective_config_sha256 = hex_of('d');
    assert!(c.lookup(&k, "2026-12-03T00:30:00Z", &Revocations::default()).is_none());
    assert!(c.lookup(&key(2), "2026-12-03T00:30:00Z", &Revocations::default()).is_none(), "backend digest");
    assert_eq!(c.len(), 1);
}

#[test]
fn expired_and_revoked_entries_are_never_served() {
    let (env, _) = normalize_cert();
    let mut c = CertCache::new();
    c.insert(key(1), env.clone(), "2026-12-03T00:11:00Z", "2026-12-03T01:10:00Z", &hex_of('a'));
    assert!(c.lookup(&key(1), "2026-12-03T01:10:00Z", &Revocations::default()).is_none(), "expired at expires_at");
    assert!(c.is_empty(), "stale entries are dropped");

    c.insert(key(1), env.clone(), "2026-12-03T00:11:00Z", "2026-12-03T01:10:00Z", &hex_of('a'));
    c.insert(key(2), env.clone(), "2026-12-03T00:11:00Z", "2026-12-03T01:10:00Z", &hex_of('e'));
    let mut rev = Revocations::default();
    rev.insert(&hex_of('a')); // the module hash
    assert!(c.lookup(&key(1), "2026-12-03T00:12:00Z", &rev).is_none());
    c.insert(key(1), env.clone(), "2026-12-03T00:11:00Z", "2026-12-03T01:10:00Z", &hex_of('a'));
    assert_eq!(c.purge_revoked(&rev), 1);
    let mut rev2 = Revocations::default();
    rev2.insert(&hex_of('b')); // the interpreter certificate hash used in key(): every entry depends on it
    assert_eq!(c.purge_revoked(&rev2), 1);
    assert!(c.is_empty());
}

#[test]
fn the_cache_key_is_derived_from_the_certificate_itself() {
    let (_, p) = normalize_cert();
    let k = CacheKey {
        semantic_ir_sha256: p["semantic_ir_sha256"].as_str().unwrap_or("").into(),
        interpreter_cert_sha256: p["interpreter"]["interpreter_cert_sha256"].as_str().unwrap_or("").into(),
        envoy_effective_config_sha256: p["envoy_effective_config_sha256"].as_str().unwrap_or("").into(),
        backend_digest: p["backend"]["image_digest"].as_str().unwrap_or("").into(),
    };
    assert!(k.semantic_ir_sha256.len() == 64 && k.interpreter_cert_sha256.len() == 64 && k.backend_digest.starts_with("sha256:"));
}
