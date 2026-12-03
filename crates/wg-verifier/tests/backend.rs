//! Task 5: I-14 with two reset backend instances and `policy/response-normalization.toml`.
//! The backend is the native model (`ModelBackendPair`); GO-1 needs the real pinned backend [VERIFY-BUILD].

mod common;

use common::*;
use graft_ir::Tier;
use serde_json::json;
use wg_verifier::backend::{check_setup, in_failure_set, normalize_response, run_backend_differential, BackendResponse, BackendSetup, ModelBackend, ModelBackendPair};
use wg_verifier::error::VerifyError;
use wg_verifier::gen::{Corpus, INT_EDGES};
use wg_verifier::intake::Admitted;
use wg_verifier::policy::{ResponsePolicy, DEFAULT_RESPONSE_NORMALIZATION};

fn response_policy() -> ResponsePolicy {
    ResponsePolicy::parse(DEFAULT_RESPONSE_NORMALIZATION).expect("policy")
}

fn pair_for(adm: &Admitted, tweak: impl Fn(&mut ModelBackend)) -> (ModelBackendPair, Rigged) {
    let r = rig(adm);
    let mut be = ModelBackend::new(adm.schema.clone(), "b");
    tweak(&mut be);
    (ModelBackendPair::new(be, r.base.clone()), Rigged { rig: r })
}

struct Rigged {
    rig: Rig,
}

fn run(adm: &Admitted, pair: &mut ModelBackendPair, rg: &Rigged, policy: &ResponsePolicy, batch: u64) -> Result<wg_verifier::backend::BackendReport, VerifyError> {
    let corpus = Corpus::synthetic(&rg.rig.spec, 5, 20);
    run_backend_differential(pair, &rg.rig.spec, adm.tier, &rg.rig.method, &rg.rig.path, "application/json", &corpus, policy, 9, 200, batch)
}

#[test]
fn a_consistent_backend_passes_all_three_checks_for_normalize() {
    let sb = sandbox();
    let adm = sb.normalize().expect("adm");
    let (mut pair, rg) = pair_for(&adm, |_| {});
    let rep = run(&adm, &mut pair, &rg, &response_policy(), 10).expect("I-14");
    assert!(rep.identity_checked > 20, "(a) {}", rep.identity_checked);
    assert!(rep.outputs_accepted > 10, "(b) {}", rep.outputs_accepted);
    assert!(rep.left_alone > 0, "inputs the graft must not touch are reported, not failed");
    assert_eq!(rep.failures, 0);
    assert_eq!(rep.edge_values_exercised, INT_EDGES.map(String::from).to_vec());
    assert_eq!(rep.response_normalization_sha256, response_policy().sha256);
    assert!(pair.resets > 5, "reset per batch of 10: {}", pair.resets);
    assert!(rep.parser.contains("serde_json"));
}

#[test]
fn reset_happens_per_case_on_routes_with_uniqueness_constraints() {
    let sb = sandbox();
    let adm = sb.normalize().expect("adm");
    let (mut pair, rg) = pair_for(&adm, |_| {});
    pair.setup.reset_per_case = true;
    let rep = run(&adm, &mut pair, &rg, &response_policy(), 1000).expect("I-14");
    assert!(pair.resets >= rep.identity_checked, "{} resets for {} checks", pair.resets, rep.identity_checked);
}

#[test]
fn a_backend_that_parses_int64_fields_as_int32_fails_check_b_with_a_shrunk_counterexample() {
    // The spec says `count` is int64. This backend crashes on anything wider than int32. The graft
    // correctly turns "2147483648" into 2147483648 (|v| < 2^53) and the backend answers 500.
    let sb = sandbox();
    let adm = sb.normalize().expect("adm");
    let (mut pair, rg) = pair_for(&adm, |b| b.parses_int32 = true);
    let e = run(&adm, &mut pair, &rg, &response_policy(), 10).expect_err("must fail");
    let f = failure_of(e);
    assert_eq!(f.invariant, "I-14");
    assert!(f.detail.contains("(b)") && f.detail.contains("500"), "{}", f.detail);
    let ce = f.counterexample.expect("counterexample");
    assert!(String::from_utf8_lossy(&ce.input).contains("\"count\""), "{}", String::from_utf8_lossy(&ce.input));
    assert!(ce.input.len() < 70, "shrunk to {} bytes", ce.input.len());
    assert!(f.seed.is_some());
}

