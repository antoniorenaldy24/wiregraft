//! Task 2 (request intake, tier recompute, interpreter certificate check) and interpreter certification.

mod common;

use common::*;
use graft_ir::Tier;
use proptest::prelude::*;
use serde_json::{json, Value};
use wg_verifier::dsse;
use wg_verifier::error::VerifyError;
use wg_verifier::fixtures::{self, block_a1_semantic_ir, normalize_semantic_ir, Sandbox};
use wg_verifier::interp::{certify_interpreter, InterpreterPolicy, InterpreterRegistry};
use wg_verifier::intake::{admit, ApiIdentity, IntakeEnv};
use wg_verifier::policy::Revocations;

fn test_key() -> ed25519_dalek::SigningKey {
    ed25519_dalek::SigningKey::from_bytes(&[7u8; 32])
}

fn admit_raw(sb: &Sandbox, raw: &[u8]) -> Result<wg_verifier::intake::Admitted, VerifyError> {
    admit(
        raw,
        &ApiIdentity::from_api("d1-user-1").expect("identity"),
        &IntakeEnv { spec: &sb.spec, approvers: &sb.approvers, interpreters: &sb.interpreters, revocations: &sb.revocations, pinned_module_sha256: None },
    )
}

fn code<T: std::fmt::Debug>(r: Result<T, VerifyError>) -> &'static str {
    r.expect_err("expected an error").code()
}

fn base_request(_sb: &Sandbox) -> Value {
    serde_json::from_slice(&fixtures::request_bytes("graft-20261203-001", &normalize_semantic_ir(&["/limit"]), Some("NORMALIZE")).expect("bytes")).expect("json")
}

#[test]
fn admits_normalize_and_block_grafts() {
    let sb = sandbox();
    let n = sb.normalize().expect("normalize");
    assert_eq!(n.tier, Tier::Normalize);
    assert_eq!(n.requested_by, "d1-user-1");
    assert_eq!(n.interpreter.module_name, "wg-normalize");
    assert_eq!(n.semantic_ir_sha256.len(), 64);
    let a1 = sb.block_a1("json_syntax_error").expect("a1");
    assert_eq!((a1.tier, a1.interpreter.module_name.as_str()), (Tier::Block, "wg-block"));
    let a2 = sb.block_a2("json_depth_exceeds", Some(8), None).expect("a2 with a keyed amendment");
    assert_eq!(a2.tier, Tier::Block);
}

#[test]
fn an_amendment_from_an_unknown_signer_is_refused() {
    let sb = sandbox();
    let other = ed25519_dalek::SigningKey::from_bytes(&[3u8; 32]);
    let ir = fixtures::block_a2_semantic_ir("json_depth_exceeds", Some(8), None, "approver-unknown", &other).expect("ir");
    assert_eq!(code(sb.admit("graft-20261203-004", &ir, Some("BLOCK"))), "TIER_REFUSED");
}

#[test]
fn requested_by_is_taken_only_from_the_api_identity() {
    let sb = sandbox();
    let mut r = base_request(&sb);
    r["requested_by"] = json!("someone-else");
    assert_eq!(code(admit_raw(&sb, &serde_json::to_vec(&r).expect("bytes"))), "BAD_REQUEST");
    assert!(ApiIdentity::from_api("").is_err());
    assert!(ApiIdentity::from_api("a\nb").is_err());
    let ok = sb.normalize().expect("ok");
    assert_eq!(ok.requested_by, "d1-user-1");
}

#[test]
fn rejects_non_canonical_and_malformed_ir_text() {
    let sb = sandbox();
    let ir = normalize_semantic_ir(&["/limit"]);
    let pretty = serde_json::to_string_pretty(&ir).expect("pretty");
    let mut r = base_request(&sb);
    r["semantic_ir"] = json!(pretty);
    assert_eq!(code(admit_raw(&sb, &serde_json::to_vec(&r).expect("bytes"))), "IR_NOT_CANONICAL");

    // Duplicate keys can only be seen on the raw text.
    let canon = String::from_utf8(graft_ir::to_jcs(&ir).expect("jcs")).expect("utf8");
    r["semantic_ir"] = json!(canon.replacen("\"action\":\"NORMALIZE\"", "\"action\":\"NORMALIZE\",\"action\":\"BLOCK\"", 1));
    assert_eq!(code(admit_raw(&sb, &serde_json::to_vec(&r).expect("bytes"))), "IR_INVALID");

    // graft_id inside semantic_ir is excluded by definition.
    let mut with_id = ir.clone();
    with_id["graft_id"] = json!("graft-20261203-001");
    r["semantic_ir"] = json!(String::from_utf8(graft_ir::to_jcs(&with_id).expect("jcs")).expect("utf8"));
    assert_eq!(code(admit_raw(&sb, &serde_json::to_vec(&r).expect("bytes"))), "IR_INVALID");

    // Unknown IR field (deny_unknown_fields) and too-large input.
    let mut extra = ir.clone();
    extra["surprise"] = json!(1);
    r["semantic_ir"] = json!(String::from_utf8(graft_ir::to_jcs(&extra).expect("jcs")).expect("utf8"));
    assert_eq!(code(admit_raw(&sb, &serde_json::to_vec(&r).expect("bytes"))), "IR_INVALID");
    assert_eq!(code(admit_raw(&sb, &vec![b' '; 70_000])), "BAD_REQUEST");
}

