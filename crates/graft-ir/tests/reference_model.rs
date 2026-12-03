//! GO-15 fallback (REQ-K-08): differential of `tier()` against the Python reference model
//! `scripts/pbt-reference/tier_ref.py` (REQ-C-01, design §5.2).
//!
//! Both sides use the same oracles: a static route schema table and an amendment oracle that accepts
//! a trusted signer with a 64-byte signature (the Ed25519 check itself is abstracted away; it is
//! covered by the amendment tests). Cases come from a deterministic proptest runner and go to the
//! model in one batch. Without Python the test is skipped unless `WG_REQUIRE_PYTHON=1` (CI).

use std::collections::{BTreeMap, BTreeSet};
use std::io::{BufRead, BufReader, Write};
use std::path::PathBuf;
use std::process::{Command, Stdio};

use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use graft_ir::{tier_bytes, AmendmentVerifier, JsonType, StaticSchema, TierContext};
use proptest::prelude::*;
use proptest::strategy::ValueTree;
use proptest::test_runner::TestRunner;
use serde_json::{json, Value};

const CASES: usize = 4000;
const SPEC: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const SCHEMA: [(&str, &str, &str, JsonType, &str); 5] = [
    ("POST", "/api/v1/items", "/limit", JsonType::Integer, "integer"),
    ("POST", "/api/v1/items", "/count", JsonType::Integer, "integer"),
    ("POST", "/api/v1/items", "/nested/qty", JsonType::Integer, "integer"),
    ("POST", "/api/v1/items", "/name", JsonType::String, "string"),
    ("POST", "/api/v1/items", "/flag", JsonType::Boolean, "boolean"),
];
const TRUSTED: &str = "builder";

/// The shared amendment oracle: trusted signer and a 64-byte signature.
struct Oracle(BTreeSet<String>);

impl AmendmentVerifier for Oracle {
    fn verify_keyed(&self, signer: &str, _message: &[u8], signature: &[u8]) -> bool {
        self.0.contains(signer) && signature.len() == 64
    }
}

fn python() -> Option<String> {
    let candidates = std::env::var("WG_PYTHON").ok().into_iter().chain(["python3".to_string(), "python".to_string()]);
    for c in candidates {
        let ok = Command::new(&c).arg("-c").arg("import sys; sys.exit(0 if sys.version_info >= (3, 8) else 1)").stdout(Stdio::null()).stderr(Stdio::null()).status();
        if ok.is_ok_and(|s| s.success()) {
            return Some(c);
        }
    }
    None
}

fn ask(py: &str, lines: &[String]) -> Vec<Value> {
    let script = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../scripts/pbt-reference/serve.py");
    let mut child = Command::new(py).arg(script).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::inherit()).spawn().expect("spawn python");
    let mut stdin = child.stdin.take().expect("stdin");
    let payload = lines.join("\n") + "\n";
    let writer = std::thread::spawn(move || stdin.write_all(payload.as_bytes()).expect("write"));
    let out: Vec<Value> = BufReader::new(child.stdout.take().expect("stdout")).lines().map(|l| serde_json::from_str(&l.expect("line")).expect("json answer")).collect();
    writer.join().expect("writer");
    assert!(child.wait().expect("wait").success(), "the reference model exited with an error");
    out
}

fn sig64() -> String {
    STANDARD.encode((0u8..64).collect::<Vec<_>>())
}

fn base(action: &str) -> Value {
    json!({
        "ir_version": "wiregraft.ir.v2",
        "graft_id": "graft-20261203-001",
        "route_scope": {"method": "POST", "path": "/api/v1/items"},
        "openapi_spec_sha256": SPEC,
        "media_types": ["application/json"],
        "action": action,
        "transforms": if action == "NORMALIZE" { json!([{"op": "int_from_lexical", "json_pointer": "/limit"}]) } else { json!([]) },
        "policy": {"overflow": "PASSTHROUGH", "content_encoding": "PASSTHROUGH", "signed_requests": "PASSTHROUGH", "max_spans": 16, "ttl_seconds": 86400},
    })
}

fn template(i: usize) -> Value {
    let block = |kind: &str, group: &str, extra: Value| {
        let mut v = base("BLOCK");
        let mut t = json!({"group": group, "kind": kind});
        if let (Some(m), Value::Object(x)) = (t.as_object_mut(), extra) {
            m.extend(x);
        }
        v["trigger"] = t;
        if group == "A2_CONTRACT" {
            v["schema_amendment"] = json!({"description": "d", "rule": "r", "rejected_examples": ["x"], "signer": TRUSTED, "sig": sig64()});
        }
        v
    };
    match i % 8 {
        0 => base("NORMALIZE"),
        1 => {
            let mut v = base("NORMALIZE");
            v["transforms"] = json!([{"op": "int_from_lexical", "json_pointer": "/limit"}, {"op": "int_from_lexical", "json_pointer": "/count"}, {"op": "int_from_lexical", "json_pointer": "/nested/qty"}]);
            v
        }
        2 => block("json_syntax_error", "A1_SYNTAX", json!({})),
        3 => block("invalid_utf8", "A1_SYNTAX", json!({})),
        4 => block("string_contains_nul", "A2_CONTRACT", json!({"json_pointer": "/name"})),
        5 => block("json_depth_exceeds", "A2_CONTRACT", json!({"limit": 8})),
        6 => block("body_exceeds", "A2_CONTRACT", json!({"limit": 300})),
        _ => block("unsupported_content_encoding", "A2_CONTRACT", json!({})),
    }
}