#[test]
fn a_backend_whose_graft_side_answers_differently_fails_check_a() {
    let sb = sandbox();
    let adm = sb.normalize().expect("adm");
    let (mut pair, rg) = pair_for(&adm, |_| {});
    pair.graft_instance.max_body = 10; // the second instance disagrees with the first
    let f = failure_of(run(&adm, &mut pair, &rg, &response_policy(), 10).expect_err("must fail"));
    assert_eq!(f.invariant, "I-14");
    assert!(f.detail.contains("(a)"), "{}", f.detail);
}

#[test]
fn response_normalization_removes_volatile_fields_and_records_its_hash() {
    let sb = sandbox();
    let adm = sb.normalize().expect("adm");
    let p = response_policy();
    let a = br#"{"id":"direct-1","created_at":"2026-12-03T00:00:01Z","name":"x","limit":3}"#;
    let b = br#"{"limit":3,"name":"x","created_at":"2026-12-03T00:09:09Z","id":"graft-7"}"#;
    assert_eq!(normalize_response(a, &p, &adm.schema), normalize_response(b, &p, &adm.schema));
    // A field that is not listed stays, and a real difference is still a difference.
    let c = br#"{"id":"x","name":"y","limit":3}"#;
    assert_ne!(normalize_response(a, &p, &adm.schema), normalize_response(c, &p, &adm.schema));
    // Without the policy and without spec derivation the same pair no longer matches.
    let none = ResponsePolicy::parse("version = 1\nderive_from_spec = false\n").expect("policy");
    assert_ne!(normalize_response(a, &none, &adm.schema), normalize_response(b, &none, &adm.schema));
    // Derived from the spec: readOnly `id` and date-time `created_at` are volatile even if unlisted.
    let derived = ResponsePolicy::parse("version = 1\nderive_from_spec = true\n").expect("policy");
    assert_eq!(normalize_response(a, &derived, &adm.schema), normalize_response(b, &derived, &adm.schema));
    // Non-JSON bodies are compared as bytes.
    assert_eq!(normalize_response(b"plain", &p, &adm.schema), b"plain".to_vec());
    assert_ne!(p.sha256, none.sha256);
}

#[test]
fn without_response_normalization_check_a_fails_on_volatile_fields() {
    let sb = sandbox();
    let adm = sb.normalize().expect("adm");
    let (mut pair, rg) = pair_for(&adm, |_| {});
    let none = ResponsePolicy::parse("version = 1\nderive_from_spec = false\n").expect("policy");
    let f = failure_of(run(&adm, &mut pair, &rg, &none, 10).expect_err("volatile ids differ between instances"));
    assert!(f.detail.contains("(a)") && f.detail.contains("differ"), "{}", f.detail);
}

#[test]
fn setup_must_be_tmpfs_logs_off_and_the_same_snapshot() {
    let good = BackendSetup {
        tmpfs: true,
        access_logs_off: true,
        snapshot_digest_direct: "s".into(),
        snapshot_digest_via_graft: "s".into(),
        image_digest: format!("sha256:{}", "ab".repeat(32)),
        commit: "c".into(),
        label: "our-test-backend",
        reset_per_case: false,
    };
    assert!(check_setup(&good).is_ok());
    for (label, bad, needle) in [
        ("tmpfs", BackendSetup { tmpfs: false, ..good.clone() }, "tmpfs"),
        ("access logs", BackendSetup { access_logs_off: false, ..good.clone() }, "access logs"),
        ("snapshot", BackendSetup { snapshot_digest_via_graft: "t".into(), ..good.clone() }, "snapshot"),
        ("empty snapshot", BackendSetup { snapshot_digest_direct: String::new(), snapshot_digest_via_graft: String::new(), ..good.clone() }, "snapshot"),
        ("digest", BackendSetup { image_digest: "latest".into(), ..good.clone() }, "digest"),
    ] {
        let e = check_setup(&bad).expect_err(label);
        assert_eq!(e.code(), "BACKEND_SETUP");
        assert!(e.to_string().contains(needle), "{label}: {e}");
    }
    let sb = sandbox();
    let adm = sb.normalize().expect("adm");
    let (mut pair, rg) = pair_for(&adm, |_| {});
    pair.setup.access_logs_off = false;
    assert_eq!(run(&adm, &mut pair, &rg, &response_policy(), 10).expect_err("setup").code(), "BACKEND_SETUP");
}

