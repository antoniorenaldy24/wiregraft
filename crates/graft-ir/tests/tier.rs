//! tier(): totality, soundness against the tables, REFUSE outside them (REQ-C-01, REQ-IR-04, REQ-IR-05; I-5).
mod common;

use common::*;
use graft_ir::{
    load, tier, tier_bytes, tier_value, JsonType, NoSchema, RejectAllAmendments, StaticSchema, Tier, TierContext,
    BLOCK_TABLE, NORMALIZE_TABLE,
};
use proptest::prelude::*;
use serde_json::{json, Value};

fn normalize(pointers: &[&str]) -> Value {
    let ts: Vec<Value> = pointers
        .iter()
        .map(|p| json!({"op": "int_from_lexical", "json_pointer": p}))
        .collect();
    json!({
        "ir_version": "wiregraft.ir.v2", "graft_id": "graft-20261202-001",
        "route_scope": {"method": "POST", "path": "/api/v1/items"},
        "openapi_spec_sha256": "a".repeat(64), "media_types": ["application/json"],
        "action": "NORMALIZE", "transforms": ts,
        "policy": {"overflow": "PASSTHROUGH", "content_encoding": "PASSTHROUGH",
                   "signed_requests": "PASSTHROUGH", "max_spans": 16, "ttl_seconds": 86400}
    })
}

fn block(trigger: Value, with_amendment: bool) -> Value {
    let mut v = normalize(&["/x"]);
    v["action"] = json!("BLOCK");
    v["transforms"] = json!([]);
    v["trigger"] = trigger;
    if with_amendment {
        v["schema_amendment"] = json!({"description": "no NUL bytes in names", "rule": "names must not contain U+0000",
            "rejected_examples": ["{\"name\":\"a\\u0000b\"}"], "signer": SIGNER, "sig": "AAAA"});
        v = sign(v);
    }
    v
}

fn ctx_tier(v: &Value, schema: &StaticSchema) -> Tier {
    let reg = registry();
    tier_value(v, &TierContext { schema, amendments: &reg })
}

fn int_schema(pointers: &[&str]) -> StaticSchema {
    let mut s = StaticSchema::new();
    for p in pointers {
        s.insert("POST", "/api/v1/items", p, JsonType::Integer);
    }
    s
}

#[test]
fn tables_are_closed() {
    let ops: Vec<String> = NORMALIZE_TABLE.iter().map(|e| format!("{}", e.op)).collect();
    if cfg!(feature = "bool-from-lexical") {
        assert_eq!(ops, ["int_from_lexical", "bool_from_lexical"]);
    } else {
        assert_eq!(ops, ["int_from_lexical"]);
    }
    let kinds: Vec<String> = BLOCK_TABLE.iter().map(|e| format!("{}", e.kind)).collect();
    assert_eq!(
        kinds,
        ["invalid_utf8", "json_syntax_error", "string_contains_nul", "json_depth_exceeds", "body_exceeds", "unsupported_content_encoding"]
    );
    let statuses: Vec<u16> = BLOCK_TABLE.iter().map(|e| e.status).collect();
    assert_eq!(statuses, [400, 400, 400, 400, 413, 415]);
}

#[test]
fn normalize_happy_path_and_oracle_dependence() {
    let v = normalize(&["/limit"]);
    assert_eq!(ctx_tier(&v, &int_schema(&["/limit"])), Tier::Normalize);
    // schema type must match the operator
    for ty in [JsonType::String, JsonType::Number, JsonType::Boolean, JsonType::Object, JsonType::Array, JsonType::Null] {
        let mut s = StaticSchema::new();
        s.insert("POST", "/api/v1/items", "/limit", ty);
        assert_eq!(ctx_tier(&v, &s), Tier::Refuse, "{ty:?}");
    }
    // unknown pointer, unknown route, empty oracle
    assert_eq!(ctx_tier(&v, &int_schema(&["/other"])), Tier::Refuse);
    let mut other_route = StaticSchema::new();
    other_route.insert("PUT", "/api/v1/items", "/limit", JsonType::Integer);
    assert_eq!(ctx_tier(&v, &other_route), Tier::Refuse);
    assert_eq!(tier_value(&v, &TierContext::deny_all()), Tier::Refuse);
    let reg = registry();
    assert_eq!(tier_value(&v, &TierContext { schema: &NoSchema, amendments: &reg }), Tier::Refuse);
}

