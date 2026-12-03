//! Shared helpers and generators for the tokenizer tests.
#![allow(dead_code)]

use proptest::prelude::*;
use tokenizer::{compact_in_place, plan, Config, Decision, IntRule, Op, Tokenizer};

pub const MAX_SAFE: i64 = 9_007_199_254_740_991;

pub fn cfg(pointers: &[&str]) -> Config {
    cfg_ops(&pointers.iter().map(|p| (*p, Op::Int(IntRule::default()))).collect::<Vec<_>>(), 16)
}

pub fn cfg_ops(pointers: &[(&str, Op)], max_spans: usize) -> Config {
    let mut c = Config::new(max_spans).expect("max_spans");
    for (p, op) in pointers {
        c.add(p, *op).expect("pointer");
    }
    c
}

pub fn decide(cfg: &Config, body: &[u8]) -> Decision {
    plan(cfg, body)
}

pub fn decide_chunks(cfg: &Config, body: &[u8], cuts: &[usize]) -> Decision {
    let mut t = Tokenizer::new(cfg);
    let mut at = 0usize;
    let mut cuts: Vec<usize> = cuts.iter().map(|c| (*c).min(body.len())).collect();
    cuts.sort_unstable();
    for c in cuts {
        t.feed(&body[at..c]);
        at = c;
    }
    t.feed(&body[at..]);
    t.finish()
}

pub fn decide_bytewise(cfg: &Config, body: &[u8]) -> Decision {
    let mut t = Tokenizer::new(cfg);
    for b in body {
        t.feed(std::slice::from_ref(b));
    }
    t.finish()
}

/// Apply the decision's splice with the in-place compactor.
pub fn apply(cfg: &Config, body: &[u8]) -> (Decision, Vec<u8>) {
    let d = plan(cfg, body);
    let mut buf = body.to_vec();
    let n = compact_in_place(&mut buf, d.splice_spans()).expect("compact");
    buf.truncate(n);
    (d, buf)
}

/// Reference deletion by index, written independently of `compact_in_place`.
pub fn remove_indices(body: &[u8], spans: &[(usize, usize)]) -> Vec<u8> {
    body.iter()
        .enumerate()
        .filter(|(i, _)| !spans.iter().any(|(o, c)| i == o || i == c))
        .map(|(_, b)| *b)
        .collect()
}

// ---------------------------------------------------------------- entropy tape

/// Deterministic choices drawn from a shrinkable `Vec<u32>`.
pub struct Tape<'a> {
    v: &'a [u32],
    i: usize,
}

impl<'a> Tape<'a> {
    pub fn new(v: &'a [u32]) -> Self {
        Tape { v, i: 0 }
    }

    pub fn next(&mut self, modulus: u32) -> u32 {
        let x = self.v.get(self.i).copied().unwrap_or(0);
        self.i += 1;
        if modulus == 0 {
            0
        } else {
            x % modulus
        }
    }

    pub fn pick<'b, T>(&mut self, items: &'b [T]) -> &'b T {
        let i = self.next(items.len() as u32) as usize;
        &items[i]
    }

    pub fn chance(&mut self, one_in: u32) -> bool {
        self.next(one_in) == 0
    }
}

// ---------------------------------------------------------------- vocabulary

/// Declared pointer sets used by the generators.
pub const CONFIGS: &[&[&str]] = &[
    &["/limit"],
    &["/limit", "/a/count"],
    &["/a/b/c", "/limit", "/x/y"],
    &["/n/k1", "/n/k2"],
    &["/a/b"],
];

