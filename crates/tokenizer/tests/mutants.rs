//! Oracle mutation testing and the seeded counterexamples (design §6.9; task 6, task 7).
//!
//! Each mutant is a deliberately wrong implementation that lives only in this test file. The
//! differential properties must reject every one of them; a surviving mutant fails this file.
//! The shrunk inputs below are produced with a fixed seed, are pinned here, and are recorded in
//! `docs/PBT-COUNTEREXAMPLES.md` as `seeded-fault` entries (never organic findings).
mod common;

use common::*;
use proptest::prelude::*;
use proptest::test_runner::{Config as PtConfig, RngAlgorithm, TestError, TestRng, TestRunner};
use serde_json::Value;
use tokenizer::{compact_in_place, length_after_splice, plan};

/// Seed of the recorded runs (`seed: <u64>` in the register; repeated into the 32-byte ChaCha seed).
pub const SEED: u64 = 20_261_203;

fn runner() -> TestRunner {
    let mut seed = [0u8; 32];
    for chunk in seed.chunks_mut(8) {
        chunk.copy_from_slice(&SEED.to_le_bytes());
    }
    let config = PtConfig { cases: 4000, max_shrink_iters: 20_000, failure_persistence: None, ..PtConfig::default() };
    TestRunner::new_with_rng(config, TestRng::from_seed(RngAlgorithm::ChaCha, &seed))
}

/// Run `prop` over `strategy`; return the shrunk failing input and the reason, if any.
fn find_counterexample<S>(strategy: S, prop: impl Fn(&S::Value) -> Result<(), String>) -> Option<(S::Value, String)>
where
    S: Strategy,
    S::Value: Clone + std::fmt::Debug,
{
    match runner().run(&strategy, |v| prop(&v).map_err(|e| TestCaseError::fail(e))) {
        Ok(()) => None,
        Err(TestError::Fail(reason, value)) => Some((value, reason.message().to_string())),
        Err(TestError::Abort(r)) => panic!("aborted: {r}"),
    }
}

// ---------------------------------------------------------------- mutant 1: backslash parity

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum EscapeMode {
    Correct,
    /// Treats a quote as escaped whenever the byte before it is a backslash (no parity), PBT candidate #1.
    PrevByteBackslash,
}

/// A small planner for flat objects: top-level `"limit":"<digits>"` only. `Correct` handles escapes properly.
fn mini_plan(body: &[u8], mode: EscapeMode) -> Vec<(usize, usize)> {
    #[derive(Clone, Copy, PartialEq)]
    enum Tok {
        Str(usize, usize),
        Punct(u8),
        Other,
    }
    let n = body.len();
    let mut toks = Vec::new();
    let mut i = 0usize;
    while i < n {
        let c = body[i];
        match c {
            b'"' => {
                let start = i;
                i += 1;
                loop {
                    if i >= n {
                        return Vec::new(); // unterminated in the mutant's view: it plans nothing
                    }
                    let c = body[i];
                    if c == b'\\' && mode == EscapeMode::Correct {
                        i += 2;
                        continue;
                    }
                    if c == b'"' {
                        if mode == EscapeMode::PrevByteBackslash && body[i - 1] == b'\\' {
                            i += 1;
                            continue;
                        }
                        break;
                    }
                    i += 1;
                }
                toks.push(Tok::Str(start, i));
                i += 1;
            }
            b'{' | b'}' | b'[' | b']' | b':' | b',' => {
                toks.push(Tok::Punct(c));
                i += 1;
            }
            b' ' | b'\t' | b'\n' | b'\r' => i += 1,
            _ => {
                while i < n && !matches!(body[i], b'{' | b'}' | b'[' | b']' | b':' | b',' | b' ' | b'"') {
                    i += 1;
                }
                toks.push(Tok::Other);
            }
        }
    }
    let mut spans = Vec::new();
    let mut depth = 0i32;
    for w in 0..toks.len() {
        match toks[w] {
            Tok::Punct(b'{') | Tok::Punct(b'[') => depth += 1,
            Tok::Punct(b'}') | Tok::Punct(b']') => depth -= 1,
            Tok::Str(ks, ke) if depth == 1 && body[ks + 1..ke] == *b"limit" => {
                if let (Some(Tok::Punct(b':')), Some(Tok::Str(vs, ve))) = (toks.get(w + 1), toks.get(w + 2)) {
                    let inner = &body[vs + 1..*ve];
                    let digits = !inner.is_empty() && inner.len() <= 15 && inner.iter().all(u8::is_ascii_digit);
                    if digits && (inner.len() == 1 || inner[0] != b'0') {
                        spans.push((*vs, *ve));
                    }
                }
            }
            _ => {}
        }
    }
    spans
}

/// Flat documents with exactly one `limit` member and escape-heavy string values.
fn flat_doc(tape: &[u32]) -> String {
    let mut t = Tape::new(tape);
    const VALUES: &[&str] = &[
        r#""x""#, r#""\\""#, r#""\\\\""#, r#""\"""#, r#""\\\"""#, r#""a\nb""#, r#""\u0041""#, r#""""#, "12", "null", "true", r#""\"limit\":\"2\"""#,
    ];
    const KEYS: &[&str] = &["a", "b", "n", "name"];
    let mut members: Vec<String> = (0..t.next(4)).map(|_| format!("\"{}\":{}", t.pick(KEYS), t.pick(VALUES))).collect();
    let digits = ["1", "25", "0", "40", "7"];
    let at = t.next(members.len() as u32 + 1) as usize;
    members.insert(at, format!("\"limit\":\"{}\"", t.pick(&digits)));
    format!("{{{}}}", members.join(","))
}