#[test]
fn normalize_pointer_rules() {
    for (ptr, expected) in [
        ("/a", Tier::Normalize),
        ("/a/b/c/d/e/f/g/h", Tier::Normalize),
        ("/a~1b", Tier::Normalize),
        ("/a/0", Tier::Refuse),
        ("/items/12/limit", Tier::Refuse),
        ("/a/-", Tier::Refuse),
        ("/a/*", Tier::Refuse),
        ("/*", Tier::Refuse),
        ("/a*b", Tier::Refuse),
        ("/a/b/c/d/e/f/g/h/i", Tier::Refuse),
    ] {
        let v = normalize(&[ptr]);
        assert_eq!(ctx_tier(&v, &int_schema(&[ptr])), expected, "{ptr}");
    }
}

#[test]
fn normalize_count_and_duplicates() {
    let ok = normalize(&["/a", "/b", "/c", "/d"]);
    assert_eq!(ctx_tier(&ok, &int_schema(&["/a", "/b", "/c", "/d"])), Tier::Normalize);
    let five = normalize(&["/a", "/b", "/c", "/d", "/e"]);
    assert_eq!(ctx_tier(&five, &int_schema(&["/a", "/b", "/c", "/d", "/e"])), Tier::Refuse);
    let none = normalize(&[]);
    assert_eq!(ctx_tier(&none, &int_schema(&[])), Tier::Refuse);
    let dup = normalize(&["/a", "/a"]);
    assert_eq!(ctx_tier(&dup, &int_schema(&["/a"])), Tier::Refuse);
}

#[test]
fn normalize_policy_and_extras() {
    let s = int_schema(&["/limit"]);
    for (label, edit) in [
        ("overflow reject", ("overflow", json!("REJECT_503"))),
        ("content_encoding", ("content_encoding", json!("OTHER"))),
        ("signed_requests", ("signed_requests", json!("OTHER"))),
    ] {
        let mut v = normalize(&["/limit"]);
        v["policy"][edit.0] = edit.1;
        assert_eq!(ctx_tier(&v, &s), Tier::Refuse, "{label}");
    }
    let mut v = normalize(&["/limit"]);
    v["trigger"] = json!({"group": "A1_SYNTAX", "kind": "invalid_utf8"});
    assert_eq!(ctx_tier(&v, &s), Tier::Refuse);
    let mut v = normalize(&["/limit"]);
    v["unknown"] = json!(true);
    assert_eq!(ctx_tier(&v, &s), Tier::Refuse);
    let mut v = normalize(&["/limit"]);
    v["transforms"][0]["op"] = json!("clamp_to_range");
    assert_eq!(ctx_tier(&v, &s), Tier::Refuse);
    for op in ["trim", "lowercase", "default_inject", "clamp_to_range", "enum_case", "bool_from_lexical_x"] {
        let mut v = normalize(&["/limit"]);
        v["transforms"][0]["op"] = json!(op);
        assert_eq!(ctx_tier(&v, &s), Tier::Refuse, "{op}");
    }
}

#[cfg(not(feature = "bool-from-lexical"))]
#[test]
fn bool_from_lexical_is_refused_unless_enabled() {
    let mut v = normalize(&["/flag"]);
    v["transforms"][0]["op"] = json!("bool_from_lexical");
    let mut s = StaticSchema::new();
    s.insert("POST", "/api/v1/items", "/flag", JsonType::Boolean);
    assert_eq!(ctx_tier(&v, &s), Tier::Refuse);
}

#[cfg(feature = "bool-from-lexical")]
#[test]
fn bool_from_lexical_needs_a_boolean_field_when_enabled() {
    let mut v = normalize(&["/flag"]);
    v["transforms"][0]["op"] = json!("bool_from_lexical");
    let mut s = StaticSchema::new();
    s.insert("POST", "/api/v1/items", "/flag", JsonType::Boolean);
    assert_eq!(ctx_tier(&v, &s), Tier::Normalize);
    s.insert("POST", "/api/v1/items", "/flag", JsonType::Integer);
    assert_eq!(ctx_tier(&v, &s), Tier::Refuse);
}

