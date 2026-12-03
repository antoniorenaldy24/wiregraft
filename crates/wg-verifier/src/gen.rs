//! Generators (REQ-V-01, REQ-V-04, REQ-V-02.3): `Gen_iid` from the route schema, `Gen_directed` with the
//! edge cases of §6.3 and §6.5, and the corpus with its provenance and hash.
//!
//! Only `Gen_iid` supports the 95% bound (§6.4). Directed and corpus cases are counted without a bound.

use graft_ir::sha256_hex;
use serde_json::{json, Map, Number, Value};

use crate::error::VerifyError;
use crate::model::BlockTrigger;
use crate::rng::Rng;
use crate::schema::{Node, RouteSchema, Ty};

/// The 2^53 - 1 limit of JSON numbers in most parsers.
pub const MAX_SAFE: i64 = 9_007_199_254_740_991;

/// The edge values REQ-V-02.3 requires in every directed set, whatever the schema `format` says.
pub const INT_EDGES: [&str; 5] = ["2147483647", "2147483648", "-2147483649", "9007199254740991", "9007199254740992"];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Kind {
    /// Type-valid, nothing for the graft to do.
    Healthy,
    /// Contains lexical values the graft may fix.
    Drift,
    /// Should trip a Block trigger (the oracle decides, mutants may no longer match).
    Poison,
    /// Close to a trigger or an edge but must pass through.
    NearMiss,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Case {
    pub kind: Kind,
    pub body: Vec<u8>,
    /// Extra request headers (for example `content-encoding`).
    pub headers: Vec<(String, String)>,
    /// Well-formed JSON from the generator itself (no duplicate keys or escapes in keys): the full
    /// value oracle applies. Directed edge cases are not clean.
    pub clean: bool,
    /// Valid for the route schema apart from the lexical value under test, so a backend should accept
    /// the graft's output (I-14 (b) only uses these).
    pub valid_shape: bool,
    pub label: String,
}

impl Case {
    fn shaped(mut self) -> Case {
        self.valid_shape = true;
        self
    }

    fn new(kind: Kind, body: Vec<u8>, clean: bool, label: impl Into<String>) -> Case {
        Case { kind, body, headers: Vec::new(), clean, valid_shape: false, label: label.into() }
    }
}

/// What the generators need to know about the graft.
#[derive(Debug, Clone)]
pub struct GenSpec {
    pub schema: RouteSchema,
    /// Normalize: declared pointers.
    pub pointers: Vec<String>,
    pub max_spans: usize,
    /// Block: the trigger.
    pub trigger: Option<BlockTrigger>,
}

pub fn gen_value(node: &Node, rng: &mut Rng, depth: u32) -> Value {
    if node.nullable && rng.chance(1, 12) {
        return Value::Null;
    }
    if let Some(e) = &node.enum_values {
        if let Some(v) = rng.pick(e) {
            return v.clone();
        }
    }
    match node.ty {
        Ty::Boolean => Value::Bool(rng.chance(1, 2)),
        Ty::Integer => {
            let (lo, hi) = node.int_bounds();
            let (lo, hi) = (lo.max(-MAX_SAFE), hi.min(MAX_SAFE));
            if lo > hi {
                return json!(lo);
            }
            let v = if rng.chance(1, 2) {
                rng.range_i128(i128::from(lo.max(-1000)), i128::from(hi.min(1000)).max(i128::from(lo.max(-1000))))
            } else {
                rng.range_i128(i128::from(lo), i128::from(hi))
            };
            let v = v.clamp(i128::from(lo), i128::from(hi));
            json!(i64::try_from(v).unwrap_or(lo))
        }
        Ty::Number => {
            let lo = node.fmin.unwrap_or(-1000.0);
            let hi = node.fmax.unwrap_or(1000.0).max(lo);
            let f = lo + (hi - lo) * (rng.below(1_000_001) as f64 / 1_000_000.0);
            Number::from_f64(f).map_or(Value::Null, Value::Number)
        }
        Ty::String => Value::String(gen_string(node, rng)),
        Ty::Array => {
            let lo = node.min_items.unwrap_or(0);
            let hi = node.max_items.unwrap_or(lo.saturating_add(3)).max(lo);
            let n = if depth > 5 { lo } else { rng.range_usize(lo, hi.min(lo.saturating_add(4))) };
            match &node.items {
                Some(i) => Value::Array((0..n).map(|_| gen_value(i, rng, depth + 1)).collect()),
                None => Value::Array(Vec::new()),
            }
        }
        Ty::Object => {
            let mut m = Map::new();
            for (k, child) in &node.props {
                if child.read_only {
                    continue;
                }
                if node.required.contains(k) || (depth <= 5 && rng.chance(7, 10)) {
                    m.insert(k.clone(), gen_value(child, rng, depth + 1));
                }
            }
            if node.additional && depth <= 5 && rng.chance(1, 5) {
                m.insert("x_extra".into(), json!(rng.below(100)));
            }
            Value::Object(m)
        }
    }
}

fn gen_string(node: &Node, rng: &mut Rng) -> String {
    match node.format.as_deref() {
        Some("date-time") => {
            return format!(
                "20{:02}-{:02}-{:02}T{:02}:{:02}:{:02}Z",
                rng.below(40),
                rng.range_usize(1, 12),
                rng.range_usize(1, 28),
                rng.below(24),
                rng.below(60),
                rng.below(60)
            )
        }
        Some("date") => return format!("20{:02}-{:02}-{:02}", rng.below(40), rng.range_usize(1, 12), rng.range_usize(1, 28)),
        Some("uuid") => {
            let h = |r: &mut Rng, n: usize| (0..n).map(|_| format!("{:x}", r.below(16))).collect::<String>();
            return format!("{}-{}-{}-{}-{}", h(rng, 8), h(rng, 4), h(rng, 4), h(rng, 4), h(rng, 12));
        }
        _ => {}
    }
    const ALPHABET: [char; 16] = ['a', 'b', 'c', 'X', 'Y', 'Z', '0', '1', '9', ' ', '_', '-', '"', '\\', 'é', '€'];
    let lo = node.min_len.unwrap_or(0);
    let hi = node.max_len.unwrap_or(12).max(lo);
    let n = rng.range_usize(lo, hi.min(lo.saturating_add(16)));
    (0..n).map(|_| rng.pick(&ALPHABET).copied().unwrap_or('a')).collect()
}

fn decode_token(t: &str) -> String {
    t.replace("~1", "/").replace("~0", "~")
}

/// Make sure the pointer exists, generating missing parents from the schema.
fn set_at(node: &Node, value: &mut Value, tokens: &[String], rng: &mut Rng) {
    let Some((first, rest)) = tokens.split_first() else { return };
    if !value.is_object() {
        *value = Value::Object(Map::new());
    }
    let Some(child) = node.props.get(first) else { return };
    if let Value::Object(m) = value {
        let slot = m.entry(first.clone()).or_insert_with(|| gen_value(child, rng, 1));
        set_at(child, slot, rest, rng);
    }
}

fn serialize(v: &Value, rng: &mut Rng) -> Vec<u8> {
    let mut out = if rng.chance(1, 2) { serde_json::to_vec(v) } else { serde_json::to_vec_pretty(v) }.unwrap_or_default();
    if rng.chance(1, 4) {
        out.push(b'\n');
    }
    out
}

fn tokens_of(pointer: &str) -> Vec<String> {
    pointer.strip_prefix('/').map(|r| r.split('/').map(decode_token).collect()).unwrap_or_default()
}

/// One independent case from the route schema (`Gen_iid`).
pub fn gen_iid(spec: &GenSpec, rng: &mut Rng) -> Case {
    let mut v = gen_value(&spec.schema.request, rng, 0);
    if !v.is_object() {
        v = Value::Object(Map::new());
    }
    if spec.trigger.is_some() {
        // Block: a poison mutant now and then, healthy otherwise.
        if rng.chance(1, 4) {
            let poison = gen_directed(spec).into_iter().filter(|c| c.kind == Kind::Poison).collect::<Vec<_>>();
            if let Some(p) = rng.pick(&poison) {
                let mut c = p.clone();
                c.body = mutate_bytes(&c.body, rng);
                c.clean = false;
                c.label = format!("mutant of {}", p.label);
                return c;
            }
        }
        return Case::new(Kind::Healthy, serialize(&v, rng), true, "iid healthy").shaped();
    }
    let mut drifted = 0usize;
    for p in &spec.pointers {
        set_at(&spec.schema.request, &mut v, &tokens_of(p), rng);
    }
    for p in &spec.pointers {
        if drifted < spec.max_spans && rng.chance(1, 2) {
            if let Some(slot) = v.pointer_mut(p) {
                if let Value::Number(n) = slot {
                    *slot = Value::String(n.to_string());
                    drifted += 1;
                }
            }
        }
    }
    let kind = if drifted > 0 { Kind::Drift } else { Kind::Healthy };
    Case::new(kind, serialize(&v, rng), true, "iid").shaped()
}

fn mutate_bytes(b: &[u8], rng: &mut Rng) -> Vec<u8> {
    let mut out = b.to_vec();
    for _ in 0..rng.range_usize(1, 3) {
        match rng.below(3) {
            0 if !out.is_empty() => {
                let i = rng.below(out.len() as u64) as usize;
                out.remove(i);
            }
            1 => {
                let i = rng.below(out.len() as u64 + 1) as usize;
                let byte = rng.pick(&[b' ', b'a', 0xff, b'"', b'{', b'0', 0x00]).copied().unwrap_or(b' ');
                out.insert(i, byte);
            }
            _ => {
                if !out.is_empty() {
                    let i = rng.below(out.len() as u64) as usize;
                    if let Some(x) = out.get_mut(i) {
                        *x ^= 1 << rng.below(8);
                    }
                }
            }
        }
    }
    out
}

fn esc_key(k: &str) -> String {
    k.replace('\\', "\\\\").replace('"', "\\\"")
}

/// `{"t1":{"t2":<leaf>}}` with `leaf` inserted raw.
fn nested_doc(tokens: &[String], leaf: &str) -> String {
    let mut s = leaf.to_string();
    for t in tokens.iter().rev() {
        s = format!("{{\"{}\":{}}}", esc_key(t), s);
    }
    s
}

fn nested_arrays(depth: usize, inner: &str) -> String {
    format!("{}{}{}", "[".repeat(depth), inner, "]".repeat(depth))
}

/// A request body valid for the route schema except for the raw `leaf` placed at pointer `p`.
fn leaf_case(spec: &GenSpec, p: &str, tokens: &[String], kind: Kind, leaf: &str, label: String) -> Case {
    const PLACEHOLDER: &str = "\"__WG_LEAF__\"";
    let mut rng = Rng::new(7);
    let mut base = gen_value(&spec.schema.request, &mut rng, 0);
    if !base.is_object() {
        base = Value::Object(Map::new());
    }
    set_at(&spec.schema.request, &mut base, tokens, &mut rng);
    if let Some(slot) = base.pointer_mut(p) {
        *slot = Value::String("__WG_LEAF__".into());
        if let Ok(text) = serde_json::to_string(&base) {
            return Case::new(kind, text.replacen(PLACEHOLDER, leaf, 1).into_bytes(), false, label).shaped();
        }
    }
    Case::new(kind, nested_doc(tokens, leaf).into_bytes(), false, label)
}

/// The deterministic directed set. Always includes the int32/int64 edges (REQ-V-02.3).
pub fn gen_directed(spec: &GenSpec) -> Vec<Case> {
    let mut out: Vec<Case> = Vec::new();
    let mut base_rng = Rng::new(0x0D1E_C7ED);
    let mut base = gen_value(&spec.schema.request, &mut base_rng, 0);
    if !base.is_object() {
        base = Value::Object(Map::new());
    }
    out.push(Case::new(Kind::Healthy, serde_json::to_vec(&base).unwrap_or_default(), true, "base healthy"));

    if let Some(t) = &spec.trigger {
        directed_block(spec, t, &mut out);
        return out;
    }
    for p in &spec.pointers {
        let tokens = tokens_of(p);
        let first = tokens.first().cloned().unwrap_or_else(|| "k".into());
        // Integer edges, quoted (drift) and bare (healthy), whatever the schema format says.
        for e in INT_EDGES {
            out.push(leaf_case(spec, p, &tokens, Kind::Drift, &format!("\"{e}\""), format!("edge quoted {e}")));
            out.push(leaf_case(spec, p, &tokens, Kind::Healthy, e, format!("edge bare {e}")));
        }
        for lex in ["0", "-0", "007", "-", "+5", " 5", "5 ", "1.0", "1e3", "", "-1", "12345678901234567890", "٣"] {
            out.push(leaf_case(spec, p, &tokens, Kind::Drift, &format!("\"{lex}\""), format!("lexical {lex:?}")));
        }
        for leaf in ["null", "true", "1.5", "NaN", "Infinity", "-Infinity", "1e400", "[]", "{}", "\"\"", "\"abc\""] {
            out.push(leaf_case(spec, p, &tokens, Kind::NearMiss, leaf, format!("leaf {leaf}")));
        }
        // Escaped token content: must not be transformed.
        out.push(leaf_case(spec, p, &tokens, Kind::Drift, "\"\\u0032\\u0035\"", "escaped token content".into()));
        out.push(leaf_case(spec, p, &tokens, Kind::Drift, "\"2\\n5\"", "escape inside token".into()));
        out.push(leaf_case(spec, p, &tokens, Kind::Drift, &format!("\"{}\"", "9".repeat(400)), "huge integer string".into()));
        // Duplicate keys on a declared pointer.
        let (head, last) = match tokens.split_last() {
            Some((l, h)) => (h.to_vec(), l.clone()),
            None => (Vec::new(), first.clone()),
        };
        let dup_inner = format!("{{\"{k}\":\"1\",\"{k}\":\"2\"}}", k = esc_key(&last));
        out.push(Case::new(Kind::Drift, nested_doc(&head, &dup_inner).into_bytes(), false, "duplicate key"));
        let dup2 = format!("{{\"{k}\":\"1\",\"{k}\":2}}", k = esc_key(&last));
        out.push(Case::new(Kind::Drift, nested_doc(&head, &dup2).into_bytes(), false, "duplicate key, second bare"));
        // Escaped key: `"\u006cimit"` for `limit`.
        let escaped: String = last.chars().enumerate().map(|(i, c)| if i == 0 { format!("\\u{:04x}", c as u32) } else { c.to_string() }).collect();
        out.push(Case::new(Kind::Drift, nested_doc(&head, &format!("{{\"{escaped}\":\"7\"}}")).into_bytes(), false, "escaped key"));
        // Key text inside a string value, and backslash parity.
        let decoy = format!("{{\"n\":\"\\\"{k}\\\":\\\"2\\\"\",\"{k}\":\"1\"}}", k = esc_key(&last));
        out.push(Case::new(Kind::Drift, nested_doc(&head, &decoy).into_bytes(), false, "key text inside a string value"));
        let parity = format!("{{\"a\":\"\\\\\",\"{k}\":\"1\"}}", k = esc_key(&last));
        out.push(Case::new(Kind::Drift, nested_doc(&head, &parity).into_bytes(), false, "backslash parity"));
        // 64 and 65 byte keys sharing a prefix with the pointer token.
        for n in [63usize, 64, 65] {
            let long: String = last.chars().chain(std::iter::repeat('a')).take(n).collect();
            let doc = format!("{{\"{long}\":\"5\",\"{k}\":\"6\"}}", k = esc_key(&last));
            out.push(Case::new(Kind::Drift, nested_doc(&head, &doc).into_bytes(), false, format!("{n}-byte key with shared prefix")));
        }
        // Lone surrogate in a key and in the value.
        out.push(Case::new(Kind::Drift, nested_doc(&head, &format!("{{\"\\ud800{k}\":\"5\",\"{k}\":\"6\"}}", k = esc_key(&last))).into_bytes(), false, "lone surrogate in key"));
        out.push(Case::new(Kind::Drift, nested_doc(&tokens, "\"\\ud800\"").into_bytes(), false, "lone surrogate in value"));
        // Depth around the limit of 64 (the target stays at its own depth, so only wrapping is tested).
        for d in [62usize, 63, 64, 65, 300] {
            let inner = nested_doc(&tokens, "\"5\"");
            out.push(Case::new(Kind::Drift, format!("{{\"deep\":{},\"pad\":1,\"t\":{inner}}}", nested_arrays(d, "1")).into_bytes(), false, format!("depth {d} sibling")));
            out.push(Case::new(Kind::Drift, nested_arrays(d, &inner).into_bytes(), false, format!("depth {d} wrapper")));
        }
        // Encodings and framing of the document itself.
        let doc = nested_doc(&tokens, "\"25\"");
        let mut bom = vec![0xEF, 0xBB, 0xBF];
        bom.extend_from_slice(doc.as_bytes());
        out.push(Case::new(Kind::Drift, bom, false, "UTF-8 BOM"));
        out.push(Case::new(Kind::Drift, doc.encode_utf16().flat_map(u16::to_le_bytes).collect(), false, "UTF-16LE"));
        out.push(Case::new(Kind::Drift, doc.encode_utf16().flat_map(u16::to_be_bytes).collect(), false, "UTF-16BE"));
        out.push(Case::new(Kind::Drift, doc.chars().flat_map(|c| (c as u32).to_le_bytes()).collect(), false, "UTF-32LE"));
        out.push(Case::new(Kind::Drift, format!("{doc}x").into_bytes(), false, "trailing garbage"));
        out.push(Case::new(Kind::Drift, format!("{doc} \n\t ").into_bytes(), false, "trailing whitespace"));
        out.push(Case::new(Kind::Drift, doc.as_bytes().iter().take(doc.len().saturating_sub(1)).copied().collect(), false, "truncated"));
        out.push(Case::new(Kind::Drift, format!("[{doc}]").into_bytes(), false, "top-level array"));
    }
    for body in ["", " ", "null", "5", "\"25\"", "[]", "{}", "\u{1}"] {
        out.push(Case::new(Kind::NearMiss, body.as_bytes().to_vec(), false, format!("body {body:?}")));
    }
    out.push(Case::new(Kind::NearMiss, vec![0xff, 0xfe, 0xfd], false, "invalid UTF-8"));
    out.push(Case::new(Kind::NearMiss, b"{\"a\":\"\xc3\"}".to_vec(), false, "truncated UTF-8"));
    out
}

/// A compact request body valid for the route schema.
fn valid_doc(spec: &GenSpec) -> String {
    let mut rng = Rng::new(7);
    let mut v = gen_value(&spec.schema.request, &mut rng, 0);
    if !v.is_object() {
        v = Value::Object(Map::new());
    }
    serde_json::to_string(&v).unwrap_or_else(|_| "{}".into())
}

fn directed_block(spec: &GenSpec, t: &BlockTrigger, out: &mut Vec<Case>) {
    fn add(out: &mut Vec<Case>, kind: Kind, body: Vec<u8>, label: &str) {
        out.push(Case::new(kind, body, false, label));
    }
    match t.kind.as_str() {
        "invalid_utf8" => {
            add(out, Kind::Poison, b"{\"a\":\"\xff\"}".to_vec(), "0xff in a string");
            add(out, Kind::Poison, b"{\"a\":\"\xc3\"}".to_vec(), "truncated sequence");
            add(out, Kind::Poison, b"{\"a\":\"\xc0\xaf\"}".to_vec(), "overlong");
            add(out, Kind::Poison, b"{\"a\":\"\xed\xa0\x80\"}".to_vec(), "encoded surrogate");
            add(out, Kind::NearMiss, "{\"a\":\"é€😀\"}".as_bytes().to_vec(), "valid multibyte");
            add(out, Kind::NearMiss, b"{\"a\":\"\\u00ff\"}".to_vec(), "escaped U+00FF is ASCII text");
        }
        "json_syntax_error" => {
            for (b, l) in [("{", "unterminated"), ("{\"a\":}", "missing value"), ("[1,]", "trailing comma"), ("{\"a\":1}}", "extra close"), ("", "empty"), ("nul", "truncated literal"), ("{'a':1}", "single quotes"), ("{\"a\":01}", "leading zero")] {
                add(out, Kind::Poison, b.as_bytes().to_vec(), l);
            }
            for (b, l) in [("{}", "empty object"), ("[]", "empty array"), ("{\"a\": [1, 2]}", "valid"), (" {} ", "whitespace"), ("null", "null")] {
                add(out, Kind::NearMiss, b.as_bytes().to_vec(), l);
            }
        }
        "string_contains_nul" => {
            let ptr = t.pointer.clone().unwrap_or_else(|| "/name".into());
            let tokens = tokens_of(&ptr);
            for (kind, leaf, label) in [
                (Kind::Poison, "\"a\\u0000b\"", "NUL at the pointer"),
                (Kind::Poison, "\"\\u0000\"", "only a NUL"),
                (Kind::NearMiss, "\"a\\\\u0000b\"", "escaped backslash then u0000 text"),
                (Kind::NearMiss, "\"ab\"", "no NUL"),
            ] {
                out.push(leaf_case(spec, &ptr, &tokens, kind, leaf, label.to_string()));
            }
            add(out, Kind::NearMiss, format!("{{\"other\":\"a\\u0000b\",\"x\":{}}}", nested_doc(&tokens, "\"ab\"")).into_bytes(), "NUL in another field");
        }
        "json_depth_exceeds" => {
            let l = usize::try_from(t.limit.unwrap_or(0)).unwrap_or(0);
            if (1..=2048).contains(&l) {
                add(out, Kind::Poison, nested_arrays(l + 1, "1").into_bytes(), "limit + 1");
                add(out, Kind::Poison, nested_arrays(l + 256 + 1, "1").into_bytes(), "limit + 257 (8-bit wrap)");
                add(out, Kind::Poison, nested_arrays(l + 1024 + 1, "1").into_bytes(), "limit + 1025");
                add(out, Kind::NearMiss, nested_arrays(l, "1").into_bytes(), "exactly the limit");
                add(out, Kind::NearMiss, nested_arrays(l.saturating_sub(1), "1").into_bytes(), "limit - 1");
            }
        }
        "body_exceeds" => {
            let l = usize::try_from(t.limit.unwrap_or(0)).unwrap_or(0);
            if (16..=1_048_576).contains(&l) {
                // A schema-valid document padded with trailing whitespace to the exact size.
                let doc = valid_doc(spec);
                let pad = |n: usize| -> Vec<u8> {
                    let mut b = doc.clone().into_bytes();
                    if b.len() < n {
                        b.resize(n, b' '); 
                    }
                    b
                };
                if doc.len() < l {
                    add(out, Kind::Poison, pad(l + 1), "limit + 1 bytes");
                    add(out, Kind::Poison, pad(l + 100), "limit + 100 bytes");
                    add(out, Kind::NearMiss, pad(l), "exactly the limit");
                    add(out, Kind::NearMiss, pad(l - 1), "limit - 1");
                }
            }
        }
        "unsupported_content_encoding" => {
            for ce in ["gzip", "br", "deflate", "zstd"] {
                let mut c = Case::new(Kind::Poison, valid_doc(spec).into_bytes(), false, format!("content-encoding {ce}"));
                c.headers.push(("content-encoding".into(), ce.into()));
                out.push(c);
            }
            let mut c = Case::new(Kind::NearMiss, valid_doc(spec).into_bytes(), false, "content-encoding identity");
            c.headers.push(("content-encoding".into(), "identity".into()));
            out.push(c);
            out.push(Case::new(Kind::NearMiss, valid_doc(spec).into_bytes(), false, "no content-encoding"));
        }
        _ => {}
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Provenance {
    LiveRamRing,
    SyntheticSandbox,
}

impl Provenance {
    pub fn as_str(self) -> &'static str {
        match self {
            Provenance::LiveRamRing => "live_ram_ring",
            Provenance::SyntheticSandbox => "synthetic_sandbox",
        }
    }
}

/// Accepted requests for I-1 and the corpus count. Raw bytes live only in memory (REQ-V-10); the
/// certificate records `corpus_sha256` and the count.
#[derive(Debug, Clone)]
pub struct Corpus {
    pub provenance: Provenance,
    pub items: Vec<Vec<u8>>,
}

impl Corpus {
    pub fn live(items: Vec<Vec<u8>>) -> Corpus {
        Corpus { provenance: Provenance::LiveRamRing, items }
    }

    /// Sandbox corpus from the generator, labeled synthetic.
    pub fn synthetic(spec: &GenSpec, seed: u64, n: usize) -> Corpus {
        let mut rng = Rng::new(seed ^ 0xC0DE_C0DE);
        let items = (0..n)
            .map(|_| {
                let mut v = gen_value(&spec.schema.request, &mut rng, 0);
                if !v.is_object() {
                    v = Value::Object(Map::new());
                }
                serde_json::to_vec(&v).unwrap_or_default()
            })
            .collect();
        Corpus { provenance: Provenance::SyntheticSandbox, items }
    }

    /// SHA-256 over `len(8, big endian) || bytes` of every item. An empty corpus has no hash: the
    /// empty-input digest is never recorded (REQ-IR-02).
    pub fn sha256(&self) -> Result<String, VerifyError> {
        if self.items.is_empty() {
            return Err(VerifyError::BadDigest("the corpus is empty, so it has no hash"));
        }
        let mut buf = Vec::new();
        for it in &self.items {
            buf.extend_from_slice(&(it.len() as u64).to_be_bytes());
            buf.extend_from_slice(it);
        }
        sha256_hex(&buf).map_err(|_| VerifyError::BadDigest("corpus hash"))
    }
}
