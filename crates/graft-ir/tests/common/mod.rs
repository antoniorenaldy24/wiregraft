//! Shared generators, signing helpers and an independent reference model for tier().
#![allow(dead_code)]

use std::collections::BTreeSet;

use ed25519_dalek::{Signer, SigningKey};
use graft_ir::{
    amendment_message, from_value, Ed25519Registry, JsonType, StaticSchema, Tier, TierContext, EMPTY_SHA256_HEX,
};
use proptest::prelude::*;
use serde_json::{json, Map, Value};

pub const SIGNER: &str = "keyed-approver";
pub const SCHEMA_JSON: &str = include_str!("../../../../schemas/graft-ir.v2.json");

pub fn signing_key() -> SigningKey {
    SigningKey::from_bytes(&[7u8; 32])
}

pub fn registry() -> Ed25519Registry {
    let mut r = Ed25519Registry::new();
    r.insert(SIGNER, signing_key().verifying_key().as_bytes()).expect("test key");
    r
}

/// Oracle: every pointer of the given IR value is an integer field of its route.
pub fn oracle_for(v: &Value) -> StaticSchema {
    let mut s = StaticSchema::new();
    let method = v["route_scope"]["method"].as_str().unwrap_or("");
    let path = v["route_scope"]["path"].as_str().unwrap_or("");
    if let Some(ts) = v["transforms"].as_array() {
        for t in ts {
            if let Some(p) = t["json_pointer"].as_str() {
                s.insert(method, path, p, JsonType::Integer);
            }
        }
    }
    s
}

pub fn tier_of(v: &Value) -> Tier {
    let oracle = oracle_for(v);
    let reg = registry();
    let ctx = TierContext { schema: &oracle, amendments: &reg };
    graft_ir::tier_value(v, &ctx)
}

/// Sign the amendment of an IR value in place (value must otherwise be loadable).
pub fn sign(mut v: Value) -> Value {
    if v.get("schema_amendment").is_none() {
        return v;
    }
    v["schema_amendment"]["sig"] = json!("AAAA");
    // Deliberately invalid IRs (used by negative tests) are returned unsigned.
    let Ok(ir) = from_value(&v) else { return v };
    let Ok(msg) = amendment_message(&ir) else { return v };
    let sig = signing_key().sign(&msg);
    use base64::Engine;
    v["schema_amendment"]["sig"] = json!(base64::engine::general_purpose::STANDARD.encode(sig.to_bytes()));
    v
}

// ---------------------------------------------------------------- generators

fn path_s() -> impl Strategy<Value = String> {
    prop::collection::vec("[a-z0-9_-]{1,8}", 1..4).prop_map(|v| format!("/{}", v.join("/")))
}

fn pointer_s() -> impl Strategy<Value = String> {
    prop::collection::vec("[a-z]{1,6}", 1..=8).prop_map(|v| format!("/{}", v.join("/")))
}

fn sha_s() -> impl Strategy<Value = String> {
    "[0-9a-f]{64}".prop_filter("not the empty-input digest", |s| s != EMPTY_SHA256_HEX)
}

fn graft_id_s() -> impl Strategy<Value = String> {
    (0u32..100_000_000, 0u32..1000).prop_map(|(a, b)| format!("graft-{a:08}-{b:03}"))
}

fn media_s() -> impl Strategy<Value = Vec<String>> {
    let pool: Vec<String> = ["application/json", "application/problem+json", "text/json", "application/vnd.api+json", "application/x-ndjson", "application/ld+json"]
        .iter()
        .map(|s| s.to_string())
        .collect();
    prop::sample::subsequence(pool, 1..=4)
}

fn method_s() -> impl Strategy<Value = &'static str> {
    prop::sample::select(vec!["GET", "POST", "PUT", "PATCH", "DELETE"])
}

fn policy_v(overflow: &'static str, max_spans: u32, ttl: u32) -> Value {
    json!({"overflow": overflow, "content_encoding": "PASSTHROUGH", "signed_requests": "PASSTHROUGH",
           "max_spans": max_spans, "ttl_seconds": ttl})
}

fn head() -> impl Strategy<Value = (String, &'static str, String, String, Vec<String>, u32, u32)> {
    (graft_id_s(), method_s(), path_s(), sha_s(), media_s(), 1u32..=64, 60u32..=86_400)
}

