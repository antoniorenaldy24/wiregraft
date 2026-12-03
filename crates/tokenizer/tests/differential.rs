//! Parser differential (I-2B-D, task 8): `parse(out) == parse(in)[ptr := int]`.
//!
//! - serde_json (MUST): untyped values, on directed cases and on generated documents.
//! - Backend model (MUST, stand-in): a typed `{ limit: i64 }` decoder with serde, which refuses a
//!   quoted integer the way Go's `encoding/json` does. The pinned real backend is covered by I-14
//!   (verifier), not here; this crate cannot run it.
//! - Python `json` (SHOULD): run through the `python` executable when it is installed, skipped otherwise.
//!   Go `encoding/json` (SHOULD) is not run from this crate.
mod common;

use common::*;
use proptest::prelude::*;
use proptest::strategy::ValueTree;
use proptest::test_runner::{Config as PtConfig, RngAlgorithm, TestRng, TestRunner};
use serde::Deserialize;
use serde_json::Value;
use std::io::Write;
use std::process::{Command, Stdio};
use tokenizer::{Config, Outcome};

fn replace_spliced(vin: &Value, vout: &Value, pointers: &[&str]) -> Value {
    let mut expected = vin.clone();
    for p in pointers {
        if let (Some(Value::String(s)), Some(Value::Number(n))) = (vin.pointer(p), vout.pointer(p)) {
            if n.as_i64().map(|i| i.to_string()) == Some(s.clone()) {
                *expected.pointer_mut(p).unwrap() = Value::Number(n.clone());
            }
        }
    }
    expected
}

/// Check one document with serde_json. Returns whether a splice happened.
fn serde_equivalent(c: &Config, pointers: &[&str], body: &[u8]) -> bool {
    let (d, out) = apply(c, body);
    let vin = serde_json::from_slice::<Value>(body);
    if d.outcome != Outcome::Splice {
        assert_eq!(out, body, "no splice must leave the bytes alone");
        return false;
    }
    if let Ok(vin) = vin {
        let vout = serde_json::from_slice::<Value>(&out).unwrap_or_else(|e| panic!("output is not JSON ({e}): {}", String::from_utf8_lossy(&out)));
        assert_eq!(vout, replace_spliced(&vin, &vout, pointers), "doc {}", String::from_utf8_lossy(body));
    }
    true
}

/// The cases the design lists for I-2B-D plus the organic candidates.
const DIRECTED: &[&str] = &[
    r#"{"limit":"25"}"#,
    r#"{"limit":"25","limit":"26"}"#,
    r#"{"limit":"25","\u006cimit":26}"#,
    r#"{"\u006cimit":"25"}"#,
    r#"{"limit":"-0"}"#,
    r#"{"limit":"007"}"#,
    r#"{"limit":"9007199254740992"}"#,
    r#"{"limit":"9007199254740991"}"#,
    r#"{"limit":"1e999","n":1e999}"#,
    r#"{"limit":"12","n":123456789012345678901234567890}"#,
    r#"{"limit":"12","n":-1e-400}"#,
    r#"{"limit":"3","n":NaN}"#,
    r#"{"limit":"3","n":Infinity}"#,
    r#"{"limit":"3","n":-Infinity}"#,
    r#"{"n":"\ud800","limit":"4"}"#,
    r#"{"n":"\udc00","limit":"4"}"#,
    r#"{"n":"\ud800\u0041","limit":"4"}"#,
    r#"{"\ud800":1,"limit":"5"}"#,
    r#"{"n":"\ud83d\ude00","limit":"6"}"#,
    "\u{feff}{\"limit\":\"7\"}",
    "{\"limit\":\"7\"}\u{feff}",
    "{\"n\":\"é😀\",\"limit\":\"8\"}",
    r#"{"a":"\\","limit":"1"}"#,
    r#"{"n":"\"limit\":\"2\"","limit":"1"}"#,
    r#"{"limit":"1"} "#,
    "  {\"limit\" : \"1\" }\n",
    r#"{"limit":"1"}{"limit":"2"}"#,
    r#"[{"limit":"1"}]"#,
    r#"{"limit":["1"]}"#,
    r#"{"limit":"1","a":{"limit":"2"}}"#,
];

#[test]
fn directed_cases_with_serde_json() {
    let c = cfg(&["/limit"]);
    let mut spliced = 0;
    for doc in DIRECTED {
        if serde_equivalent(&c, &["/limit"], doc.as_bytes()) {
            spliced += 1;
        }
    }
    assert!(spliced >= 8, "the directed list must actually exercise the splice ({spliced})");
}

#[test]
fn utf16_and_utf32_bodies_are_never_touched() {
    let c = cfg(&["/limit"]);
    let text = r#"{"limit":"25"}"#;
    let utf16le: Vec<u8> = text.encode_utf16().flat_map(|u| u.to_le_bytes()).collect();
    let utf16be: Vec<u8> = text.encode_utf16().flat_map(|u| u.to_be_bytes()).collect();
    let utf32le: Vec<u8> = text.chars().flat_map(|ch| (ch as u32).to_le_bytes()).collect();
    let mut with_bom = vec![0xFF, 0xFE];
    with_bom.extend_from_slice(&utf16le);
    for body in [utf16le, utf16be, utf32le, with_bom] {
        let (d, out) = apply(&c, &body);
        assert_ne!(d.outcome, Outcome::Splice);
        assert_eq!(out, body);
        assert!(serde_json::from_slice::<Value>(&body).is_err());
    }
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(800))]

    #[test]
    fn generated_documents_with_serde_json((ci, doc) in targeted()) {
        let c = cfg(CONFIGS[ci]);
        serde_equivalent(&c, CONFIGS[ci], doc.as_bytes());
    }
}

