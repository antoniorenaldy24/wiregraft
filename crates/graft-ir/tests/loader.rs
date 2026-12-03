//! Strict loader: limits, duplicate keys, unknown fields, version, field bounds (REQ-IR-01, REQ-C-03).
mod common;

use common::*;
use graft_ir::{load, parse_strict, MAX_IR_BYTES};
use proptest::prelude::*;
use serde_json::{json, Value};

fn base() -> Value {
    json!({
        "ir_version": "wiregraft.ir.v2", "graft_id": "graft-20261202-001",
        "route_scope": {"method": "POST", "path": "/api/v1/items"},
        "openapi_spec_sha256": "a".repeat(64), "media_types": ["application/json"],
        "action": "NORMALIZE",
        "transforms": [{"op": "int_from_lexical", "json_pointer": "/limit"}],
        "policy": {"overflow": "PASSTHROUGH", "content_encoding": "PASSTHROUGH",
                   "signed_requests": "PASSTHROUGH", "max_spans": 16, "ttl_seconds": 86400}
    })
}

fn block_a2() -> Value {
    let mut v = base();
    v["action"] = json!("BLOCK");
    v["transforms"] = json!([]);
    v["trigger"] = json!({"group": "A2_CONTRACT", "kind": "body_exceeds", "limit": 1024});
    v["schema_amendment"] = json!({"description": "d", "rule": "r", "rejected_examples": ["x"], "signer": "s", "sig": "AAAA"});
    v
}

fn code_of(v: &Value) -> &'static str {
    match load(v.to_string().as_bytes()) {
        Ok(_) => "OK",
        Err(e) => e.code(),
    }
}

fn with(f: impl FnOnce(&mut Value)) -> Value {
    let mut v = base();
    f(&mut v);
    v
}

#[test]
fn loads_the_design_example_and_block_a2() {
    assert_eq!(code_of(&base()), "OK");
    assert_eq!(code_of(&block_a2()), "OK");
}

#[test]
fn rejects_every_missing_required_field() {
    for key in ["ir_version", "graft_id", "route_scope", "openapi_spec_sha256", "media_types", "action", "transforms", "policy"] {
        let mut v = base();
        v.as_object_mut().unwrap().remove(key);
        assert_eq!(code_of(&v), "IR_SCHEMA", "missing {key}");
    }
}

#[test]
fn unknown_fields_are_rejected_at_every_level() {
    assert_eq!(code_of(&with(|v| v["x"] = json!(1))), "IR_SCHEMA");
    assert_eq!(code_of(&with(|v| v["policy"]["x"] = json!(1))), "IR_SCHEMA");
    assert_eq!(code_of(&with(|v| v["route_scope"]["x"] = json!(1))), "IR_SCHEMA");
    assert_eq!(code_of(&with(|v| v["transforms"][0]["x"] = json!(1))), "IR_SCHEMA");
    let mut b = block_a2();
    b["trigger"]["x"] = json!(1);
    assert_eq!(code_of(&b), "IR_SCHEMA");
    let mut b = block_a2();
    b["schema_amendment"]["x"] = json!(1);
    assert_eq!(code_of(&b), "IR_SCHEMA");
}

#[test]
fn only_ir_version_v2_is_accepted() {
    for bad in ["wiregraft.ir.v1", "wiregraft.ir.v3", "", "WIREGRAFT.IR.V2"] {
        assert_eq!(code_of(&with(|v| v["ir_version"] = json!(bad))), "IR_VERSION", "{bad:?}");
    }
    assert_eq!(code_of(&with(|v| v["ir_version"] = json!(2))), "IR_SCHEMA");
}