#[allow(clippy::type_complexity)]
fn assemble(
    h: (String, &'static str, String, String, Vec<String>, u32, u32),
    action: &str,
    transforms: Value,
    overflow: &'static str,
) -> Map<String, Value> {
    let (id, method, path, sha, media, spans, ttl) = h;
    let v = json!({
        "ir_version": "wiregraft.ir.v2", "graft_id": id,
        "route_scope": {"method": method, "path": path},
        "openapi_spec_sha256": sha, "media_types": media,
        "action": action, "transforms": transforms,
        "policy": policy_v(overflow, spans, ttl)
    });
    match v {
        Value::Object(m) => m,
        _ => Map::new(),
    }
}

/// Valid NORMALIZE IR (int_from_lexical only; the oracle makes every pointer an integer).
pub fn normalize_ir() -> impl Strategy<Value = Value> {
    (head(), prop::collection::btree_set(pointer_s(), 1..=4)).prop_map(|(h, pointers)| {
        let ts: Vec<Value> = pointers
            .into_iter()
            .map(|p| json!({"op": "int_from_lexical", "json_pointer": p}))
            .collect();
        Value::Object(assemble(h, "NORMALIZE", Value::Array(ts), "PASSTHROUGH"))
    })
}

pub fn block_a1_ir() -> impl Strategy<Value = Value> {
    (head(), prop::sample::select(vec!["invalid_utf8", "json_syntax_error"]), prop::bool::ANY).prop_map(|(h, kind, reject)| {
        let mut m = assemble(h, "BLOCK", json!([]), if reject { "REJECT_503" } else { "PASSTHROUGH" });
        m.insert("trigger".into(), json!({"group": "A1_SYNTAX", "kind": kind}));
        Value::Object(m)
    })
}

pub fn block_a2_ir() -> impl Strategy<Value = Value> {
    let trigger = prop_oneof![
        pointer_s().prop_map(|p| json!({"group": "A2_CONTRACT", "kind": "string_contains_nul", "json_pointer": p})),
        (1u32..=16_777_216).prop_map(|l| json!({"group": "A2_CONTRACT", "kind": "json_depth_exceeds", "limit": l})),
        (1u32..=16_777_216).prop_map(|l| json!({"group": "A2_CONTRACT", "kind": "body_exceeds", "limit": l})),
        Just(json!({"group": "A2_CONTRACT", "kind": "unsupported_content_encoding"})),
    ];
    let text = "[a-zA-Z0-9 ,.\"\\\\]{1,40}";
    (head(), trigger, text, text, prop::collection::vec("\\PC{0,24}", 1..=3), prop::bool::ANY).prop_map(
        |(h, trig, description, rule, examples, reject)| {
            let mut m = assemble(h, "BLOCK", json!([]), if reject { "REJECT_503" } else { "PASSTHROUGH" });
            m.insert("trigger".into(), trig);
            m.insert(
                "schema_amendment".into(),
                json!({"description": description, "rule": rule, "rejected_examples": examples, "signer": SIGNER, "sig": "AAAA"}),
            );
            sign(Value::Object(m))
        },
    )
}

/// Any valid IR plus the tier it must get under `oracle_for` + `registry`.
pub fn valid_ir() -> impl Strategy<Value = (Value, Tier)> {
    prop_oneof![
        normalize_ir().prop_map(|v| (v, Tier::Normalize)),
        block_a1_ir().prop_map(|v| (v, Tier::Block)),
        block_a2_ir().prop_map(|v| (v, Tier::Block)),
    ]
}

pub fn valid_value() -> impl Strategy<Value = Value> {
    valid_ir().prop_map(|(v, _)| v)
}

// ---------------------------------------------------------------- JSON text rendering

/// Render with members in reverse key order and `ws` between tokens.
pub fn render_reversed(v: &Value, ws: &str) -> String {
    let mut out = String::new();
    write_json(v, &mut out, ws);
    out
}

fn write_json(v: &Value, out: &mut String, ws: &str) {
    match v {
        Value::Object(m) => {
            out.push('{');
            out.push_str(ws);
            let mut first = true;
            for (k, val) in m.iter().rev() {
                if !first {
                    out.push(',');
                    out.push_str(ws);
                }
                first = false;
                out.push_str(&serde_json::to_string(k).expect("key"));
                out.push(':');
                out.push_str(ws);
                write_json(val, out, ws);
            }
            out.push_str(ws);
            out.push('}');
        }
        Value::Array(a) => {
            out.push('[');
            for (i, val) in a.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                    out.push_str(ws);
                }
                write_json(val, out, ws);
            }
            out.push(']');
        }
        other => out.push_str(&serde_json::to_string(other).expect("leaf")),
    }
}