const PATHS: [&str; 19] = [
    "/action", "/policy/max_spans", "/policy/overflow", "/policy/content_encoding", "/policy/ttl_seconds", "/route_scope/method",
    "/route_scope/path", "/media_types", "/openapi_spec_sha256", "/graft_id", "/ir_version", "/transforms", "/trigger", "/trigger/limit",
    "/trigger/json_pointer", "/trigger/kind", "/schema_amendment/rejected_examples", "/schema_amendment/description", "/policy/signed_requests",
];

fn pool(i: usize) -> Value {
    let v = [
        json!(16), json!(16.0), json!(0), json!(64), json!(65), json!(60), json!(59), json!(86400), json!(86401), json!(-1), json!("x"),
        Value::Null, json!(true), json!([]), json!({}), json!("NORMALIZE"), json!("BLOCK"), json!("PASSTHROUGH"), json!("REJECT_503"),
        json!("POST"), json!("GET"), json!("post"), json!("/api/v1/items"), json!("/api/v1/items*"), json!("/name"), json!("/limit"),
        json!("/tags/0"), json!("/a~0b"), json!("/a~2"), json!("/"), json!(""), json!("/-"), json!("/lim*it"), json!(["application/json"]),
        json!(["application/json", "application/json"]), json!(["Application/JSON"]), json!(["application/json", "application/ld+json"]),
        json!("graft-20261203-001"), json!("graft-2026120-001"), json!("wiregraft.ir.v2"), json!("wiregraft.ir.v1"), json!("a".repeat(64)),
        json!("e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"), json!("A".repeat(64)), json!(16_777_216), json!(16_777_217),
        json!([""]), json!(vec!["x"; 17]), json!("d".repeat(501)), json!("body_exceeds"), json!("json_syntax_error"), json!("/count"),
        json!("/nested/qty"), json!("/flag"), json!(1), json!(8),
    ];
    v[i % v.len()].clone()
}

const OPS: [&str; 4] = ["int_from_lexical", "bool_from_lexical", "clamp_to_range", "INT_FROM_LEXICAL"];
const PTRS: [&str; 10] = ["/limit", "/count", "/nested/qty", "/name", "/flag", "/tags/0", "/x", "/a~1b", "/lim*it", "/-"];
const SIGNERS: [&str; 4] = ["builder", "agent", "", "Builder"];

fn sig_variant(i: usize) -> String {
    match i % 6 {
        0 => sig64(),
        1 => sig64().trim_end_matches('=').to_string(),
        2 => STANDARD.encode((0u8..63).collect::<Vec<_>>()),
        3 => String::new(),
        4 => format!("{}B==", &sig64()[..85]),
        _ => "not base64!".to_string(),
    }
}

fn set_at(v: &mut Value, path: &str, x: Option<Value>) {
    let (parent, leaf) = path.rsplit_once('/').unwrap_or(("", path));
    let Some(Value::Object(m)) = (if parent.is_empty() { Some(v) } else { v.pointer_mut(parent) }) else {
        return;
    };
    match x {
        Some(x) => {
            m.insert(leaf.to_string(), x);
        }
        None => {
            m.remove(leaf);
        }
    }
}

fn mutate(v: &mut Value, kind: u8, a: usize, b: usize) {
    match kind % 8 {
        0 => set_at(v, PATHS[a % PATHS.len()], Some(pool(b))),
        1 => set_at(v, PATHS[a % PATHS.len()], None),
        2 => set_at(v, ["/tier", "/extra", "/trigger", "/schema_amendment"][a % 4], Some(pool(b))),
        3 => {
            let t = json!({"op": OPS[a % OPS.len()], "json_pointer": PTRS[b % PTRS.len()]});
            match v.get_mut("transforms").and_then(Value::as_array_mut) {
                Some(arr) if a.is_multiple_of(2) || arr.is_empty() => arr.push(t),
                Some(arr) => arr[0] = t,
                None => {}
            }
        }
        4 => set_at(v, "/schema_amendment/signer", Some(json!(SIGNERS[a % SIGNERS.len()]))),
        5 => set_at(v, "/schema_amendment/sig", Some(json!(sig_variant(a)))),
        6 => {
            let kinds = ["invalid_utf8", "json_syntax_error", "string_contains_nul", "json_depth_exceeds", "body_exceeds", "unsupported_content_encoding", "clamp"];
            set_at(v, "/trigger/kind", Some(json!(kinds[a % kinds.len()])));
            if b.is_multiple_of(2) {
                set_at(v, "/trigger/group", Some(json!(["A1_SYNTAX", "A2_CONTRACT"][b / 2 % 2])));
            }
        }
        _ => set_at(v, "/trigger/json_pointer", Some(json!(PTRS[a % PTRS.len()]))),
    }
}