/// String literals (with quotes) at declared fields: eligible and ineligible lexical forms.
pub const LEXICAL: &[&str] = &[
    r#""25""#, r#""0""#, r#""1""#, r#""-1""#, r#""123456""#, r#""-0""#, r#""007""#, r#""00""#, r#""-""#, r#""""#,
    r#""+1""#, r#"" 1""#, r#""1 ""#, r#""1.0""#, r#""1e3""#, r#""0x10""#, r#""12a""#, r#""１２""#,
    r#""9007199254740991""#, r#""9007199254740992""#, r#""-9007199254740991""#, r#""-9007199254740992""#,
    r#""9223372036854775807""#, r#""9223372036854775808""#, r#""-9223372036854775808""#,
    r#""99999999999999999999""#, r#""true""#, r#""TRUE""#, r#""1_0""#, r#""\u0032\u0035""#, r#""2\u0035""#,
    r#""2\/5""#, r#""\\""#, r#""1\n""#, r#""١٢""#, r#""\ud800""#,
];

pub const NOISE_KEYS: &[&str] = &[
    "limit", "a", "b", "c", "count", "x", "y", "n", "k1", "k2", "name", "Limit", "limit ", "lim", "limits", "",
    "\\u006cimit", "li\\u006dit", "\\ud800", "\\udc00", "\\ud800limit", "e\\u0301", "\\ud83d\\ude00", "k", "\\\"limit\\\"",
];

pub const NOISE_VALUES: &[&str] = &[
    "null", "true", "false", "0", "-12", "3.5", "1e5", "-0.0", "\"text\"", "\"\\\\\"", "\"\\\"limit\\\":\\\"2\\\"\"",
    "\"\\ud83d\\ude00\"", "\"é\"", "\"\\u0000\"", "[]", "{}", "[1,2,3]", "{\"limit\":\"9\"}", "[{\"limit\":\"9\"}]",
    "{\"a\":{\"b\":\"4\"}}", "\"25\"",
];

fn key_src(t: &mut Tape, token: &str) -> String {
    let mode = t.next(4);
    let mut out = String::from("\"");
    for (i, ch) in token.chars().enumerate() {
        let escape = match mode {
            0 => false,
            1 => true,
            2 => i == 0,
            _ => t.chance(2),
        };
        if escape && ch.is_ascii_alphanumeric() {
            out.push_str(&format!("\\u{:04x}", ch as u32));
        } else {
            out.push(ch);
        }
    }
    out.push('"');
    out
}

fn ws(t: &mut Tape) -> &'static str {
    *t.pick(&["", "", " ", "\n", "\t ", "\r\n  "])
}

fn noise_value(t: &mut Tape, depth: u32) -> String {
    if depth < 3 && t.chance(6) {
        let n = t.next(3);
        let members: Vec<String> = (0..n)
            .map(|_| {
                let k = *t.pick(NOISE_KEYS);
                format!("\"{}\":{}", k, noise_value(t, depth + 1))
            })
            .collect();
        return format!("{{{}}}", members.join(","));
    }
    t.pick(NOISE_VALUES).to_string()
}

fn build_object(t: &mut Tape, paths: &[Vec<String>]) -> String {
    let mut heads: Vec<String> = Vec::new();
    for p in paths {
        if let Some(h) = p.first() {
            if !heads.contains(h) {
                heads.push(h.clone());
            }
        }
    }
    let mut members: Vec<String> = Vec::new();
    for _ in 0..t.next(3) {
        let k = *t.pick(NOISE_KEYS);
        members.push(format!("\"{}\":{}", k, noise_value(t, 1)));
    }
    for h in &heads {
        let rests: Vec<Vec<String>> = paths
            .iter()
            .filter(|p| p.first() == Some(h))
            .map(|p| p[1..].to_vec())
            .collect();
        let leaf = rests.iter().any(|r| r.is_empty());
        let mut value = if leaf {
            t.pick(LEXICAL).to_string()
        } else {
            build_object(t, &rests)
        };
        let variant = t.next(12);
        let mut duplicate = None;
        match variant {
            0 => value = format!("[{value}]"),
            1 => duplicate = Some(if leaf { t.pick(LEXICAL).to_string() } else { "{}".to_string() }),
            2 => value = t.pick(NOISE_VALUES).to_string(),
            _ => {}
        }
        members.push(format!("{}:{}", key_src(t, h), value));
        if let Some(d) = duplicate {
            members.push(format!("{}:{}", key_src(t, h), d));
        }
    }
    for _ in 0..t.next(3) {
        let k = *t.pick(NOISE_KEYS);
        members.push(format!("\"{}\":{}", k, noise_value(t, 1)));
    }
    // light shuffle: rotate by a tape-chosen amount
    if !members.is_empty() {
        let r = t.next(members.len() as u32) as usize;
        members.rotate_left(r);
    }
    let sep = format!(",{}", ws(t));
    format!("{{{}{}{}}}", ws(t), members.join(&sep), ws(t))
}