// ---------------------------------------------------------------- mutation

#[derive(Clone, Debug)]
pub enum Op {
    Delete,
    Set(Value),
    AddKey(String, Value),
}

fn leaf_s() -> impl Strategy<Value = Value> {
    let strings = vec![
        "", "NORMALIZE", "BLOCK", "REFUSE", "PASSTHROUGH", "REJECT_503", "A1_SYNTAX", "A2_CONTRACT", "int_from_lexical",
        "bool_from_lexical", "clamp_to_range", "json_syntax_error", "invalid_utf8", "string_contains_nul",
        "body_exceeds", "/0", "/a/*", "/a/0", "/-", "/a/", "a", "/a/b/c/d/e/f/g/h/i", "POST", "OPTIONS", "wiregraft.ir.v1",
        "application/json", "Application/JSON", "keyed-approver", "someone-else", "AAAA", "%%%",
    ];
    prop_oneof![
        Just(Value::Null),
        any::<bool>().prop_map(Value::Bool),
        (-3i64..100_000).prop_map(|n| json!(n)),
        Just(json!(18446744073709551615u64)),
        Just(json!(1.5)),
        Just(json!(2.0)),
        prop::sample::select(strings).prop_map(|s| json!(s)),
        "\\PC{0,12}".prop_map(|s| json!(s)),
        Just(json!([])),
        Just(json!({})),
    ]
}

pub fn op_s() -> impl Strategy<Value = Op> {
    prop_oneof![
        Just(Op::Delete),
        leaf_s().prop_map(Op::Set),
        ("[a-z_]{1,10}", leaf_s()).prop_map(|(k, v)| Op::AddKey(k, v)),
    ]
}

fn collect_paths(v: &Value, here: &mut Vec<String>, out: &mut Vec<Vec<String>>) {
    out.push(here.clone());
    match v {
        Value::Object(m) => {
            for (k, c) in m {
                here.push(k.clone());
                collect_paths(c, here, out);
                here.pop();
            }
        }
        Value::Array(a) => {
            for (i, c) in a.iter().enumerate() {
                here.push(i.to_string());
                collect_paths(c, here, out);
                here.pop();
            }
        }
        _ => {}
    }
}

fn node_mut<'a>(v: &'a mut Value, path: &[String]) -> Option<&'a mut Value> {
    let mut cur = v;
    for step in path {
        cur = match cur {
            Value::Object(m) => m.get_mut(step)?,
            Value::Array(a) => a.get_mut(step.parse::<usize>().ok()?)?,
            _ => return None,
        };
    }
    Some(cur)
}

/// Apply one structural mutation at a node chosen by `pick`.
pub fn mutate(v: &Value, pick: usize, op: &Op) -> Value {
    let mut out = v.clone();
    let mut paths = Vec::new();
    collect_paths(v, &mut Vec::new(), &mut paths);
    let path = paths[pick % paths.len()].clone();
    match op {
        Op::Set(leaf) => {
            if let Some(n) = node_mut(&mut out, &path) {
                *n = leaf.clone();
            }
        }
        Op::AddKey(k, leaf) => {
            if let Some(Value::Object(m)) = node_mut(&mut out, &path) {
                m.insert(k.clone(), leaf.clone());
            }
        }
        Op::Delete => {
            if let Some((last, parent)) = path.split_last() {
                match node_mut(&mut out, parent) {
                    Some(Value::Object(m)) => {
                        m.remove(last);
                    }
                    Some(Value::Array(a)) => {
                        if let Ok(i) = last.parse::<usize>() {
                            if i < a.len() {
                                a.remove(i);
                            }
                        }
                    }
                    _ => {}
                }
            }
        }
    }
    out
}

// ---------------------------------------------------------------- reference model

fn schema_validator() -> jsonschema::Validator {
    let schema: Value = serde_json::from_str(SCHEMA_JSON).expect("schema is JSON");
    jsonschema::validator_for(&schema).expect("schema compiles")
}

thread_local! {
    static VALIDATOR: jsonschema::Validator = schema_validator();
}

pub fn schema_says_valid(v: &Value) -> bool {
    VALIDATOR.with(|s| s.is_valid(v))
}