// ---------------------------------------------------------------- backend model

#[derive(Deserialize, Debug)]
struct Item {
    limit: i64,
    #[allow(dead_code)]
    #[serde(default)]
    name: Option<String>,
}

#[test]
fn backend_model_rejects_the_quoted_form_and_accepts_the_spliced_one() {
    let c = cfg(&["/limit"]);
    for (doc, want) in [(r#"{"limit":"25"}"#, 25), (r#"{"name":"x","limit":"-7"}"#, -7), (r#"{"limit":"0"}"#, 0)] {
        assert!(serde_json::from_str::<Item>(doc).is_err(), "the backend must reject the quoted form: {doc}");
        let (d, out) = apply(&c, doc.as_bytes());
        assert_eq!(d.outcome, Outcome::Splice);
        assert_eq!(serde_json::from_slice::<Item>(&out).unwrap().limit, want);
    }
    // healthy traffic is byte-identical
    for doc in [r#"{"limit":25}"#, r#"{"name":"x","limit":-3}"#] {
        let (d, out) = apply(&c, doc.as_bytes());
        assert_eq!(d.outcome, Outcome::NoMatch);
        assert_eq!(out, doc.as_bytes());
        assert!(serde_json::from_str::<Item>(doc).is_ok());
    }
    // lexical forms the tokenizer refuses stay rejected by the backend: the graft does not invent values
    for doc in [r#"{"limit":"007"}"#, r#"{"limit":"-0"}"#, r#"{"limit":"1e3"}"#, r#"{"limit":"9007199254740992"}"#, r#"{"limit":"+1"}"#] {
        let (_, out) = apply(&c, doc.as_bytes());
        assert_eq!(out, doc.as_bytes());
        assert!(serde_json::from_slice::<Item>(&out).is_err());
    }
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(800))]

    /// Whenever the planner splices on `/limit`, the typed backend reads exactly the lexical value.
    #[test]
    fn backend_reads_the_lexical_value(tp in tape()) {
        let doc = doc_from_tape(CONFIGS[0], &tp);
        let c = cfg(CONFIGS[0]);
        let (d, out) = apply(&c, doc.as_bytes());
        if d.outcome == Outcome::Splice {
            if let (Ok(vin), Ok(item)) = (serde_json::from_str::<Value>(&doc), serde_json::from_slice::<Item>(&out)) {
                let lexical: i64 = vin["limit"].as_str().unwrap().parse().unwrap();
                prop_assert_eq!(item.limit, lexical);
            }
        }
    }
}

// ---------------------------------------------------------------- Python json (SHOULD)

const PY_SCRIPT: &str = r#"
import json, sys
cases = json.load(sys.stdin)
def get(o, p):
    cur = o
    for tok in p.split('/')[1:]:
        if isinstance(cur, dict) and tok in cur:
            cur = cur[tok]
        else:
            return (False, None)
    return (True, cur)
def setp(o, p, v):
    toks = p.split('/')[1:]
    cur = o
    for t in toks[:-1]:
        cur = cur[t]
    cur[toks[-1]] = v
bad = []
for i, c in enumerate(cases):
    try:
        a = json.loads(bytes.fromhex(c['in']).decode('utf-8'))
        b = json.loads(bytes.fromhex(c['out']).decode('utf-8'))
        exp = json.loads(bytes.fromhex(c['in']).decode('utf-8'))
    except Exception as e:
        bad.append([i, 'parse', str(e)])
        continue
    for p in c['ptrs']:
        ok1, v = get(a, p)
        ok2, w = get(b, p)
        if ok1 and ok2 and isinstance(v, str) and isinstance(w, int) and not isinstance(w, bool) and str(w) == v:
            setp(exp, p, w)
    if exp != b:
        bad.append([i, 'mismatch', ''])
print(json.dumps({'checked': len(cases), 'bad': bad}))
"#;

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

#[test]
fn python_json_agrees_on_spliced_documents() {
    let mut runner = TestRunner::new_with_rng(
        PtConfig { failure_persistence: None, ..PtConfig::default() },
        TestRng::from_seed(RngAlgorithm::ChaCha, &[7u8; 32]),
    );
    let mut cases: Vec<(usize, Vec<u8>)> = Vec::new();
    for doc in DIRECTED {
        cases.push((0, doc.as_bytes().to_vec()));
    }
    let strat = targeted();
    for _ in 0..2500 {
        let (ci, doc) = strat.new_tree(&mut runner).unwrap().current();
        cases.push((ci, doc.into_bytes()));
    }
    let mut payload = Vec::new();
    for (ci, body) in &cases {
        let c = cfg(CONFIGS[*ci]);
        let (d, out) = apply(&c, body);
        // Python accepts or rejects some inputs differently (BOM, NaN); only spliced documents are compared.
        if d.outcome == Outcome::Splice {
            payload.push(serde_json::json!({"in": hex(body), "out": hex(&out), "ptrs": CONFIGS[*ci]}));
        }
    }
    assert!(payload.len() >= 100, "too few spliced documents to be meaningful: {}", payload.len());
    let child = Command::new("python").arg("-c").arg(PY_SCRIPT).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn();
    let Ok(mut child) = child else {
        eprintln!("python not found: skipping the Python differential");
        return;
    };
    child.stdin.take().unwrap().write_all(serde_json::to_string(&payload).unwrap().as_bytes()).unwrap();
    let result = child.wait_with_output().unwrap();
    assert!(result.status.success(), "python failed: {}", String::from_utf8_lossy(&result.stderr));
    let report: Value = serde_json::from_slice(&result.stdout).unwrap();
    assert_eq!(report["checked"].as_u64().unwrap() as usize, payload.len());
    assert_eq!(report["bad"], serde_json::json!([]), "python json disagrees: {report}");
}
