//! GO-15 fallback (REQ-K-08): differential of the splice planner against the Python reference model
//! `scripts/pbt-reference/splice_ref.py` (REQ-B-01, REQ-B-04, REQ-B-05, REQ-TK-03).
//!
//! Cases come from a proptest strategy with a deterministic runner; they are sent to the model in one
//! batch of JSON lines. Without a Python interpreter the test is skipped, unless
//! `WG_REQUIRE_PYTHON=1` (CI), where it fails. Python is found as `$WG_PYTHON`, `python3` or `python`.

use std::io::{BufRead, BufReader, Write};
use std::path::PathBuf;
use std::process::{Command, Stdio};

use proptest::prelude::*;
use proptest::strategy::ValueTree;
use proptest::test_runner::TestRunner;
use serde_json::{json, Value};
use tokenizer::{plan, Config, IntRule, Op, Outcome, Skip, MAX_SAFE_INT};

const CASES: usize = 4000;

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

fn serve_py() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../scripts/pbt-reference/serve.py")
}

/// Send every request line, collect every answer line.
fn ask(py: &str, lines: &[String]) -> Vec<Value> {
    let mut child = Command::new(py).arg(serve_py()).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::inherit()).spawn().expect("spawn python");
    let mut stdin = child.stdin.take().expect("stdin");
    let payload = lines.join("\n") + "\n";
    let writer = std::thread::spawn(move || {
        stdin.write_all(payload.as_bytes()).expect("write");
    });
    let out: Vec<Value> = BufReader::new(child.stdout.take().expect("stdout")).lines().map(|l| serde_json::from_str(&l.expect("line")).expect("json answer")).collect();
    writer.join().expect("writer");
    assert!(child.wait().expect("wait").success(), "the reference model exited with an error");
    out
}

const KEYS: [&str; 14] = [
    r#""limit""#,
    r#""li\u006dit""#,
    r#""count""#,
    r#""nested""#,
    r#""qty""#,
    r#""a""#,
    r#""b""#,
    r#""x~y""#,
    r#""s/t""#,
    r#""s\/t""#,
    r#""flag""#,
    r#""\ud800limit""#,
    r#""\ud83d\ude00""#,
    r#""kkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkk""#,
];

const QUOTED: [&str; 26] = [
    r#""25""#, r#""0""#, r#""-7""#, r#""-0""#, r#""007""#, r#""+1""#, r#"" 1""#, r#""1.0""#, r#""1e3""#, r#""100""#, r#""101""#,
    r#""9007199254740991""#, r#""9007199254740992""#, r#""-9007199254740991""#, r#""-9007199254740992""#,
    r#""9223372036854775807""#, r#""18446744073709551615""#, r#""18446744073709551616""#, r#""\u0032\u0035""#, r#""2\n""#,
    r#""""#, r#""true""#, r#""false""#, r#""tru""#, r#""truex""#, r#""５""#,
];