pub fn contains_float(v: &Value) -> bool {
    match v {
        Value::Number(n) => n.is_f64(),
        Value::Array(a) => a.iter().any(contains_float),
        Value::Object(m) => m.values().any(contains_float),
        _ => false,
    }
}

fn model_pointer_ok(p: &str) -> bool {
    let Some(rest) = p.strip_prefix('/') else { return false };
    let toks: Vec<&str> = rest.split('/').collect();
    toks.len() <= 8
        && toks
            .iter()
            .all(|t| !t.is_empty() && *t != "-" && !t.contains('*') && !t.chars().all(|c| c.is_ascii_digit()))
}

/// Independent statement of design §5.2 over raw JSON. Validity comes from a
/// general-purpose JSON Schema validator run on the canonical schema file; the
/// A2 signature check is the only part delegated to the crate (it is covered by
/// tests/amendment.rs).
pub fn model_tier(v: &Value) -> Tier {
    // The schema calls 2.0 an integer; the IR does not (integer lexemes only), and anything
    // outside the tables is REFUSE.
    if !schema_says_valid(v) || contains_float(v) {
        return Tier::Refuse;
    }
    let oracle: BTreeSet<String> = oracle_pointers(v);
    let action = v["action"].as_str().unwrap_or("");
    let policy = &v["policy"];
    let transforms = v["transforms"].as_array().cloned().unwrap_or_default();
    match action {
        "NORMALIZE" => {
            let all_pass = policy["overflow"] == "PASSTHROUGH"
                && policy["content_encoding"] == "PASSTHROUGH"
                && policy["signed_requests"] == "PASSTHROUGH"
                && v.get("trigger").is_none()
                && v.get("schema_amendment").is_none()
                && (1..=4).contains(&transforms.len());
            let mut seen = BTreeSet::new();
            let ts_ok = transforms.iter().all(|t| {
                let p = t["json_pointer"].as_str().unwrap_or("");
                let op_ok = t["op"] == "int_from_lexical" || (cfg!(feature = "bool-from-lexical") && t["op"] == "bool_from_lexical");
                op_ok && model_pointer_ok(p) && t["op"] == "int_from_lexical" && oracle.contains(p) && seen.insert(p.to_string())
            });
            if all_pass && ts_ok {
                Tier::Normalize
            } else {
                Tier::Refuse
            }
        }
        "BLOCK" => {
            let Some(trig) = v.get("trigger") else { return Tier::Refuse };
            if !transforms.is_empty() {
                return Tier::Refuse;
            }
            let kind = trig["kind"].as_str().unwrap_or("");
            let group = trig["group"].as_str().unwrap_or("");
            let has_ptr = trig.get("json_pointer").is_some();
            let has_lim = trig.get("limit").is_some();
            let row = match kind {
                "invalid_utf8" | "json_syntax_error" => Some(("A1_SYNTAX", false, false)),
                "string_contains_nul" => Some(("A2_CONTRACT", true, false)),
                "json_depth_exceeds" | "body_exceeds" => Some(("A2_CONTRACT", false, true)),
                "unsupported_content_encoding" => Some(("A2_CONTRACT", false, false)),
                _ => None,
            };
            let Some((g, needs_ptr, needs_lim)) = row else { return Tier::Refuse };
            if g != group || needs_ptr != has_ptr || needs_lim != has_lim {
                return Tier::Refuse;
            }
            if let Some(p) = trig.get("json_pointer").and_then(|p| p.as_str()) {
                if !model_pointer_ok(p) {
                    return Tier::Refuse;
                }
            }
            if g == "A1_SYNTAX" {
                return if v.get("schema_amendment").is_none() { Tier::Block } else { Tier::Refuse };
            }
            let signed = from_value(v)
                .ok()
                .map(|ir| graft_ir::verify_amendment(&ir, &registry()))
                .unwrap_or(false);
            if v.get("schema_amendment").is_some() && signed {
                Tier::Block
            } else {
                Tier::Refuse
            }
        }
        _ => Tier::Refuse,
    }
}

fn oracle_pointers(v: &Value) -> BTreeSet<String> {
    let mut s = BTreeSet::new();
    if let Some(ts) = v["transforms"].as_array() {
        for t in ts {
            if let Some(p) = t["json_pointer"].as_str() {
                s.insert(p.to_string());
            }
        }
    }
    s
}