#[test]
fn rejects_the_empty_input_digest_and_scope_mismatches() {
    let sb = sandbox();
    let mut r = base_request(&sb);
    r["envoy_effective_config_sha256"] = json!(graft_ir::EMPTY_SHA256_HEX);
    assert_eq!(code(admit_raw(&sb, &serde_json::to_vec(&r).expect("bytes"))), "BAD_DIGEST");

    let mut r = base_request(&sb);
    r["openapi_spec_sha256"] = json!(fixtures::hex_of('1'));
    assert_eq!(code(admit_raw(&sb, &serde_json::to_vec(&r).expect("bytes"))), "SCOPE_MISMATCH");

    let mut r = base_request(&sb);
    r["route_scope"]["path"] = json!("/api/v1/other");
    assert_eq!(code(admit_raw(&sb, &serde_json::to_vec(&r).expect("bytes"))), "SCOPE_MISMATCH");

    // The spec bytes the verifier holds must hash to the IR's openapi_spec_sha256.
    let other = Sandbox { spec: b"{\"openapi\":\"3.0.3\"}".to_vec(), ..sandbox() };
    assert_eq!(code(admit_raw(&other, &serde_json::to_vec(&base_request(&sb)).expect("bytes"))), "SCOPE_MISMATCH");

    // A media type the spec does not declare for the route.
    let mut ir = normalize_semantic_ir(&["/limit"]);
    ir["media_types"] = json!(["application/xml"]);
    assert_eq!(code(sb.admit("graft-20261203-005", &ir, None)), "SCOPE_MISMATCH");
}

#[test]
fn recomputes_the_tier_and_rejects_forged_claims() {
    let sb = sandbox();
    // I-5: a claimed tier is only compared.
    let forged = sb.admit("graft-20261203-001", &normalize_semantic_ir(&["/limit"]), Some("BLOCK"));
    assert!(matches!(forged, Err(VerifyError::TierMismatch { .. })));
    assert_eq!(code(forged), "TIER_MISMATCH");
    assert!(sb.admit("graft-20261203-001", &normalize_semantic_ir(&["/limit"]), Some("NORMALIZE")).is_ok());
    assert!(sb.admit("graft-20261203-001", &normalize_semantic_ir(&["/limit"]), None).is_ok());
    // REFUSE: a string field, a missing field, a non-integer schema type, a numeric index.
    for ptrs in [vec!["/name"], vec!["/does/not/exist"], vec!["/tags/0"], vec!["/nested"]] {
        assert_eq!(code(sb.admit("graft-20261203-001", &normalize_semantic_ir(&ptrs), None)), "TIER_REFUSED", "{ptrs:?}");
    }
    // REFUSE even when the caller claims NORMALIZE.
    assert_eq!(code(sb.admit("graft-20261203-001", &normalize_semantic_ir(&["/name"]), Some("NORMALIZE"))), "TIER_REFUSED");
}