const OTHER_OK: [&str; 10] = ["25", "-0", "1.5e3", "0", "true", "false", "null", r#""x""#, r#""\u00e9""#, r#""é""#];
const OTHER_BAD: [&str; 6] = ["01", "1.", "-", "tru", r#""\x""#, "\"a\u{1}\""];

fn scalar() -> impl Strategy<Value = String> {
    prop_oneof![
        6 => proptest::sample::select(QUOTED.to_vec()).prop_map(str::to_string),
        2 => proptest::sample::select(OTHER_OK.to_vec()).prop_map(str::to_string),
        1 => proptest::sample::select(OTHER_BAD.to_vec()).prop_map(str::to_string),
    ]
}

fn key() -> impl Strategy<Value = String> {
    proptest::sample::select(KEYS.to_vec()).prop_map(str::to_string)
}

fn value() -> impl Strategy<Value = String> {
    scalar().prop_recursive(4, 48, 5, |inner| {
        prop_oneof![
            3 => proptest::collection::vec((key(), inner.clone()), 0..5).prop_map(|kv| format!("{{{}}}", kv.into_iter().map(|(k, v)| format!("{k}:{v}")).collect::<Vec<_>>().join(","))),
            1 => proptest::collection::vec(inner, 0..4).prop_map(|v| format!("[{}]", v.join(","))),
        ]
    })
}

/// Mostly canonical in-range quoted integers, so the declared pointers often splice.
fn good_int() -> impl Strategy<Value = String> {
    prop_oneof![
        4 => proptest::sample::select(vec![r#""25""#, r#""0""#, r#""-7""#, r#""100""#, r#""3""#, r#""9007199254740991""#]).prop_map(str::to_string),
        1 => scalar(),
    ]
}

/// Objects on the declared paths: `/limit`, `/count`, `/nested/qty`, `/nested/limit`, `/a/b`, `/x~0y`, `/s~1t`, `/flag`.
fn focused() -> impl Strategy<Value = String> {
    let member = prop_oneof![
        proptest::sample::select(vec![r#""limit""#, r#""count""#, r#""x~y""#, r#""s/t""#, r#""li\u006dit""#]).prop_flat_map(|k| good_int().prop_map(move |v| format!("{k}:{v}"))),
        (good_int(), good_int(), any::<bool>()).prop_map(|(a, b, both)| if both { format!(r#""nested":{{"qty":{a},"limit":{b}}}"#) } else { format!(r#""nested":{{"qty":{a}}}"#) }),
        good_int().prop_map(|v| format!(r#""a":{{"b":{v}}}"#)),
        good_int().prop_map(|v| format!(r#""a":[{{"b":{v}}}]"#)),
        proptest::sample::select(vec![r#""true""#, r#""false""#, r#""True""#, "true"]).prop_map(|v| format!(r#""flag":{v}"#)),
    ];
    proptest::collection::vec(member, 1..6).prop_map(|m| format!("{{{}}}", m.join(",")))
}

fn body() -> impl Strategy<Value = Vec<u8>> {
    let doc = prop_oneof![
        6 => focused(),
        3 => proptest::collection::vec((key(), value()), 0..6).prop_map(|kv| format!("{{{}}}", kv.into_iter().map(|(k, v)| format!("{k} : {v}")).collect::<Vec<_>>().join(" ,"))),
        1 => (1usize..80).prop_map(|n| format!("{}{}", "[".repeat(n), "]".repeat(n))),
        1 => (55usize..70, scalar()).prop_map(|(n, s)| format!("{}{}{}", r#"{"nested":"#.repeat(n), s, "}".repeat(n))),
        1 => value(),
    ];
    // Byte-level damage: flip one byte, truncate, or append bytes (including invalid UTF-8).
    let damage = prop_oneof![
        14 => Just(None),
        1 => (any::<usize>(), any::<u8>()).prop_map(|(i, b)| Some((0u8, i, vec![b]))),
        1 => any::<usize>().prop_map(|i| Some((1u8, i, vec![]))),
        1 => proptest::sample::select(vec![vec![0xC3u8], vec![0xFF], vec![0xED, 0xA0, 0x80], vec![b' ', b'x'], vec![0xE2, 0x82, 0xAC]]).prop_map(|s| Some((2u8, 0, s))),
    ];
    (doc, damage).prop_map(|(d, dmg)| {
        let mut b = d.into_bytes();
        match dmg {
            Some((0, i, x)) if !b.is_empty() => {
                let at = i % b.len();
                b[at] = x[0];
            }
            Some((1, i, _)) if !b.is_empty() => b.truncate(i % b.len()),
            Some((2, _, x)) => b.extend_from_slice(&x),
            _ => {}
        }
        b
    })
}

#[derive(Debug, Clone)]
struct Tgt {
    pointer: &'static str,
    op: u8,
    rule: IntRule,
}

const POINTERS: [&str; 9] = ["/limit", "/count", "/nested/qty", "/a/b", "/x~0y", "/s~1t", "/nested/limit", "/a", "/flag"];

fn targets() -> impl Strategy<Value = (Vec<Tgt>, usize)> {
    let rule = prop_oneof![
        Just(IntRule::default()),
        Just(IntRule { min: 1, max: 100, int64_exact: false }),
        Just(IntRule { min: -5, max: 5, int64_exact: false }),
        Just(IntRule { min: i64::MIN, max: i64::MAX, int64_exact: true }),
        Just(IntRule { min: 0, max: MAX_SAFE_INT, int64_exact: false }),
    ];
    let max_spans = prop_oneof![2 => Just(1usize), 1 => 1usize..5];
    (proptest::sample::subsequence(POINTERS.to_vec(), 1..=4), proptest::collection::vec((0u8..8, rule), 4), max_spans).prop_map(|(ptrs, ops, max_spans)| {
        let t = ptrs.into_iter().zip(ops).map(|(p, (op, rule))| Tgt { pointer: p, op: u8::from(op == 0), rule }).collect();
        (t, max_spans)
    })
}

fn rust_answer(body: &[u8], tg: &[Tgt], max_spans: usize) -> Value {
    let mut cfg = Config::new(max_spans).expect("max_spans");
    for t in tg {
        let op = if t.op == 1 { Op::Bool } else { Op::Int(t.rule) };
        cfg.add(t.pointer, op).expect("target");
    }
    let d = plan(&cfg, body);
    match d.outcome {
        Outcome::Splice => json!({"outcome": "splice", "spans": d.splice_spans().iter().map(|(a, b)| json!([a, b])).collect::<Vec<_>>()}),
        Outcome::NoMatch => json!({"outcome": "nomatch"}),
        Outcome::Bypass(_) => json!({"outcome": "depth"}),
        Outcome::Skip(Skip::Syntax(_)) => json!({"outcome": "syntax"}),
        Outcome::Skip(Skip::DupKey) => json!({"outcome": "dup"}),
        Outcome::Skip(Skip::SpanLimit) => json!({"outcome": "spanlimit"}),
    }
}

fn b64(bytes: &[u8]) -> String {
    const A: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut s = String::new();
    for c in bytes.chunks(3) {
        let n = (u32::from(c[0]) << 16) | (u32::from(*c.get(1).unwrap_or(&0)) << 8) | u32::from(*c.get(2).unwrap_or(&0));
        for i in 0..4 {
            if i <= c.len() {
                s.push(char::from(A[((n >> (18 - 6 * i)) & 63) as usize]));
            } else {
                s.push('=');
            }
        }
    }
    s
}

#[test]
fn the_planner_agrees_with_the_python_reference_model() {
    let Some(py) = python() else {
        assert!(std::env::var_os("WG_REQUIRE_PYTHON").is_none(), "WG_REQUIRE_PYTHON is set but no Python 3 was found");
        eprintln!("skipped: no Python 3 (set WG_PYTHON)");
        return;
    };
    let mut runner = TestRunner::deterministic();
    let strat = (body(), targets());
    let cases: Vec<(Vec<u8>, Vec<Tgt>, usize)> = (0..CASES).map(|_| {
        let (b, (t, m)) = strat.new_tree(&mut runner).expect("case").current();
        (b, t, m)
    }).collect();
    let lines: Vec<String> = cases
        .iter()
        .map(|(b, t, m)| {
            let targets: Vec<Value> = t
                .iter()
                .map(|x| if x.op == 1 { json!({"pointer": x.pointer, "op": "bool"}) } else { json!({"pointer": x.pointer, "op": "int", "min": x.rule.min, "max": x.rule.max, "int64_exact": x.rule.int64_exact}) })
                .collect();
            json!({"model": "splice", "b64": b64(b), "targets": targets, "max_spans": m}).to_string()
        })
        .collect();
    let answers = ask(&py, &lines);
    assert_eq!(answers.len(), cases.len());
    let mut mismatches = Vec::new();
    let mut seen = std::collections::BTreeMap::<String, usize>::new();
    for ((b, t, m), model) in cases.iter().zip(&answers) {
        let ours = rust_answer(b, t, *m);
        *seen.entry(ours["outcome"].as_str().unwrap_or("?").to_string()).or_default() += 1;
        if &ours != model {
            mismatches.push(format!("body {:?} targets {:?} max_spans {m}: rust {ours} model {model}", String::from_utf8_lossy(b), t));
        }
    }
    assert!(mismatches.is_empty(), "{} mismatches (log them as PBT-CE entries), first: {}", mismatches.len(), mismatches.iter().take(5).cloned().collect::<Vec<_>>().join("\n"));
    eprintln!("{} cases, outcomes {seen:?}", cases.len());
    // The generator reaches every outcome.
    for o in ["splice", "nomatch", "syntax", "depth", "dup", "spanlimit"] {
        assert!(seen.get(o).copied().unwrap_or(0) >= 5, "outcome {o} too rare: {seen:?}");
    }
}