#[test]
fn block_a1_needs_no_amendment() {
    let s = StaticSchema::new();
    for kind in ["invalid_utf8", "json_syntax_error"] {
        let v = block(json!({"group": "A1_SYNTAX", "kind": kind}), false);
        assert_eq!(ctx_tier(&v, &s), Tier::Block, "{kind}");
        // unmatched combinations with the A1 rows
        let with_limit = block(json!({"group": "A1_SYNTAX", "kind": kind, "limit": 10}), false);
        assert_eq!(ctx_tier(&with_limit, &s), Tier::Refuse, "{kind} + limit");
        let with_ptr = block(json!({"group": "A1_SYNTAX", "kind": kind, "json_pointer": "/a"}), false);
        assert_eq!(ctx_tier(&with_ptr, &s), Tier::Refuse, "{kind} + pointer");
        let mut with_amendment = block(json!({"group": "A1_SYNTAX", "kind": kind}), false);
        with_amendment["schema_amendment"] = json!({"description": "d", "rule": "r", "rejected_examples": ["x"], "signer": SIGNER, "sig": "AAAA"});
        assert_eq!(ctx_tier(&with_amendment, &s), Tier::Refuse, "{kind} + amendment");
    }
}

#[test]
fn block_a2_needs_a_keyed_signed_amendment() {
    let s = StaticSchema::new();
    let triggers = [
        json!({"group": "A2_CONTRACT", "kind": "string_contains_nul", "json_pointer": "/name"}),
        json!({"group": "A2_CONTRACT", "kind": "json_depth_exceeds", "limit": 32}),
        json!({"group": "A2_CONTRACT", "kind": "body_exceeds", "limit": 65536}),
        json!({"group": "A2_CONTRACT", "kind": "unsupported_content_encoding"}),
    ];
    for t in triggers {
        let signed = block(t.clone(), true);
        assert_eq!(ctx_tier(&signed, &s), Tier::Block, "{t}");
        // no verifier knows the signer
        let reg = graft_ir::Ed25519Registry::new();
        assert_eq!(tier_value(&signed, &TierContext { schema: &s, amendments: &reg }), Tier::Refuse);
        assert_eq!(tier_value(&signed, &TierContext { schema: &s, amendments: &RejectAllAmendments }), Tier::Refuse);
        // tampering after signing
        for (path, new) in [("description", "changed"), ("rule", "changed"), ("signer", "someone-else")] {
            let mut tampered = signed.clone();
            tampered["schema_amendment"][path] = json!(new);
            assert_eq!(ctx_tier(&tampered, &s), Tier::Refuse, "{t} {path}");
        }
        let mut moved = signed.clone();
        moved["route_scope"]["path"] = json!("/api/v1/other");
        assert_eq!(ctx_tier(&moved, &s), Tier::Refuse, "{t} signature bound to the route");
        let mut bad_b64 = signed.clone();
        bad_b64["schema_amendment"]["sig"] = json!("%%%not base64%%%");
        assert_eq!(ctx_tier(&bad_b64, &s), Tier::Refuse);
        let mut short = signed.clone();
        short["schema_amendment"]["sig"] = json!("AAAA");
        assert_eq!(ctx_tier(&short, &s), Tier::Refuse);
        // removing the amendment is a schema error, hence REFUSE
        let mut missing = signed.clone();
        missing.as_object_mut().unwrap().remove("schema_amendment");
        assert_eq!(ctx_tier(&missing, &s), Tier::Refuse);
    }
}

#[test]
fn block_trigger_shape_rules() {
    let s = StaticSchema::new();
    let bad = [
        json!({"group": "A2_CONTRACT", "kind": "string_contains_nul", "json_pointer": "/a/0"}),
        json!({"group": "A2_CONTRACT", "kind": "string_contains_nul", "json_pointer": "/a/*"}),
        json!({"group": "A2_CONTRACT", "kind": "body_exceeds", "limit": 10, "json_pointer": "/a"}),
        json!({"group": "A2_CONTRACT", "kind": "unsupported_content_encoding", "limit": 10}),
        json!({"group": "A2_CONTRACT", "kind": "string_contains_nul", "json_pointer": "/a", "limit": 10}),
        json!({"group": "A1_SYNTAX", "kind": "body_exceeds", "limit": 10}),
    ];
    for t in bad {
        assert_eq!(ctx_tier(&block(t.clone(), true), &s), Tier::Refuse, "{t}");
    }
    let mut with_transforms = block(json!({"group": "A1_SYNTAX", "kind": "invalid_utf8"}), false);
    with_transforms["transforms"] = json!([{"op": "int_from_lexical", "json_pointer": "/a"}]);
    assert_eq!(ctx_tier(&with_transforms, &s), Tier::Refuse);
}