#[test]
fn refuses_unsupported_schema_keywords_and_lists_them() {
    let sb = sandbox();
    let cases: [(&str, Value, &str); 9] = [
        ("oneOf", json!({"oneOf": [{"type": "string"}, {"type": "integer"}]}), "type:absent"),
        ("pattern", json!({"type": "string", "pattern": "^a+$"}), "pattern"),
        ("$ref", json!({"$ref": "#/components/schemas/X"}), "$ref"),
        ("allOf", json!({"type": "object", "allOf": [{"type": "object"}]}), "allOf"),
        ("not", json!({"type": "integer", "not": {"const": 3}}), "not"),
        ("multipleOf", json!({"type": "integer", "multipleOf": 5}), "multipleOf"),
        ("uniqueItems", json!({"type": "array", "items": {"type": "string"}, "uniqueItems": true}), "uniqueItems"),
        ("format", json!({"type": "string", "format": "email"}), "format:email"),
        ("type array", json!({"type": ["string", "null"]}), "type:array"),
    ];
    for (label, schema, expect) in cases {
        let mut spec = fixtures::openapi_json();
        spec["paths"][fixtures::PATH]["post"]["requestBody"]["content"][fixtures::MEDIA]["schema"]["properties"]["name"] = schema;
        let bytes = serde_json::to_vec(&spec).expect("bytes");
        let sha = graft_ir::sha256_hex(&bytes).expect("sha");
        let mut ir = normalize_semantic_ir(&["/limit"]);
        ir["openapi_spec_sha256"] = json!(sha);
        let raw = {
            let text = String::from_utf8(graft_ir::to_jcs(&ir).expect("jcs")).expect("utf8");
            serde_json::to_vec(&json!({
                "graft_id": "graft-20261203-001", "semantic_ir": text,
                "route_scope": {"method": "POST", "path": fixtures::PATH},
                "openapi_spec_sha256": sha, "envoy_effective_config_sha256": fixtures::hex_of('e')
            }))
            .expect("raw")
        };
        let other = Sandbox { spec: bytes, ..sandbox() };
        match admit_raw(&other, &raw) {
            Err(VerifyError::UnsupportedSchemaKeyword(list)) => assert!(list.iter().any(|k| k == expect), "{label}: {list:?} lacks {expect}"),
            r => panic!("{label}: expected UNSUPPORTED_SCHEMA_KEYWORD, got {r:?}"),
        }
    }
    // All offending keywords are listed together, not just the first.
    let mut spec = fixtures::openapi_json();
    spec["paths"][fixtures::PATH]["post"]["requestBody"]["content"][fixtures::MEDIA]["schema"]["properties"]["name"] = json!({"type": "string", "pattern": "x", "minItems": 1});
    spec["paths"][fixtures::PATH]["post"]["requestBody"]["content"][fixtures::MEDIA]["schema"]["properties"]["tags"]["uniqueItems"] = json!(true);
    let err = wg_verifier::schema::RouteSchema::from_spec(&serde_json::to_vec(&spec).expect("bytes"), "POST", fixtures::PATH).expect_err("refused");
    assert_eq!(err, VerifyError::UnsupportedSchemaKeyword(vec!["minItems".into(), "pattern".into(), "uniqueItems".into()]));
    assert_eq!(err.code(), "UNSUPPORTED_SCHEMA_KEYWORD");
}

#[test]
fn x_extensions_and_annotations_are_accepted() {
    let mut spec = fixtures::openapi_json();
    let name = &mut spec["paths"][fixtures::PATH]["post"]["requestBody"]["content"][fixtures::MEDIA]["schema"]["properties"]["name"];
    name["x-internal"] = json!(true);
    name["description"] = json!("a name");
    name["example"] = json!("abc");
    assert!(wg_verifier::schema::RouteSchema::from_spec(&serde_json::to_vec(&spec).expect("bytes"), "POST", fixtures::PATH).is_ok());
}

#[test]
fn a_revoked_or_missing_interpreter_stops_intake() {
    let mut sb = sandbox();
    let module = sb.normalize().expect("ok").interpreter;
    sb.revocations = Revocations::parse(&format!("version = 1\nrevoked = [\"{}\"]", module.module_sha256)).expect("rev");
    assert_eq!(code(sb.normalize()), "INTERPRETER_REVOKED");
    // Revoking by certificate hash works too, and Block is unaffected.
    sb.revocations = Revocations::parse(&format!("version = 1\nrevoked = [\"{}\"]", module.cert_sha256)).expect("rev");
    assert_eq!(code(sb.normalize()), "INTERPRETER_REVOKED");
    assert!(sb.block_a1("invalid_utf8").is_ok());

    let mut empty = sandbox();
    empty.interpreters = InterpreterRegistry::new(empty.custody.verifying_key(), empty.custody.keyid());
    assert_eq!(code(empty.normalize()), "INTERPRETER_NOT_CERTIFIED");
}

#[test]
fn a_pinned_module_hash_must_match() {
    let sb = sandbox();
    let raw = fixtures::request_bytes("graft-20261203-001", &normalize_semantic_ir(&["/limit"]), None).expect("raw");
    let pin = "0".repeat(64);
    let env = IntakeEnv { spec: &sb.spec, approvers: &sb.approvers, interpreters: &sb.interpreters, revocations: &sb.revocations, pinned_module_sha256: Some(pin.as_str()) };
    assert_eq!(code(admit(&raw, &ApiIdentity::from_api("u").expect("id"), &env)), "INTERPRETER_NOT_CERTIFIED");
}