/// A document shaped around `pointers`, with decoys, duplicates, escaped keys and noise.
pub fn doc_from_tape(pointers: &[&str], tape: &[u32]) -> String {
    let mut t = Tape::new(tape);
    let paths: Vec<Vec<String>> = pointers
        .iter()
        .map(|p| p.split('/').skip(1).map(|s| s.to_string()).collect())
        .collect();
    let body = build_object(&mut t, &paths);
    match t.next(40) {
        0 => format!("[{body}]"),
        1 => format!("{body} "),
        2 => format!(" \n{body}\r\n"),
        _ => body,
    }
}

pub fn config_index() -> impl Strategy<Value = usize> {
    0..CONFIGS.len()
}

pub fn tape() -> impl Strategy<Value = Vec<u32>> {
    prop::collection::vec(any::<u32>(), 0..120)
}

/// A (config index, document) pair.
pub fn targeted() -> impl Strategy<Value = (usize, String)> {
    (config_index(), tape()).prop_map(|(ci, tp)| (ci, doc_from_tape(CONFIGS[ci], &tp)))
}

/// Arbitrary structured JSON source, not tied to any pointer.
pub fn json_src() -> impl Strategy<Value = String> {
    let leaf = prop_oneof![
        Just("null".to_string()),
        Just("true".to_string()),
        Just("false".to_string()),
        (-1000i64..1000).prop_map(|n| n.to_string()),
        Just("1.5e-3".to_string()),
        "[ -~]{0,8}".prop_map(|s| serde_json::to_string(&s).unwrap()),
        prop::sample::select(LEXICAL).prop_map(|s| s.to_string()),
    ];
    leaf.prop_recursive(5, 48, 6, |inner| {
        prop_oneof![
            prop::collection::vec(inner.clone(), 0..5).prop_map(|v| format!("[{}]", v.join(","))),
            prop::collection::vec((prop::sample::select(NOISE_KEYS), inner), 0..5)
                .prop_map(|v| format!("{{{}}}", v.iter().map(|(k, x)| format!("\"{k}\":{x}")).collect::<Vec<_>>().join(","))),
        ]
    })
}

/// Valid or near-valid bytes: a document with a few byte-level edits.
pub fn edited(doc: String, edits: Vec<(usize, u8, u8)>) -> Vec<u8> {
    let mut b = doc.into_bytes();
    for (pos, kind, val) in edits {
        if b.is_empty() {
            b.push(val);
            continue;
        }
        let i = pos % b.len();
        match kind % 3 {
            0 => b[i] = val,
            1 => b.insert(i, val),
            _ => {
                b.remove(i);
            }
        }
    }
    b
}

pub fn edits() -> impl Strategy<Value = Vec<(usize, u8, u8)>> {
    prop::collection::vec((any::<usize>(), any::<u8>(), any::<u8>()), 0..4)
}

/// Document bytes from any generator family.
pub fn any_body() -> impl Strategy<Value = (usize, Vec<u8>)> {
    prop_oneof![
        3 => targeted().prop_map(|(ci, d)| (ci, d.into_bytes())),
        2 => (config_index(), json_src()).prop_map(|(ci, d)| (ci, d.into_bytes())),
        2 => (targeted(), edits()).prop_map(|((ci, d), e)| (ci, edited(d, e))),
        1 => (config_index(), prop::collection::vec(any::<u8>(), 0..300)),
        1 => (config_index(), prop::collection::vec(prop::sample::select(b"{}[]\":,\\u0123 -.eE\nxtrufalsn".to_vec()), 0..120)),
    ]
}