/// Text-level damage after serialization.
fn damage(text: String, kind: u8, a: usize) -> Vec<u8> {
    let mut b = text.into_bytes();
    match kind % 10 {
        0 if !b.is_empty() => {
            let i = a % b.len();
            b[i] = (a % 256) as u8;
        }
        1 if !b.is_empty() => b.truncate(a % b.len()),
        2 => {
            let s = String::from_utf8_lossy(&b).replacen('{', r#"{"action":"BLOCK","#, 1);
            b = s.into_bytes();
        }
        3 => b = String::from_utf8_lossy(&b).replace("\"max_spans\":16", "\"max_spans\":1.6e1").into_bytes(),
        4 => b.splice(0..0, [0xEF, 0xBB, 0xBF]).for_each(drop),
        5 => b.extend_from_slice(b" x"),
        6 => b = String::from_utf8_lossy(&b).replacen("\"x\"", r#""\ud800""#, 1).into_bytes(),
        _ => {}
    }
    b
}

fn case() -> impl Strategy<Value = Vec<u8>> {
    (0usize..8, proptest::collection::vec((any::<u8>(), any::<usize>(), any::<usize>()), 0..3), any::<bool>(), prop_oneof![5 => Just(None), 2 => (any::<u8>(), any::<usize>()).prop_map(Some)])
        .prop_map(|(t, muts, pretty, dmg)| {
            let mut v = template(t);
            for (k, a, b) in muts {
                mutate(&mut v, k, a, b);
            }
            let text = if pretty { serde_json::to_string_pretty(&v).unwrap_or_default() } else { v.to_string() };
            match dmg {
                Some((k, a)) => damage(text, k, a),
                None => text.into_bytes(),
            }
        })
}

#[test]
fn tier_agrees_with_the_python_reference_model() {
    let Some(py) = python() else {
        assert!(std::env::var_os("WG_REQUIRE_PYTHON").is_none(), "WG_REQUIRE_PYTHON is set but no Python 3 was found");
        eprintln!("skipped: no Python 3 (set WG_PYTHON)");
        return;
    };
    let mut schema = StaticSchema::new();
    for (m, p, ptr, ty, _) in SCHEMA {
        schema.insert(m, p, ptr, ty);
    }
    let oracle = Oracle([TRUSTED.to_string()].into_iter().collect());
    let ctx = TierContext { schema: &schema, amendments: &oracle };
    let schema_json: Vec<Value> = SCHEMA.iter().map(|(m, p, ptr, _, ty)| json!([m, p, ptr, ty])).collect();
    let bool_shipped = cfg!(feature = "bool-from-lexical");
    let mut runner = TestRunner::deterministic();
    let strat = case();
    let cases: Vec<Vec<u8>> = (0..CASES).map(|_| strat.new_tree(&mut runner).expect("case").current()).collect();
    let lines: Vec<String> = cases
        .iter()
        .map(|b| json!({"model": "tier", "b64": STANDARD.encode(b), "schema": schema_json, "trusted": [TRUSTED], "bool_from_lexical": bool_shipped}).to_string())
        .collect();
    let answers = ask(&py, &lines);
    assert_eq!(answers.len(), cases.len());
    let mut mismatches = Vec::new();
    let mut seen = BTreeMap::<&str, usize>::new();
    for (b, model) in cases.iter().zip(&answers) {
        let ours = tier_bytes(b, &ctx).as_str();
        *seen.entry(ours).or_default() += 1;
        if model.get("tier").and_then(Value::as_str) != Some(ours) {
            mismatches.push(format!("{:?}: rust {ours} model {model}", String::from_utf8_lossy(b)));
        }
    }
    eprintln!("{} cases, tiers {seen:?}", cases.len());
    assert!(mismatches.is_empty(), "{} mismatches (log them as PBT-CE entries), first: {}", mismatches.len(), mismatches.iter().take(5).cloned().collect::<Vec<_>>().join("\n"));
    for t in ["NORMALIZE", "BLOCK", "REFUSE"] {
        assert!(seen.get(t).copied().unwrap_or(0) >= CASES / 20, "tier {t} too rare: {seen:?}");
    }
}