proptest! {
    // Intake never panics on hostile bytes, and a mutated valid request is never admitted with a different tier.
    #[test]
    fn intake_survives_arbitrary_input(bytes in proptest::collection::vec(any::<u8>(), 0..400)) {
        let sb = sandbox();
        let _ = admit_raw(&sb, &bytes);
    }

    #[test]
    fn mutating_a_valid_request_never_forges_a_tier(at in 0usize..600, byte in any::<u8>()) {
        let sb = sandbox();
        let mut raw = fixtures::request_bytes("graft-20261203-001", &normalize_semantic_ir(&["/limit"]), Some("NORMALIZE")).expect("raw");
        let idx = at % raw.len();
        if let Some(b) = raw.get_mut(idx) { *b = byte; }
        if let Ok(a) = admit_raw(&sb, &raw) {
            prop_assert_eq!(a.tier, Tier::Normalize);
        }
    }
}

// ---------------------------------------------------------------- interpreter certification

fn policy_for(imports: &[&str], min_hours: f64) -> InterpreterPolicy {
    InterpreterPolicy { import_allowlist: imports.iter().map(|s| s.to_string()).collect(), min_fuzz_cpu_hours: min_hours, seed: 5, native_cases: 60 }
}

const IMPORTS: [&str; 3] = ["proxy_get_buffer_bytes", "proxy_set_buffer_bytes", "proxy_log"];

#[test]
fn certifies_an_interpreter_and_the_payload_matches_the_schema() {
    let sb = sandbox();
    let req = fixtures::interpreter_request("wg-normalize", &IMPORTS);
    let env = certify_interpreter(&req, &policy_for(&IMPORTS, 2.0), &sb.custody).expect("certified");
    let payload: Value = serde_json::from_slice(&env.payload_bytes().expect("b64")).expect("json");
    let v = schema_validator("interpreter-cert.json", "InterpreterCert");
    assert!(v.is_valid(&payload), "{:?}", errors_of(&v, &payload));
    assert!(wg_verifier::interp::validate_interpreter_payload(&payload).is_ok());
    let props: Vec<&str> = payload["properties_passed"].as_array().expect("props").iter().filter_map(Value::as_str).collect();
    for p in ["I-4", "I-15", "I-16"] {
        assert!(props.contains(&p), "{props:?}");
    }
    // The envelope verifies under the verifier key, and only under it.
    assert!(env.verify(dsse::INTERPRETER_PAYLOAD_TYPE, sb.custody.keyid(), &sb.custody.verifying_key()).is_ok());
    let stranger = wg_verifier::custody::Custody::from_seed([1u8; 32], "x");
    assert!(env.verify(dsse::INTERPRETER_PAYLOAD_TYPE, sb.custody.keyid(), &stranger.verifying_key()).is_err());
}

#[test]
fn interpreter_certification_refuses_each_failed_check() {
    let sb = sandbox();
    let good = fixtures::interpreter_request("wg-normalize", &IMPORTS);
    let pol = policy_for(&IMPORTS, 2.0);
    let refused = |req: &wg_verifier::interp::InterpreterRequest, pol: &InterpreterPolicy| -> String {
        match certify_interpreter(req, pol, &sb.custody) {
            Err(VerifyError::InterpreterCheckFailed(m)) => m.join(" | "),
            other => panic!("expected INTERPRETER_CHECK_FAILED, got {other:?}"),
        }
    };
    // The real modules today link 23 to 29 panic-related functions: R requires zero.
    let mut r = good.clone();
    r.panic_sites = 29;
    assert!(refused(&r, &pol).contains("panic gate (R): 29"));
    let mut r = good.clone();
    r.imports.push("proxy_send_local_response".into());
    let m = refused(&r, &pol);
    assert!(m.contains("import gate") && m.contains("proxy_send_local_response"), "{m}");
    let mut r = good.clone();
    r.imports.pop();
    assert!(refused(&r, &pol).contains("missing"));
    let mut r = good.clone();
    r.restripped_sha256 = fixtures::hex_of('9');
    assert!(refused(&r, &pol).contains("strip provenance"));
    let mut r = good.clone();
    r.fuzz_cpu_hours = 0.5;
    assert!(refused(&r, &pol).contains("fuzzing"));
    let mut r = good.clone();
    r.wasm_features_valid = false;
    assert!(refused(&r, &pol).contains("wasm-tools validate"));
    let mut r = good.clone();
    r.fault_behavior_passed = false;
    assert!(refused(&r, &pol).contains("GO-12"));
    let mut r = good.clone();
    r.v8_timing.clear();
    assert!(refused(&r, &pol).contains("V8"));
    let mut r = good.clone();
    r.module_sha256 = graft_ir::EMPTY_SHA256_HEX.into();
    r.restripped_sha256 = graft_ir::EMPTY_SHA256_HEX.into();
    assert!(refused(&r, &pol).contains("empty-input"));
    // abi S: the inventory hash is required, and a non-Block module may not import local reply.
    let mut r = good.clone();
    r.abi_path = "S".into();
    assert!(refused(&r, &pol).contains("inventory"));
    r.panic_sites_inventory_sha256 = Some(fixtures::hex_of('7'));
    r.imports.push("proxy_send_local_response".into());
    assert!(refused(&r, &pol).contains("non-Block"));
    // Several failures are reported together.
    let mut r = good;
    r.panic_sites = 3;
    r.fuzz_cpu_hours = 0.0;
    assert_eq!(refused(&r, &pol).matches(" | ").count(), 1);
}

