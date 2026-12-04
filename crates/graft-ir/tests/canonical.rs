//! Canonicalization round trip, JCS hash vectors, empty-hash rejection (REQ-IR-02).
mod common;

use common::*;
use graft_ir::{
    canonicalize, load, reject_empty_digest, renewal_key, semantic_ir, semantic_ir_jcs, semantic_ir_sha256,
    sha256_hex, to_canonical_json, to_jcs, IrError, EMPTY_SHA256_HEX,
};
use proptest::prelude::*;
use serde_json::{json, Value};

const DEMO: &str = include_str!("../../../ops/.kiro/specs/grafts/demo-normalize.json");

/// Computed independently with Python `json.dumps(sort_keys=True, separators=(",", ":"))`.
/// `openapi_spec_sha256` is the SHA-256 of `ops/openapi/sandbox-items.json`.
const DEMO_SEMANTIC_JCS: &str = r#"{"action":"NORMALIZE","ir_version":"wiregraft.ir.v2","media_types":["application/json"],"openapi_spec_sha256":"28aa11e1383dbfcafdf2230142fbe8406ac02ef1c61ad84189872107d8eb7e24","policy":{"content_encoding":"PASSTHROUGH","max_spans":16,"overflow":"PASSTHROUGH","signed_requests":"PASSTHROUGH","ttl_seconds":86400},"route_scope":{"method":"POST","path":"/api/v1/items"},"transforms":[{"json_pointer":"/limit","op":"int_from_lexical"}]}"#;
const DEMO_SEMANTIC_SHA256: &str = "ab7705c847c29d3663267b6f06b85d89251211630d0d7da74f212cf57af18a9f";
const DEMO_SPEC_SHA256: &str = "28aa11e1383dbfcafdf2230142fbe8406ac02ef1c61ad84189872107d8eb7e24";