#[test]
fn the_failure_set_depends_on_the_tier() {
    let r = |status: u16, up: bool| BackendResponse { status, body: Vec::new(), upstream_failure: up };
    for s in [400, 422] {
        assert!(in_failure_set(Tier::Normalize, &r(s, false)));
    }
    for s in [200, 201, 401, 403, 404, 409, 500] {
        assert!(!in_failure_set(Tier::Normalize, &r(s, false)), "{s}");
    }
    for s in [500, 502, 503] {
        assert!(in_failure_set(Tier::Block, &r(s, false)));
    }
    assert!(in_failure_set(Tier::Block, &r(200, true)), "an upstream timeout or reset is a Block failure");
    assert!(!in_failure_set(Tier::Block, &r(400, false)));
}

#[test]
fn block_triggers_that_the_backend_rejects_pass_check_c() {
    let sb = sandbox();
    for adm in [
        sb.block_a1("invalid_utf8").expect("a"),
        sb.block_a1("json_syntax_error").expect("b"),
        sb.block_a2("string_contains_nul", None, Some("/name")).expect("c"),
        sb.block_a2("body_exceeds", Some(300), None).expect("d"),
        sb.block_a2("unsupported_content_encoding", None, None).expect("e"),
        sb.block_a2("json_depth_exceeds", Some(8), None).expect("f"),
    ] {
        let kind = rig(&adm).spec.trigger.expect("t").kind;
        let (mut pair, rg) = pair_for(&adm, |b| b.max_body = 300);
        let rep = run(&adm, &mut pair, &rg, &response_policy(), 10).unwrap_or_else(|e| panic!("{kind}: {e}"));
        assert!(rep.triggers_rejected >= 1, "{kind}: {}", rep.triggers_rejected);
    }
}

#[test]
fn a_block_trigger_the_backend_accepts_is_invalid_for_that_backend() {
    let sb = sandbox();
    // The backend takes NUL in strings, so string_contains_nul would tighten what it accepts.
    let adm = sb.block_a2("string_contains_nul", None, Some("/name")).expect("adm");
    let (mut pair, rg) = pair_for(&adm, |b| b.accepts_nul = true);
    let f = failure_of(run(&adm, &mut pair, &rg, &response_policy(), 10).expect_err("(c) must fail"));
    assert_eq!(f.invariant, "I-14");
    assert!(f.detail.contains("(c)") && f.detail.contains("invalid for this backend"), "{}", f.detail);
    assert!(f.counterexample.is_some());

    // A body limit below what the backend takes is the same finding.
    let adm = sb.block_a2("body_exceeds", Some(300), None).expect("adm");
    let (mut pair, rg) = pair_for(&adm, |b| b.max_body = 1 << 20);
    let f = failure_of(run(&adm, &mut pair, &rg, &response_policy(), 10).expect_err("(c) must fail"));
    assert!(f.detail.contains("(c)"), "{}", f.detail);
}

#[test]
fn the_model_backend_behaves_like_a_spec_following_api() {
    let sb = sandbox();
    let adm = sb.normalize().expect("adm");
    let mut be = ModelBackend::new(adm.schema.clone(), "b");
    let post = |be: &mut ModelBackend, body: &[u8]| {
        be.handle(&wg_verifier::backend::BackendRequest { method: "POST".into(), path: "/api/v1/items".into(), content_type: Some("application/json".into()), headers: vec![], body: body.to_vec() })
    };
    assert_eq!(post(&mut be, br#"{"name":"a","limit":5}"#).status, 201);
    assert_eq!(post(&mut be, br#"{"name":"a","limit":"5"}"#).status, 422, "a string where an integer is declared");
    assert_eq!(post(&mut be, br#"{"name":"a","limit":500}"#).status, 422);
    assert_eq!(post(&mut be, b"{").status, 400);
    let ok: serde_json::Value = serde_json::from_slice(&post(&mut be, br#"{"name":"a","limit":5}"#).body).expect("json");
    assert_eq!(ok["id"], json!("b-2"));
}