#[test]
fn registry_rejects_forged_tampered_and_non_canonical_certificates() {
    let sb = sandbox();
    let good = certify_interpreter(&fixtures::interpreter_request("wg-normalize", &IMPORTS), &policy_for(&IMPORTS, 2.0), &sb.custody).expect("cert");
    let mut reg = InterpreterRegistry::new(sb.custody.verifying_key(), sb.custody.keyid());
    assert!(reg.add(&good).is_ok());

    // Signed by another key.
    let other = wg_verifier::custody::Custody::from_seed([2u8; 32], sb.custody.keyid());
    let forged = certify_interpreter(&fixtures::interpreter_request("wg-normalize", &IMPORTS), &policy_for(&IMPORTS, 2.0), &other).expect("cert");
    assert_eq!(reg.add(&forged).expect_err("forged").code(), "CERTIFICATE_INVALID");

    // Tampered payload.
    let mut t = good.clone();
    let mut p = t.payload_bytes().expect("b64");
    if let Some(i) = p.iter().position(|&b| b == b'R') {
        p[i] = b'S';
    }
    t.payload = base64::Engine::encode(&base64::engine::general_purpose::STANDARD, &p);
    assert!(reg.add(&t).is_err());

    // Signed but not canonical (extra whitespace): rejected even with a valid signature.
    let payload: Value = serde_json::from_slice(&good.payload_bytes().expect("b64")).expect("json");
    let pretty = serde_json::to_vec_pretty(&payload).expect("pretty");
    let env = dsse::sign(dsse::INTERPRETER_PAYLOAD_TYPE, &pretty, sb.custody.keyid(), &test_key());
    assert!(reg.add(&env).expect_err("non canonical").to_string().contains("canonical"));

    // Wrong payload type.
    let env = dsse::sign(dsse::GRAFT_PAYLOAD_TYPE, &dsse::canonical_json(&payload).expect("jcs"), sb.custody.keyid(), &test_key());
    assert!(reg.add(&env).is_err());
}

#[test]
fn deprecated_certificates_are_not_selected() {
    let sb = sandbox();
    let mut payload: Value = serde_json::from_slice(
        &certify_interpreter(&fixtures::interpreter_request("wg-normalize", &IMPORTS), &policy_for(&IMPORTS, 2.0), &sb.custody).expect("cert").payload_bytes().expect("b64"),
    )
    .expect("json");
    payload["status"] = json!("deprecated");
    let env = dsse::sign(dsse::INTERPRETER_PAYLOAD_TYPE, &dsse::canonical_json(&payload).expect("jcs"), sb.custody.keyid(), &test_key());
    let mut reg = InterpreterRegistry::new(sb.custody.verifying_key(), sb.custody.keyid());
    reg.add(&env).expect("added");
    assert_eq!(reg.select("wg-normalize", None, &Revocations::default()).expect_err("deprecated").code(), "INTERPRETER_NOT_CERTIFIED");
}

#[test]
fn ir_for_block_is_in_the_sandbox_catalog() {
    // Guards the fixtures themselves: both A1 kinds admit.
    let sb = sandbox();
    for k in ["invalid_utf8", "json_syntax_error"] {
        assert!(sb.admit("graft-20261203-009", &block_a1_semantic_ir(k), None).is_ok(), "{k}");
    }
}