#[test]
fn clamp_is_refused_in_every_form() {
    // "Clamp limit to 1..100" has no IR form: any attempt is outside the schema and the tables.
    let s = int_schema(&["/limit"]);
    let mut v = normalize(&["/limit"]);
    v["transforms"][0] = json!({"op": "clamp_to_range", "json_pointer": "/limit", "min": 1, "max": 100});
    assert_eq!(ctx_tier(&v, &s), Tier::Refuse);
    let mut v = normalize(&["/limit"]);
    v["action"] = json!("CLAMP");
    assert_eq!(ctx_tier(&v, &s), Tier::Refuse);
}

#[test]
fn typed_entry_point_revalidates() {
    // an IR assembled through serde but holding a valid value is classified like the value
    let v = normalize(&["/limit"]);
    let ir = load(v.to_string().as_bytes()).unwrap();
    let s = int_schema(&["/limit"]);
    let reg = registry();
    assert_eq!(tier(&ir, &TierContext { schema: &s, amendments: &reg }), Tier::Normalize);
}

#[test]
fn tier_labels() {
    assert_eq!(Tier::Normalize.as_str(), "NORMALIZE");
    assert_eq!(serde_json::to_string(&Tier::Refuse).unwrap(), "\"REFUSE\"");
}

fn arb_json() -> impl Strategy<Value = Value> {
    let leaf = prop_oneof![
        Just(Value::Null),
        any::<bool>().prop_map(Value::Bool),
        any::<i64>().prop_map(|n| json!(n)),
        any::<u64>().prop_map(|n| json!(n)),
        (-1.0e9f64..1.0e9).prop_map(|f| json!(f)),
        "\\PC{0,10}".prop_map(Value::String),
    ];
    leaf.prop_recursive(5, 80, 8, |inner| {
        prop_oneof![
            prop::collection::vec(inner.clone(), 0..6).prop_map(Value::Array),
            prop::collection::btree_map("[a-z_]{1,8}", inner, 0..6).prop_map(|m| Value::Object(m.into_iter().collect())),
        ]
    })
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(500))]

    /// Totality: arbitrary bytes never panic, and never classify as anything but a tier.
    #[test]
    fn total_over_arbitrary_bytes(bytes in prop::collection::vec(any::<u8>(), 0..20_000)) {
        let _ = tier_bytes(&bytes, &TierContext::deny_all());
    }

    /// Totality over arbitrary JSON. None of it is a valid IR, so all of it is REFUSE.
    #[test]
    fn arbitrary_json_is_refused(v in arb_json()) {
        prop_assert_eq!(tier_value(&v, &TierContext::deny_all()), Tier::Refuse);
        prop_assert_eq!(tier_bytes(v.to_string().as_bytes(), &TierContext::deny_all()), Tier::Refuse);
    }

    /// Soundness: every generated in-table IR gets exactly its table tier.
    #[test]
    fn in_table_irs_get_their_tier((v, expected) in valid_ir()) {
        prop_assert_eq!(tier_of(&v), expected);
        prop_assert_eq!(tier_bytes(v.to_string().as_bytes(), &TierContext { schema: &oracle_for(&v), amendments: &registry() }), expected);
    }

    /// Any structural mutation of an in-table IR gets exactly the tier the independent model computes,
    /// and never a non-REFUSE tier unless the model agrees. Totality: never a panic.
    #[test]
    fn mutations_match_the_model(
        (v, _t) in valid_ir(),
        edits in prop::collection::vec((any::<usize>(), op_s()), 1..4),
    ) {
        let mut m = v.clone();
        for (pick, op) in &edits {
            m = mutate(&m, *pick, op);
        }
        let got = tier_of(&m);
        let want = model_tier(&m);
        prop_assert_eq!(got, want, "mutated: {}", m);
    }

    /// A single mutation that changes the document and makes it invalid is REFUSE, never BLOCK/NORMALIZE.
    #[test]
    fn schema_invalid_means_refuse((v, _t) in valid_ir(), pick in any::<usize>(), op in op_s()) {
        let m = mutate(&v, pick, &op);
        if !schema_says_valid(&m) {
            prop_assert_eq!(tier_of(&m), Tier::Refuse);
        }
    }

    /// Tier is a function of the document only: same bytes, same answer, repeatedly.
    #[test]
    fn deterministic((v, _t) in valid_ir()) {
        prop_assert_eq!(tier_of(&v), tier_of(&v));
    }
}