fn flat_strategy() -> impl Strategy<Value = String> {
    prop::collection::vec(any::<u32>(), 0..40).prop_map(|t| flat_doc(&t))
}

fn mini_vs_production(doc: &String, mode: EscapeMode) -> Result<(), String> {
    let c = cfg(&["/limit"]);
    let production = plan(&c, doc.as_bytes());
    let mini = mini_plan(doc.as_bytes(), mode);
    if production.splice_spans() == mini.as_slice() {
        Ok(())
    } else {
        Err(format!("spans differ: production {:?}, {:?} {:?}", production.splice_spans(), mode, mini))
    }
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(1500))]

    /// Control: the correct mini planner agrees with the production tokenizer on the flat domain,
    /// so the seeded counterexample below is caused by the fault and nothing else.
    #[test]
    fn correct_mini_planner_agrees(doc in flat_strategy()) {
        prop_assert_eq!(mini_vs_production(&doc, EscapeMode::Correct), Ok(()));
    }
}

#[test]
fn mutant_prev_byte_backslash_is_rejected() {
    let found = find_counterexample(flat_strategy(), |d| mini_vs_production(d, EscapeMode::PrevByteBackslash));
    let (doc, why) = found.expect("the differential must reject the backslash-parity mutant");
    println!("CE-1 shrunk input: {doc}\n  reason: {why}");
    assert_eq!(doc, CE1_INPUT, "pinned counterexample changed; update docs/PBT-COUNTEREXAMPLES.md too");
}

// ---------------------------------------------------------------- mutant 2: off-by-one splice

/// Production spans shifted by one byte: deletes the first byte of the value and the byte after the token.
fn off_by_one_check(doc: &String) -> Result<(), String> {
    let c = cfg(&["/limit"]);
    let d = plan(&c, doc.as_bytes());
    if d.splice_spans().is_empty() {
        return Ok(());
    }
    let shifted: Vec<(usize, usize)> = d.splice_spans().iter().map(|(o, c)| (o + 1, c + 1)).collect();
    let mut buf = doc.as_bytes().to_vec();
    match compact_in_place(&mut buf, &shifted) {
        Err(e) => Err(format!("off-by-one splice refused by the quote check: {e:?}")),
        Ok(n) => {
            buf.truncate(n);
            let expected = remove_indices(doc.as_bytes(), d.splice_spans());
            if buf == expected {
                Ok(())
            } else {
                Err(format!("off-by-one splice output differs: {}", String::from_utf8_lossy(&buf)))
            }
        }
    }
}

#[test]
fn mutant_off_by_one_splice_is_rejected() {
    let strategy = tape().prop_map(|t| doc_from_tape(CONFIGS[0], &t));
    let (doc, why) = find_counterexample(strategy, off_by_one_check).expect("the differential must reject the off-by-one mutant");
    println!("CE-2 shrunk input: {doc}\n  reason: {why}");
    assert_eq!(doc, CE2_INPUT, "pinned counterexample changed; update docs/PBT-COUNTEREXAMPLES.md too");
}

/// Same mutant, caught by the value-preservation property too (serde view), not only by the byte check.
#[test]
fn off_by_one_output_would_not_preserve_values() {
    let body = br#"{"limit":"25"}"#;
    let d = plan(&cfg(&["/limit"]), body);
    let (o, c) = d.splice_spans()[0];
    let mut wrong = body.to_vec();
    wrong.remove(c + 1);
    wrong.remove(o + 1);
    assert!(serde_json::from_slice::<Value>(&wrong).is_err());
}

// ---------------------------------------------------------------- mutant 3: stale content-length

fn stale_length_check(doc: &String) -> Result<(), String> {
    let c = cfg(&["/limit"]);
    let (d, out) = apply(&c, doc.as_bytes());
    let stale = doc.len(); // the mutant forwards the original content-length
    let correct = length_after_splice(doc.len(), d.splice_spans());
    if correct != out.len() {
        return Err("length helper disagrees with the real output".into());
    }
    if stale == out.len() {
        Ok(())
    } else {
        Err(format!("content-length {stale} != body length {}", out.len()))
    }
}

#[test]
fn mutant_stale_content_length_is_rejected() {
    let strategy = tape().prop_map(|t| doc_from_tape(CONFIGS[0], &t));
    let (doc, why) = find_counterexample(strategy, stale_length_check).expect("the differential must reject the stale content-length mutant");
    println!("CE-3 shrunk input: {doc}\n  reason: {why}");
    assert_eq!(doc, CE3_INPUT, "pinned counterexample changed; update docs/PBT-COUNTEREXAMPLES.md too");
}

// ---------------------------------------------------------------- pinned shrunk inputs (seed = SEED)

/// PBT-CE-001: backslash parity (candidate #1). The mutant mistakes the closing quote of `"\\"` for an escaped one.
const CE1_INPUT: &str = r#"{"limit":"1","a":"\\"}"#;
/// PBT-CE-002: off-by-one splice. Note the trailing space: it is part of the shrunk input.
const CE2_INPUT: &str = "{\"a\":{},\"limit\":\"9007199254740991\"} ";
/// PBT-CE-003: stale content-length (candidate #6). Same shrunk input as CE-2.
const CE3_INPUT: &str = "{\"a\":{},\"limit\":\"9007199254740991\"} ";