#[test]
fn duplicate_keys_are_rejected_at_any_level() {
    let text = r#"{"ir_version":"wiregraft.ir.v2","ir_version":"wiregraft.ir.v2"}"#;
    assert_eq!(load(text.as_bytes()).unwrap_err().code(), "IR_DUPLICATE_KEY");
    let mut nested = base().to_string();
    nested = nested.replace(r#""method":"POST""#, r#""method":"POST","method":"GET""#);
    assert_eq!(load(nested.as_bytes()).unwrap_err().code(), "IR_DUPLICATE_KEY");
    let in_array = base().to_string().replace(r#""op":"int_from_lexical""#, r#""op":"int_from_lexical","op":"int_from_lexical""#);
    assert_eq!(load(in_array.as_bytes()).unwrap_err().code(), "IR_DUPLICATE_KEY");
}

#[test]
fn size_limit_is_exactly_16_kib() {
    let compact = base().to_string();
    let pad = |n: usize| format!("{}{}", compact, " ".repeat(n));
    let exact = pad(MAX_IR_BYTES - compact.len());
    assert_eq!(exact.len(), MAX_IR_BYTES);
    assert!(load(exact.as_bytes()).is_ok());
    let over = pad(MAX_IR_BYTES - compact.len() + 1);
    assert_eq!(load(over.as_bytes()).unwrap_err().code(), "IR_TOO_LARGE");
}

#[test]
fn depth_limit_is_16() {
    let nest = |d: usize| format!(r#"{{"x":{}1{}}}"#, "[".repeat(d), "]".repeat(d));
    // root object is depth 1, so 15 nested arrays reach depth 16
    assert!(parse_strict(nest(15).as_bytes()).is_ok());
    assert_eq!(parse_strict(nest(16).as_bytes()).unwrap_err().code(), "IR_TOO_LARGE");
    assert_eq!(load(nest(15).as_bytes()).unwrap_err().code(), "IR_SCHEMA");
    assert_eq!(load(nest(16).as_bytes()).unwrap_err().code(), "IR_TOO_LARGE");
}

#[test]
fn field_bounds() {
    let cases: Vec<(&str, Value, &str)> = vec![
        ("max_spans 0", with(|v| v["policy"]["max_spans"] = json!(0)), "IR_SCHEMA"),
        ("max_spans 65", with(|v| v["policy"]["max_spans"] = json!(65)), "IR_SCHEMA"),
        ("max_spans 64", with(|v| v["policy"]["max_spans"] = json!(64)), "OK"),
        ("ttl 59", with(|v| v["policy"]["ttl_seconds"] = json!(59)), "IR_SCHEMA"),
        ("ttl 60", with(|v| v["policy"]["ttl_seconds"] = json!(60)), "OK"),
        ("ttl 86401", with(|v| v["policy"]["ttl_seconds"] = json!(86401)), "IR_SCHEMA"),
        ("5 transforms", with(|v| v["transforms"] = json!([
            {"op":"int_from_lexical","json_pointer":"/a"},{"op":"int_from_lexical","json_pointer":"/b"},
            {"op":"int_from_lexical","json_pointer":"/c"},{"op":"int_from_lexical","json_pointer":"/d"},
            {"op":"int_from_lexical","json_pointer":"/e"}])), "IR_SCHEMA"),
        ("4 transforms", with(|v| v["transforms"] = json!([
            {"op":"int_from_lexical","json_pointer":"/a"},{"op":"int_from_lexical","json_pointer":"/b"},
            {"op":"int_from_lexical","json_pointer":"/c"},{"op":"int_from_lexical","json_pointer":"/d"}])), "OK"),
        ("0 transforms for NORMALIZE", with(|v| v["transforms"] = json!([])), "IR_SCHEMA"),
        ("pointer depth 9", with(|v| v["transforms"][0]["json_pointer"] = json!("/a/b/c/d/e/f/g/h/i")), "IR_SCHEMA"),
        ("pointer depth 8", with(|v| v["transforms"][0]["json_pointer"] = json!("/a/b/c/d/e/f/g/h")), "OK"),
        ("pointer empty token", with(|v| v["transforms"][0]["json_pointer"] = json!("/a//b")), "IR_SCHEMA"),
        ("pointer bad escape", with(|v| v["transforms"][0]["json_pointer"] = json!("/a~2")), "IR_SCHEMA"),
        ("pointer root", with(|v| v["transforms"][0]["json_pointer"] = json!("")), "IR_SCHEMA"),
        ("unknown op", with(|v| v["transforms"][0]["op"] = json!("trim")), "IR_SCHEMA"),
        ("0 media types", with(|v| v["media_types"] = json!([])), "IR_SCHEMA"),
        ("5 media types", with(|v| v["media_types"] = json!(["a/a","a/b","a/c","a/d","a/e"])), "IR_SCHEMA"),
        ("duplicate media types", with(|v| v["media_types"] = json!(["a/a", "a/a"])), "IR_SCHEMA"),
        ("uppercase media type", with(|v| v["media_types"] = json!(["Application/JSON"])), "IR_SCHEMA"),
        ("path with query", with(|v| v["route_scope"]["path"] = json!("/a?b=1")), "IR_SCHEMA"),
        ("path with fragment", with(|v| v["route_scope"]["path"] = json!("/a#b")), "IR_SCHEMA"),
        ("path with wildcard", with(|v| v["route_scope"]["path"] = json!("/a/*")), "IR_SCHEMA"),
        ("relative path", with(|v| v["route_scope"]["path"] = json!("a")), "IR_SCHEMA"),
        ("path 256 chars", with(|v| v["route_scope"]["path"] = json!(format!("/{}", "a".repeat(255)))), "OK"),
        ("path 257 chars", with(|v| v["route_scope"]["path"] = json!(format!("/{}", "a".repeat(256)))), "IR_SCHEMA"),
        ("method OPTIONS", with(|v| v["route_scope"]["method"] = json!("OPTIONS")), "IR_SCHEMA"),
        ("method lowercase", with(|v| v["route_scope"]["method"] = json!("post")), "IR_SCHEMA"),
        ("sha uppercase", with(|v| v["openapi_spec_sha256"] = json!("A".repeat(64))), "IR_SCHEMA"),
        ("sha 63", with(|v| v["openapi_spec_sha256"] = json!("a".repeat(63))), "IR_SCHEMA"),
        ("sha empty-input digest", with(|v| v["openapi_spec_sha256"] = json!(graft_ir::EMPTY_SHA256_HEX)), "IR_SCHEMA"),
        ("graft_id short seq", with(|v| v["graft_id"] = json!("graft-20261202-01")), "IR_SCHEMA"),
        ("graft_id letters", with(|v| v["graft_id"] = json!("graft-2026120a-001")), "IR_SCHEMA"),
        ("graft_id suffix", with(|v| v["graft_id"] = json!("graft-20261202-001x")), "IR_SCHEMA"),
        ("content_encoding other", with(|v| v["policy"]["content_encoding"] = json!("REJECT")), "IR_SCHEMA"),
        ("signed_requests other", with(|v| v["policy"]["signed_requests"] = json!("REJECT")), "IR_SCHEMA"),
        ("float max_spans", with(|v| v["policy"]["max_spans"] = json!(2.5)), "IR_SCHEMA"),
        ("string max_spans", with(|v| v["policy"]["max_spans"] = json!("16")), "IR_SCHEMA"),
        ("null action", with(|v| v["action"] = json!(null)), "IR_SCHEMA"),
        ("action REFUSE", with(|v| v["action"] = json!("REFUSE")), "IR_SCHEMA"),
    ];
    for (label, value, expected) in cases {
        assert_eq!(code_of(&value), expected, "{label}");
    }
}

#[test]
fn cross_field_constraints() {
    // NORMALIZE
    assert_eq!(code_of(&with(|v| v["policy"]["overflow"] = json!("REJECT_503"))), "IR_SCHEMA");
    assert_eq!(code_of(&with(|v| v["trigger"] = json!({"group": "A1_SYNTAX", "kind": "invalid_utf8"}))), "IR_SCHEMA");
    assert_eq!(code_of(&with(|v| v["schema_amendment"] = block_a2()["schema_amendment"].clone())), "IR_SCHEMA");
    // BLOCK
    let mut b = block_a2();
    b["transforms"] = json!([{"op": "int_from_lexical", "json_pointer": "/a"}]);
    assert_eq!(code_of(&b), "IR_SCHEMA");
    let mut b = block_a2();
    b.as_object_mut().unwrap().remove("trigger");
    assert_eq!(code_of(&b), "IR_SCHEMA");
    let mut b = block_a2();
    b.as_object_mut().unwrap().remove("schema_amendment");
    assert_eq!(code_of(&b), "IR_SCHEMA");
    let mut b = block_a2();
    b["policy"]["overflow"] = json!("REJECT_503");
    assert_eq!(code_of(&b), "OK");
    // trigger group/kind coupling and required members
    for (group, kind, extra, expected) in [
        ("A1_SYNTAX", "body_exceeds", json!({"limit": 5}), "IR_SCHEMA"),
        ("A2_CONTRACT", "invalid_utf8", json!({}), "IR_SCHEMA"),
        ("A2_CONTRACT", "string_contains_nul", json!({}), "IR_SCHEMA"),
        ("A2_CONTRACT", "string_contains_nul", json!({"json_pointer": "/a"}), "OK"),
        ("A2_CONTRACT", "json_depth_exceeds", json!({}), "IR_SCHEMA"),
        ("A2_CONTRACT", "body_exceeds", json!({"limit": 0}), "IR_SCHEMA"),
        ("A2_CONTRACT", "body_exceeds", json!({"limit": 16777216}), "OK"),
        ("A2_CONTRACT", "body_exceeds", json!({"limit": 16777217}), "IR_SCHEMA"),
        ("A2_CONTRACT", "unsupported_content_encoding", json!({}), "OK"),
    ] {
        let mut b = block_a2();
        let mut t = json!({"group": group, "kind": kind});
        for (k, val) in extra.as_object().unwrap() {
            t[k] = val.clone();
        }
        b["trigger"] = t;
        assert_eq!(code_of(&b), expected, "{group} {kind} {extra}");
    }
    // amendment bounds
    for (label, edit, expected) in [
        ("empty description", json!({"description": ""}), "IR_SCHEMA"),
        ("501-char rule", json!({"rule": "r".repeat(501)}), "IR_SCHEMA"),
        ("500-char rule", json!({"rule": "r".repeat(500)}), "OK"),
        ("no examples", json!({"rejected_examples": []}), "IR_SCHEMA"),
        ("17 examples", json!({"rejected_examples": vec!["x"; 17]}), "IR_SCHEMA"),
        ("2049-char example", json!({"rejected_examples": ["e".repeat(2049)]}), "IR_SCHEMA"),
        ("empty signer", json!({"signer": ""}), "IR_SCHEMA"),
    ] {
        let mut b = block_a2();
        for (k, val) in edit.as_object().unwrap() {
            b["schema_amendment"][k] = val.clone();
        }
        assert_eq!(code_of(&b), expected, "{label}");
    }
}

#[test]
fn non_json_inputs_are_syntax_errors() {
    for bad in [&b""[..], b"{", b"[]x", b"\xff\xfe", b"{'a':1}", b"null null"] {
        assert_eq!(load(bad).unwrap_err().code(), "IR_SYNTAX", "{:?}", String::from_utf8_lossy(bad));
    }
    // valid JSON of the wrong shape is a schema error, not a panic
    for other in ["null", "1", "\"x\"", "[]", "{}"] {
        assert_eq!(load(other.as_bytes()).unwrap_err().code(), "IR_SCHEMA", "{other}");
    }
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(400))]

    #[test]
    fn generated_irs_load(v in valid_value()) {
        prop_assert!(load(v.to_string().as_bytes()).is_ok());
    }

    /// The loader accepts exactly what the canonical schema accepts (floats aside:
    /// typed integers are stricter than JSON Schema's `integer`).
    #[test]
    fn loader_agrees_with_the_canonical_schema(
        v in valid_value(),
        pick in any::<usize>(),
        op in op_s(),
    ) {
        let m = mutate(&v, pick, &op);
        let loaded = load(m.to_string().as_bytes());
        let schema_ok = schema_says_valid(&m);
        if loaded.is_ok() {
            prop_assert!(schema_ok, "loader accepted what the schema rejects: {}", m);
        }
        if schema_ok && !contains_float(&m) {
            prop_assert!(loaded.is_ok(), "loader rejected what the schema accepts: {} -> {:?}", m, loaded.err());
        }
    }

    #[test]
    fn rejections_always_carry_a_code(bytes in prop::collection::vec(any::<u8>(), 0..2048)) {
        if let Err(e) = load(&bytes) {
            prop_assert!(e.code().starts_with("IR_"));
        }
    }
}