#[test]
fn demo_vector_matches_independent_computation() {
    let ir = load(DEMO.as_bytes()).unwrap();
    assert_eq!(String::from_utf8(semantic_ir_jcs(&ir).unwrap()).unwrap(), DEMO_SEMANTIC_JCS);
    assert_eq!(semantic_ir_sha256(&ir).unwrap(), DEMO_SEMANTIC_SHA256);
    // the full canonical form keeps graft_id, sorted between "action" and "ir_version"
    let full = String::from_utf8(to_canonical_json(&ir).unwrap()).unwrap();
    assert!(full.starts_with(r#"{"action":"NORMALIZE","graft_id":"graft-20261202-001","ir_version""#));
}

#[test]
fn semantic_ir_has_no_graft_id() {
    let ir = load(DEMO.as_bytes()).unwrap();
    let v = semantic_ir(&ir).unwrap();
    assert!(v.get("graft_id").is_none());
    assert_eq!(v.as_object().unwrap().len(), 7);
}

#[test]
fn graft_id_does_not_change_the_hash_but_everything_else_does() {
    let a = load(DEMO.as_bytes()).unwrap();
    let b_text = DEMO.replace("graft-20261202-001", "graft-20270101-999");
    let b = load(b_text.as_bytes()).unwrap();
    assert_eq!(semantic_ir_sha256(&a).unwrap(), semantic_ir_sha256(&b).unwrap());
    for (from, to) in [
        ("\"/limit\"", "\"/limit2\""),
        ("\"POST\"", "\"PUT\""),
        ("/api/v1/items", "/api/v1/other"),
        ("86400", "86399"),
        ("\"max_spans\": 16", "\"max_spans\": 15"),
        ("application/json", "application/ld+json"),
        ("28aa11e1", "28aa11e2"),
    ] {
        let c = load(DEMO.replace(from, to).as_bytes()).unwrap();
        assert_ne!(semantic_ir_sha256(&a).unwrap(), semantic_ir_sha256(&c).unwrap(), "{from} -> {to}");
    }
}

#[test]
fn renewal_key_is_semantic_hash_plus_route_scope() {
    let a = renewal_key(&load(DEMO.as_bytes()).unwrap()).unwrap();
    let b = renewal_key(&load(DEMO.replace("graft-20261202-001", "graft-20261203-002").as_bytes()).unwrap()).unwrap();
    assert_eq!(a, b);
    assert_eq!((a.method.as_str(), a.path.as_str()), ("POST", "/api/v1/items"));
}

#[test]
fn empty_input_hash_is_rejected_everywhere() {
    assert_eq!(sha256_hex(b""), Err(IrError::EmptyHash));
    assert_eq!(reject_empty_digest(EMPTY_SHA256_HEX), Err(IrError::EmptyHash));
    assert!(DEMO.contains(DEMO_SPEC_SHA256));
    assert!(load(DEMO.replace(DEMO_SPEC_SHA256, EMPTY_SHA256_HEX).as_bytes()).is_err());
}

#[test]
fn jcs_rfc8785_examples() {
    // RFC 8785 section 3.2.2 style: member sorting, escapes, numbers
    let v: Value = serde_json::from_str(r#"{"numbers":[333333333, 1e2, 4.0, 0],"string":"\u20ac$\u000F\u000aA'\u0042\u0022\u005c\\\"\/","literals":[null,true,false]}"#).unwrap();
    assert_eq!(
        String::from_utf8(to_jcs(&v).unwrap()).unwrap(),
        "{\"literals\":[null,true,false],\"numbers\":[333333333,100,4,0],\"string\":\"\u{20ac}$\\u000f\\nA'B\\\"\\\\\\\\\\\"/\"}"
    );
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(300))]

    /// canonicalize is idempotent, ignores key order and whitespace, and load(canon(x)) == x.
    #[test]
    fn round_trip(v in valid_value(), ws in prop::sample::select(vec!["", " ", "\n  ", "\t"])) {
        let compact = v.to_string();
        let scrambled = render_reversed(&v, ws);
        let c1 = canonicalize(compact.as_bytes()).unwrap();
        let c2 = canonicalize(scrambled.as_bytes()).unwrap();
        prop_assert_eq!(&c1, &c2);
        prop_assert_eq!(canonicalize(&c1).unwrap(), c1.clone());
        let ir = load(&c1).unwrap();
        prop_assert_eq!(serde_json::to_value(&ir).unwrap(), v.clone());
        prop_assert_eq!(to_canonical_json(&ir).unwrap(), c1.clone());
        // the canonical bytes are exactly the JCS of the parsed document
        let reparsed: Value = serde_json::from_slice(&c1).unwrap();
        prop_assert_eq!(to_jcs(&reparsed).unwrap(), c1);
    }

    /// Hash equality is exactly semantic equality (graft_id excluded).
    #[test]
    fn hash_is_equal_iff_semantics_are_equal(v in valid_value(), pick in any::<usize>(), op in op_s()) {
        let m = mutate(&v, pick, &op);
        if let (Ok(a), Ok(b)) = (load(v.to_string().as_bytes()), load(m.to_string().as_bytes())) {
            let same_hash = semantic_ir_sha256(&a).unwrap() == semantic_ir_sha256(&b).unwrap();
            let same_semantics = semantic_ir(&a).unwrap() == semantic_ir(&b).unwrap();
            prop_assert_eq!(same_hash, same_semantics);
        }
    }

    #[test]
    fn graft_id_never_affects_the_hash(v in valid_value(), n in 0u32..100_000_000, k in 0u32..1000) {
        let mut w = v.clone();
        w["graft_id"] = json!(format!("graft-{n:08}-{k:03}"));
        let a = load(v.to_string().as_bytes()).unwrap();
        let b = load(w.to_string().as_bytes()).unwrap();
        prop_assert_eq!(semantic_ir_sha256(&a).unwrap(), semantic_ir_sha256(&b).unwrap());
    }
}
