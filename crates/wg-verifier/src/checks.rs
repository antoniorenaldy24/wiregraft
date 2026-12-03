//! Graft evidence (REQ-V-06, design §6.3) and the interpreter-level properties (§6.2).
//!
//! Every check runs against the `Pipeline` trait, in OBSERVE and ENFORCE, and returns a structured
//! `Failure` with a shrunk counterexample on the first violation. Oracles are written independently of
//! the code under test where possible: `serde_json` for value preservation, `std::str::from_utf8` for
//! UTF-8, a subsequence walk for "only quote bytes were removed".

use std::collections::BTreeSet;

use graft_ir::{behavior_sentence, from_value, Tier};
use serde_json::{json, Value};
use tokenizer::{compact_in_place, length_after_splice, plan, Config, Tokenizer};

use crate::evidence::{shrink, Failure};
use crate::gen::{gen_directed, gen_iid, Case, Corpus, GenSpec, Kind};
use crate::intake::Admitted;
use crate::model::{max_depth, NativeFilter};
use crate::pipeline::{
    framing_violation, message_diff, observation_diff, Framing, Mode, Observation, Pipeline, Request, Termination, UpstreamProto,
};
use crate::policy::NormalizationPolicy;
use crate::rng::Rng;

const MODES: [Mode; 2] = [Mode::Observe, Mode::Enforce];
const PROTOS: [UpstreamProto; 2] = [UpstreamProto::H1, UpstreamProto::H2];
const FRAMINGS: [Framing; 5] =
    [Framing::H1ContentLength, Framing::H1Chunked, Framing::H2WithContentLength, Framing::H2NoContentLength, Framing::H2Trailers];

/// A violation before shrinking.
#[derive(Debug, Clone)]
pub struct Viol {
    pub invariant: &'static str,
    pub mode: &'static str,
    pub detail: String,
}

fn viol(invariant: &'static str, mode: &'static str, detail: impl Into<String>) -> Viol {
    Viol { invariant, mode, detail: detail.into() }
}

/// What the checks run against.
pub struct Env<'a> {
    pub graft: &'a dyn Pipeline,
    pub reference: &'a dyn Pipeline,
    /// The same graft with a given expiry (epoch seconds), for I-8.
    pub with_expiry: &'a dyn Fn(u64) -> Box<dyn Pipeline>,
    pub policy: &'a NormalizationPolicy,
    pub spec: &'a GenSpec,
    pub tier: Tier,
    pub method: String,
    pub path: String,
    pub media: Vec<String>,
    pub max_body: usize,
}

impl Env<'_> {
    fn request(&self, case: &Case, framing: Framing, chunks: Vec<usize>) -> Request {
        let mut r = Request::new(&self.method, &self.path, self.media.first().map(String::as_str), &case.body, framing).with_chunks(chunks);
        for (k, v) in &case.headers {
            r = r.with_header(k, v);
        }
        r
    }

    fn status(&self) -> Option<u16> {
        self.spec.trigger.as_ref().map(|t| t.status)
    }
}

fn random_chunks(len: usize, rng: &mut Rng) -> Vec<usize> {
    if len == 0 {
        return Vec::new();
    }
    let k = rng.range_usize(1, len.min(5));
    let mut cuts: Vec<usize> = (0..k.saturating_sub(1)).map(|_| rng.range_usize(1, len)).collect();
    cuts.sort_unstable();
    cuts.dedup();
    let mut out = Vec::new();
    let mut at = 0usize;
    for c in cuts {
        out.push(c - at);
        at = c;
    }
    out.push(len - at);
    out
}

// ---------------------------------------------------------------- oracles

/// `^(0|-?[1-9][0-9]*)$` and fits `i64`.
fn lexical_int(s: &str) -> Option<i64> {
    let digits = s.strip_prefix('-').unwrap_or(s);
    let ok = digits == "0" && s == "0" || (!digits.is_empty() && !digits.starts_with('0') && digits.bytes().all(|b| b.is_ascii_digit()));
    if ok {
        s.parse::<i64>().ok()
    } else {
        None
    }
}

/// How many declared fields hold a lexical integer in range, by `serde_json`. `None` when `serde_json`
/// cannot parse the body (BOM, UTF-16, lone surrogates ...), in which case only byte-level checks apply.
fn normalize_expected(env: &Env<'_>, body: &[u8]) -> Option<usize> {
    let v: Value = serde_json::from_slice(body).ok()?;
    let mut k = 0usize;
    for p in &env.spec.pointers {
        if let Some(Value::String(s)) = v.pointer(p) {
            if let (Some(n), Some(rule)) = (lexical_int(s), env.spec.schema.int_rule(p)) {
                if rule.admits(i128::from(n)) {
                    k += 1;
                }
            }
        }
    }
    Some(k)
}

/// `out` equals `inp` with some quote bytes removed. Returns how many.
fn only_quotes_removed(inp: &[u8], out: &[u8]) -> Option<usize> {
    let (mut j, mut removed) = (0usize, 0usize);
    for &b in inp {
        if out.get(j) == Some(&b) {
            j += 1;
        } else if b == b'"' {
            removed += 1;
        } else {
            return None;
        }
    }
    (j == out.len()).then_some(removed)
}

/// I-2B-D: `parse(out) == parse(in)[ptr := int]` for `serde_json`.
fn parse_preserved(env: &Env<'_>, inp: &[u8], out: &[u8]) -> Result<(), String> {
    let a = serde_json::from_slice::<Value>(inp);
    let b = serde_json::from_slice::<Value>(out);
    let (a, mut b) = match (a, b) {
        (Ok(a), Ok(b)) => (a, b),
        (Err(_), Err(_)) => return Ok(()),
        (Ok(_), Err(e)) => return Err(format!("the input parses but the output does not: {e}")),
        (Err(_), Ok(_)) => return Err("the output parses but the input does not".into()),
    };
    for p in &env.spec.pointers {
        match (a.pointer(p), b.pointer(p).cloned()) {
            (Some(av), Some(bv)) if *av != bv => {
                let fixed = match (av, &bv) {
                    (Value::String(s), Value::Number(n)) => lexical_int(s).is_some_and(|i| n.as_i64() == Some(i)),
                    _ => false,
                };
                if !fixed {
                    return Err(format!("value at {p} changed from {av} to {bv}"));
                }
                if let Some(slot) = b.pointer_mut(p) {
                    *slot = av.clone();
                }
            }
            (None, None) => {}
            (Some(_), Some(_)) => {}
            _ => return Err(format!("{p} appeared or disappeared")),
        }
    }
    if a != b {
        return Err("a value outside the declared pointers changed".into());
    }
    Ok(())
}

/// Does the (valid UTF-8) prefix end inside an open JSON string?
fn ends_inside_string(prefix: &[u8]) -> bool {
    let (mut in_str, mut esc) = (false, false);
    for &b in prefix {
        if in_str {
            if esc {
                esc = false;
            } else if b == b'\\' {
                esc = true;
            } else if b == b'"' {
                in_str = false;
            }
        } else if b == b'"' {
            in_str = true;
        }
    }
    in_str
}

/// Independent verdict on a Block trigger. `None` when the parsers legitimately disagree.
fn block_oracle(env: &Env<'_>, req: &Request, body: &[u8]) -> Option<bool> {
    let t = env.spec.trigger.as_ref()?;
    let encoded = req.header("content-encoding").is_some_and(|v| !v.trim().eq_ignore_ascii_case("identity"));
    match t.kind.as_str() {
        "unsupported_content_encoding" => return Some(encoded),
        "body_exceeds" => return Some(!encoded && t.limit.is_some_and(|l| body.len() as u64 > l)),
        _ => {}
    }
    // Policy: encoded bodies cannot be read, and over-size bodies bypass (§7.3, §7.4).
    if encoded || body.len() > env.max_body {
        return Some(false);
    }
    let text = String::from_utf8_lossy(body);
    let lone_surrogate = text.to_ascii_lowercase().contains("\\ud8")
        || text.to_ascii_lowercase().contains("\\ud9")
        || ["\\uda", "\\udb", "\\udc", "\\udd", "\\ude", "\\udf"].iter().any(|s| text.to_ascii_lowercase().contains(s));
    match t.kind.as_str() {
        "invalid_utf8" | "json_syntax_error" => {
            let syntax_kind = t.kind == "json_syntax_error";
            if max_depth(body) > 60 || lone_surrogate {
                return None;
            }
            match std::str::from_utf8(body) {
                Ok(s) => match serde_json::from_str::<Value>(s) {
                    Ok(_) => Some(false),
                    Err(e) if e.to_string().contains("number out of range") => None,
                    Err(_) => Some(syntax_kind),
                },
                Err(e) => {
                    let prefix = body.get(..e.valid_up_to()).unwrap_or(&[]);
                    // The first error in byte order wins, and UTF-8 wins a tie. A definitely invalid byte is
                    // reported as UTF-8; a sequence that is only truncated at the end of input is UTF-8 only
                    // inside a string (elsewhere its lead byte is already a syntax error).
                    let syntax_first = matches!(serde_json::from_slice::<Value>(prefix), Err(pe) if !pe.is_eof());
                    // A valid lead byte is only found invalid at a later byte (or at the end of input), so a
                    // syntax error at the lead byte itself comes first unless the lead sits inside a string.
                    let valid_lead = matches!(body.get(e.valid_up_to()), Some(0xC2..=0xF4));
                    let utf8_wins = !syntax_first && (!valid_lead || ends_inside_string(prefix));
                    Some(if utf8_wins { !syntax_kind } else { syntax_kind })
                }
            }
        }
        "string_contains_nul" => {
            let v: Value = serde_json::from_slice(body).ok()?;
            Some(v.pointer(t.pointer.as_deref()?).and_then(Value::as_str).is_some_and(|s| s.contains('\0')))
        }
        "json_depth_exceeds" => Some(t.limit.is_some_and(|l| max_depth(body) > l)),
        _ => None,
    }
}

// ---------------------------------------------------------------- per-case checks

fn check_case(env: &Env<'_>, case: &Case, req: &Request, mode: Mode, up: UpstreamProto) -> Result<(), Viol> {
    let m = mode.as_str();
    let r = env.reference.run(mode, up, req);
    let g = env.graft.run(mode, up, req);
    for (who, o) in [("envoy-ref", &r), ("envoy-graft", &g)] {
        if let Some(v) = o.upstream.as_ref().and_then(framing_violation) {
            return Err(viol("I-3", m, format!("{who}: {v}")));
        }
    }
    if g.gauge_after != g.gauge_before {
        return Err(viol("I-16", m, format!("gauge {} -> {}", g.gauge_before, g.gauge_after)));
    }
    match env.tier {
        Tier::Normalize => check_normalize(env, case, req, mode, &r, &g),
        Tier::Block => check_block(env, req, mode, &r, &g),
        Tier::Refuse => Err(viol("I-5", m, "REFUSE is never certifiable")),
    }
}

fn check_normalize(env: &Env<'_>, case: &Case, req: &Request, mode: Mode, r: &Observation, g: &Observation) -> Result<(), Viol> {
    let m = mode.as_str();
    if g.reply.is_some() {
        return Err(viol("I-13", m, "a Normalize graft produced a local reply"));
    }
    if mode == Mode::Observe {
        return match observation_diff(r, g, env.policy) {
            Some(d) => Err(viol("I-2B-obs", m, d)),
            None => Ok(()),
        };
    }
    let (Some(ru), Some(gu)) = (&r.upstream, &g.upstream) else {
        return Err(viol("I-2B", m, "a request did not reach the upstream"));
    };
    let expected = normalize_expected(env, &req.body);
    // Nothing eligible by the independent oracle: the graft must not act (I-1 for healthy input).
    if expected == Some(0) || matches!(case.kind, Kind::Healthy) && expected.is_none_or(|k| k == 0) {
        if let Some(d) = observation_diff(r, g, env.policy) {
            return Err(viol("I-1", m, d));
        }
    }
    if ru.body != gu.body {
        if only_quotes_removed(&ru.body, &gu.body).is_none() {
            return Err(viol("I-2B", m, "the output is not the input with quote bytes removed"));
        }
        parse_preserved(env, &ru.body, &gu.body).map_err(|e| viol("I-2B-D", m, e))?;
    }
    let mut gu_same_body = gu.clone();
    gu_same_body.body = ru.body.clone();
    if let Some(d) = message_diff(ru, &gu_same_body, env.policy, false) {
        return Err(viol("I-2B", m, format!("a header other than the framing changed: {d}")));
    }
    // Efficacy on clean generator output: every eligible field is fixed, or none when over `max_spans`.
    if case.clean && !req.body.is_empty() && req.body.len() <= env.max_body {
        if let Some(k) = expected {
            let b = serde_json::from_slice::<Value>(&gu.body).map_err(|e| viol("I-2B-D", m, format!("output does not parse: {e}")))?;
            if (1..=env.spec.max_spans).contains(&k) {
                for p in &env.spec.pointers {
                    let was_string = serde_json::from_slice::<Value>(&req.body).ok().and_then(|v| v.pointer(p).and_then(Value::as_str).map(str::to_string));
                    if let Some(s) = was_string {
                        let in_range = lexical_int(&s).zip(env.spec.schema.int_rule(p)).is_some_and(|(n, rule)| rule.admits(i128::from(n)));
                        if in_range && !b.pointer(p).is_some_and(Value::is_number) {
                            return Err(viol("I-2B", m, format!("{p} holds the lexical integer {s:?} and was not fixed")));
                        }
                    }
                }
            } else if k > env.spec.max_spans && ru.body != gu.body {
                return Err(viol("I-2B", m, "more matches than max_spans but the body changed"));
            }
        }
    }
    Ok(())
}

fn check_block(env: &Env<'_>, req: &Request, mode: Mode, r: &Observation, g: &Observation) -> Result<(), Viol> {
    let m = mode.as_str();
    if mode == Mode::Observe {
        return match observation_diff(r, g, env.policy) {
            Some(d) => Err(viol("I-2B-obs", m, d)),
            None => Ok(()),
        };
    }
    match block_oracle(env, req, &req.body) {
        Some(true) => {
            if g.reply != env.status() || g.upstream_bytes != 0 || g.upstream.is_some() {
                return Err(viol("I-2A", m, format!("expected reply {:?} and 0 upstream bytes, got reply {:?} and {} bytes", env.status(), g.reply, g.upstream_bytes)));
            }
        }
        Some(false) => {
            if let Some(d) = observation_diff(r, g, env.policy) {
                return Err(viol("I-1", m, d));
            }
        }
        None => {}
    }
    Ok(())
}

fn healthy_still(env: &Env<'_>, case: &Case, req: &Request, body: &[u8]) -> bool {
    match (&case.kind, env.tier) {
        (Kind::Healthy | Kind::NearMiss, Tier::Normalize) => normalize_expected(env, body).is_none_or(|k| k == 0),
        (Kind::Healthy | Kind::NearMiss, Tier::Block) => block_oracle(env, req, body) != Some(true),
        _ => true,
    }
}

/// Re-run the failing check on smaller bodies and report the smallest one that still fails.
#[allow(clippy::too_many_arguments)] // the failing case, its framing, mode and protocol, and the shrinker budget
fn make_failure(env: &Env<'_>, case: &Case, framing: Framing, mode: Mode, up: UpstreamProto, v: Viol, seed: u64, max_calls: usize) -> Failure {
    let mut fails = |cand: &[u8]| {
        let mut c = case.clone();
        c.body = cand.to_vec();
        let req = env.request(&c, framing, Vec::new());
        healthy_still(env, case, &req, cand) && matches!(check_case(env, &c, &req, mode, up), Err(e) if e.invariant == v.invariant)
    };
    let shrunk = if fails(&case.body) { shrink(&case.body, max_calls, &mut fails) } else { case.body.clone() };
    Failure::new(v.invariant, v.mode, v.detail).with_input(shrunk, case.label.clone()).with_seed(seed)
}

fn run_cases(env: &Env<'_>, cases: &mut dyn Iterator<Item = Case>, rng: &mut Rng, seed: u64, max_calls: usize) -> Result<u64, Failure> {
    let mut n = 0u64;
    for case in cases {
        let framing = FRAMINGS.get(rng.below(FRAMINGS.len() as u64) as usize).copied().unwrap_or(Framing::H1ContentLength);
        let chunks = random_chunks(case.body.len(), rng);
        let req = env.request(&case, framing, chunks);
        for mode in MODES {
            for up in PROTOS {
                if let Err(v) = check_case(env, &case, &req, mode, up) {
                    return Err(make_failure(env, &case, framing, mode, up, v, seed, max_calls));
                }
            }
        }
        n += 1;
    }
    Ok(n)
}

// ---------------------------------------------------------------- I-6, I-7, I-8, I-13, I-15, I-16, I-4

/// A body the graft would act on, for isolation, matrix and expiry checks.
fn acting_case(env: &Env<'_>) -> Result<Case, Failure> {
    if env.tier == Tier::Block {
        return gen_directed(env.spec)
            .into_iter()
            .find(|c| c.kind == Kind::Poison)
            .ok_or_else(|| Failure::new("I-2A", "-", "the generators produced no poison for this trigger (limit out of the testable range)"));
    }
    let mut rng = Rng::new(0xAC7_1A6);
    for _ in 0..500 {
        let c = gen_iid(env.spec, &mut rng);
        if c.kind == Kind::Drift && normalize_expected(env, &c.body).is_some_and(|k| (1..=env.spec.max_spans).contains(&k)) {
            return Ok(c);
        }
    }
    Err(Failure::new("I-2B", "-", "could not generate a request the graft should fix"))
}

/// I-6: requests outside `route_scope` are identical and the filter does not run.
pub fn check_route_isolation(env: &Env<'_>) -> Result<u64, Failure> {
    let acting = acting_case(env)?;
    type Variant = (String, String, Vec<(String, String)>);
    let mut variants: Vec<Variant> = Vec::new();
    let p = env.path.clone();
    for (t, label) in [
        (format!("{p}x"), "other path"),
        (format!("{p}/"), "trailing slash"),
        (format!("/{p}"), "double slash"),
        (p.to_ascii_uppercase(), "case"),
        (format!("{p};a=1"), "path parameter"),
        (p.replacen('/', "/%2e/", 1), "encoded dot segment"),
        (p.replacen('/', "/%2f", 1), "encoded slash"),
        ("/".to_string(), "root"),
    ] {
        if t != p {
            variants.push((env.method.clone(), t, vec![("x-variant".into(), label.into())]));
        }
    }
    for other in ["GET", "POST", "PUT", "PATCH", "DELETE"] {
        if other != env.method {
            variants.push((other.to_string(), p.clone(), Vec::new()));
            variants.push((other.to_string(), p.clone(), vec![("x-http-method-override".into(), env.method.clone())]));
        }
    }
    let mut n = 0u64;
    for (method, target, headers) in variants {
        for mode in MODES {
            for up in PROTOS {
                let mut req = Request::new(&method, &target, env.media.first().map(String::as_str), &acting.body, Framing::H1ContentLength);
                for (k, v) in &headers {
                    req = req.with_header(k, v);
                }
                for (k, v) in &acting.headers {
                    req = req.with_header(k, v);
                }
                let r = env.reference.run(mode, up, &req);
                let g = env.graft.run(mode, up, &req);
                let fail = |d: String| Failure::new("I-6", mode.as_str(), format!("{method} {target}: {d}")).with_input(acting.body.clone(), "out-of-scope request");
                if g.counters.filter_runs != 0 || g.counters.decisions != 0 {
                    return Err(fail(format!("the graft filter ran (counters {:?})", g.counters)));
                }
                if let Some(d) = observation_diff(&r, &g, env.policy) {
                    return Err(fail(d));
                }
                n += 1;
            }
        }
    }
    // Query variants stay in scope (§7.3 matches the path without the query): identity for healthy bodies only.
    let healthy = Case { kind: Kind::Healthy, body: b"{}".to_vec(), headers: Vec::new(), clean: true, valid_shape: false, label: "query".into() };
    if healthy_still(env, &healthy, &env.request(&healthy, Framing::H1ContentLength, Vec::new()), &healthy.body) {
        for q in ["?a=1", "?", "?a=1&b=2"] {
            let req = Request::new(&env.method, &format!("{}{q}", env.path), env.media.first().map(String::as_str), &healthy.body, Framing::H1ContentLength);
            for mode in MODES {
                let (r, g) = (env.reference.run(mode, UpstreamProto::H1, &req), env.graft.run(mode, UpstreamProto::H1, &req));
                if let Some(d) = observation_diff(&r, &g, env.policy) {
                    return Err(Failure::new("I-6", mode.as_str(), format!("query variant {q}: {d}")));
                }
                n += 1;
            }
        }
    }
    Ok(n)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Ct {
    Spec,
    Upper,
    Params,
    BadCharset,
    Absent,
    TextPlain,
    Form,
    PlusJson,
}

const CTS: [Ct; 8] = [Ct::Spec, Ct::Upper, Ct::Params, Ct::BadCharset, Ct::Absent, Ct::TextPlain, Ct::Form, Ct::PlusJson];

impl Ct {
    fn value(self, spec_media: &str) -> Option<String> {
        match self {
            Ct::Spec => Some(spec_media.to_string()),
            Ct::Upper => Some(spec_media.to_ascii_uppercase()),
            Ct::Params => Some(format!("{spec_media}; charset=utf-8")),
            Ct::BadCharset => Some(format!("{spec_media}; charset=latin1")),
            Ct::Absent => None,
            Ct::TextPlain => Some("text/plain".into()),
            Ct::Form => Some("application/x-www-form-urlencoded".into()),
            Ct::PlusJson => Some("application/vnd.wiregraft-other+json".into()),
        }
    }

    fn eligible(self) -> bool {
        matches!(self, Ct::Spec | Ct::Upper | Ct::Params)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Ce {
    None,
    Gzip,
    Br,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MatrixResult {
    pub passed: u64,
    pub envoy_rejects: u64,
}

/// I-7: content-type x content-encoding x framing x upstream protocol x size x mode, one declared outcome per cell.
pub fn check_matrix(env: &Env<'_>) -> Result<MatrixResult, Failure> {
    let acting = acting_case(env)?;
    let spec_media = env.media.first().cloned().unwrap_or_else(|| "application/json".into());
    let mut out = MatrixResult::default();
    for ct in CTS {
        for ce in [Ce::None, Ce::Gzip, Ce::Br] {
            for framing in Framing::ALL {
                for up in PROTOS {
                    for above in [false, true] {
                        for mode in MODES {
                            let mut body = acting.body.clone();
                            if above {
                                body.resize(env.max_body + 1, b' ');
                            }
                            let mut req = Request::new(&env.method, &env.path, ct.value(&spec_media).as_deref(), &body, framing);
                            match ce {
                                Ce::None => {}
                                Ce::Gzip => req = req.with_header("content-encoding", "gzip"),
                                Ce::Br => req = req.with_header("content-encoding", "br"),
                            }
                            let r = env.reference.run(mode, up, &req);
                            let g = env.graft.run(mode, up, &req);
                            if r.codec_rejected || g.codec_rejected {
                                out.envoy_rejects += 1;
                                continue;
                            }
                            let cell = format!("ct={ct:?} ce={ce:?} framing={framing:?} up={up:?} above={above} mode={}", mode.as_str());
                            let fail = |inv: &'static str, d: String| Failure::new(inv, mode.as_str(), format!("{cell}: {d}")).with_input(req.body.clone(), "I-7 cell");
                            for o in [&r, &g] {
                                if let Some(v) = o.upstream.as_ref().and_then(framing_violation) {
                                    return Err(fail("I-3", v));
                                }
                            }
                            if g.gauge_after != g.gauge_before {
                                return Err(fail("I-16", "gauge not restored".into()));
                            }
                            // The declared outcome, derived without calling the graft.
                            let acts = mode == Mode::Enforce
                                && match env.tier {
                                    Tier::Normalize => {
                                        ct.eligible()
                                            && ce == Ce::None
                                            && !above
                                            && !req.body.is_empty()
                                            && normalize_expected(env, &req.body).is_some_and(|k| (1..=env.spec.max_spans).contains(&k))
                                    }
                                    Tier::Block => {
                                        ct.eligible() && block_oracle(env, &req, &req.body) == Some(true)
                                    }
                                    Tier::Refuse => false,
                                };
                            match (env.tier, acts) {
                                (Tier::Block, true) => {
                                    if g.reply != env.status() || g.upstream_bytes != 0 {
                                        return Err(fail("I-2A", format!("declared a block with status {:?}, got {:?} and {} upstream bytes", env.status(), g.reply, g.upstream_bytes)));
                                    }
                                }
                                (Tier::Normalize, true) => {
                                    if g.reply.is_some() {
                                        return Err(fail("I-13", "a Normalize graft replied".into()));
                                    }
                                    let (Some(ru), Some(gu)) = (&r.upstream, &g.upstream) else { return Err(fail("I-2B", "no upstream message".into())) };
                                    if ru.body == gu.body || only_quotes_removed(&ru.body, &gu.body).is_none() {
                                        return Err(fail("I-2B", "declared an edit; the body is unchanged or not a quote-only edit".into()));
                                    }
                                    parse_preserved(env, &ru.body, &gu.body).map_err(|e| fail("I-2B-D", e))?;
                                }
                                _ => {
                                    if g.reply.is_some() {
                                        return Err(fail(if env.tier == Tier::Normalize { "I-13" } else { "I-1" }, "unexpected local reply".into()));
                                    }
                                    if let Some(d) = observation_diff(&r, &g, env.policy) {
                                        return Err(fail(if mode == Mode::Observe { "I-2B-obs" } else { "I-1" }, d));
                                    }
                                }
                            }
                            out.passed += 1;
                        }
                    }
                }
            }
        }
    }
    Ok(out)
}

/// I-8: after `expires_at` the graft behaves like OFF; before it, it acts. Clock jumps of +/- 10 minutes.
pub fn check_expiry(env: &Env<'_>) -> Result<u64, Failure> {
    let acting = acting_case(env)?;
    let expires_at = 1_000_000u64;
    let g = (env.with_expiry)(expires_at);
    let mut n = 0;
    for (now, should_act) in [
        (expires_at - 600, true),
        (expires_at - 1, true),
        (expires_at, false),
        (expires_at + 1, false),
        (expires_at + 600, false),
        (expires_at + 86_400, false),
    ] {
        let req = env.request(&acting, Framing::H1ContentLength, Vec::new()).with_now(now);
        let (r, o) = (env.reference.run(Mode::Enforce, UpstreamProto::H1, &req), g.run(Mode::Enforce, UpstreamProto::H1, &req));
        let differs = observation_diff(&r, &o, env.policy).is_some();
        if differs != should_act {
            return Err(Failure::new("I-8", "ENFORCE", format!("at now = expires_at {:+}: expected acting = {should_act}, observed acting = {differs}", now as i64 - expires_at as i64))
                .with_input(acting.body.clone(), "I-8"));
        }
        if !should_act && (o.counters.filter_runs != 0) {
            return Err(Failure::new("I-8", "ENFORCE", "the filter still runs after expiry"));
        }
        n += 1;
    }
    Ok(n)
}

/// I-13(b): `behavior_sentence(ir)` changes with every behavior-changing IR field.
pub fn check_sentence_injective(ir: &graft_ir::GraftIr) -> Result<u64, Failure> {
    let base = graft_ir::ir_value(ir).map_err(|e| Failure::new("I-13", "-", e.to_string()))?;
    let base_sentence = behavior_sentence(ir);
    type Edit = (&'static str, fn(&mut Value) -> bool);
    fn set(v: &mut Value, ptr: &str, f: impl FnOnce(&Value) -> Option<Value>) -> bool {
        match v.pointer_mut(ptr) {
            Some(slot) => match f(slot) {
                Some(n) => {
                    *slot = n;
                    true
                }
                None => false,
            },
            None => false,
        }
    }
    let edits: [Edit; 12] = [
        ("route_scope.method", |v| set(v, "/route_scope/method", |x| Some(json!(if x == "PUT" { "PATCH" } else { "PUT" })))),
        ("route_scope.path", |v| set(v, "/route_scope/path", |x| Some(json!(format!("{}x", x.as_str()?))))),
        ("openapi_spec_sha256", |v| {
            set(v, "/openapi_spec_sha256", |x| {
                let s = x.as_str()?;
                let flipped = if s.ends_with('0') { "1" } else { "0" };
                Some(json!(format!("{}{flipped}", s.get(..s.len() - 1)?)))
            })
        }),
        ("media_types", |v| set(v, "/media_types", |x| x.as_array().filter(|a| a.len() < 4).map(|a| json!([a.clone(), vec![json!("application/x-wg-extra")]].concat())))),
        ("transforms[0].json_pointer", |v| set(v, "/transforms/0/json_pointer", |x| Some(json!(format!("{}x", x.as_str()?))))),
        ("transforms (added)", |v| {
            set(v, "/transforms", |x| x.as_array().filter(|a| !a.is_empty() && a.len() < 4).map(|a| json!([a.clone(), vec![json!({"op":"int_from_lexical","json_pointer":"/wg_extra"})]].concat())))
        }),
        ("trigger.kind", |v| set(v, "/trigger/kind", |x| match x.as_str()? {
            "invalid_utf8" => Some(json!("json_syntax_error")),
            "json_syntax_error" => Some(json!("invalid_utf8")),
            _ => None,
        })),
        ("trigger.limit", |v| set(v, "/trigger/limit", |x| x.as_u64().map(|l| json!(if l >= 16_777_216 { l - 1 } else { l + 1 })))),
        ("trigger.json_pointer", |v| set(v, "/trigger/json_pointer", |x| Some(json!(format!("{}x", x.as_str()?))))),
        ("policy.max_spans", |v| set(v, "/policy/max_spans", |x| x.as_u64().map(|n| json!(if n >= 64 { n - 1 } else { n + 1 })))),
        ("policy.ttl_seconds", |v| set(v, "/policy/ttl_seconds", |x| x.as_u64().map(|n| json!(if n >= 86_400 { n - 1 } else { n + 1 })))),
        ("policy.overflow", |v| set(v, "/policy/overflow", |x| (x == "PASSTHROUGH").then(|| json!("REJECT_503")))),
    ];
    let mut n = 0u64;
    for (name, edit) in edits {
        let mut v = base.clone();
        if !edit(&mut v) {
            continue;
        }
        let Ok(mutant) = from_value(&v) else { continue };
        n += 1;
        if behavior_sentence(&mutant) == base_sentence {
            return Err(Failure::new("I-13", "-", format!("changing {name} does not change behavior_sentence(ir)")).with_input(Vec::new(), name));
        }
    }
    Ok(n)
}

/// I-15 over a set of bodies: OBSERVE with every 2-way split and random chunkings equals ENFORCE on the whole body.
pub fn check_decision_equivalence(env: &Env<'_>, bodies: &[Vec<u8>], rng: &mut Rng) -> Result<u64, Failure> {
    let mut n = 0u64;
    for body in bodies {
        let case = Case { kind: Kind::Drift, body: body.clone(), headers: Vec::new(), clean: false, valid_shape: false, label: "I-15".into() };
        let whole = env.request(&case, Framing::H1ContentLength, Vec::new());
        let enforce = env.graft.run(Mode::Enforce, UpstreamProto::H1, &whole).decision;
        let mut plans: Vec<Vec<usize>> = Vec::new();
        if body.len() <= 160 {
            plans.extend((1..body.len()).map(|cut| vec![cut, body.len() - cut]));
            plans.push(vec![1; body.len()]);
        }
        for _ in 0..4 {
            plans.push(random_chunks(body.len(), rng));
        }
        for chunks in plans {
            let req = env.request(&case, Framing::H1ContentLength, chunks.clone());
            let observe = env.graft.run(Mode::Observe, UpstreamProto::H1, &req).decision;
            if observe != enforce {
                let seed_note = format!("chunks {chunks:?}: observe {observe:?} vs enforce {enforce:?}");
                let mut fails = |cand: &[u8]| {
                    let c = Case { body: cand.to_vec(), ..case.clone() };
                    let w = env.request(&c, Framing::H1ContentLength, Vec::new());
                    let o = env.request(&c, Framing::H1ContentLength, vec![cand.len() / 2, cand.len() - cand.len() / 2]);
                    env.graft.run(Mode::Observe, UpstreamProto::H1, &o).decision != env.graft.run(Mode::Enforce, UpstreamProto::H1, &w).decision
                };
                let shrunk = shrink(body, 2000, &mut fails);
                return Err(Failure::new("I-15", "OBSERVE", seed_note).with_input(shrunk, "decision depends on chunking"));
            }
            n += 1;
        }
    }
    Ok(n)
}

/// I-16: after every termination path the gauge returns to its prior value.
pub fn check_buffer_accounting(env: &Env<'_>, rng: &mut Rng, cases: u64) -> Result<u64, Failure> {
    let acting = acting_case(env)?;
    let mut n = 0u64;
    for i in 0..cases {
        let term = Termination::ABNORMAL.get((i as usize) % Termination::ABNORMAL.len()).copied().unwrap_or(Termination::Reset);
        let chunks = random_chunks(acting.body.len(), rng);
        let cut = rng.range_usize(0, chunks.len());
        let framing = FRAMINGS.get(rng.below(FRAMINGS.len() as u64) as usize).copied().unwrap_or(Framing::H1ContentLength);
        let req = env.request(&acting, framing, chunks).with_termination(term, cut);
        for mode in MODES {
            let o = env.graft.run(mode, UpstreamProto::H1, &req);
            if o.gauge_after != o.gauge_before {
                return Err(Failure::new("I-16", mode.as_str(), format!("{term:?} after {cut} chunks leaves the buffered-stream gauge at {}", o.gauge_after - o.gauge_before))
                    .with_input(acting.body.clone(), format!("termination {term:?}, framing {framing:?}")));
            }
            n += 1;
        }
    }
    Ok(n)
}

/// I-4 on this graft's pointer set: the worst-case corpus per size class completes within the declared bounds.
pub fn check_bounded_work(env: &Env<'_>) -> Result<u64, Failure> {
    let mut n = 0u64;
    let key = env.spec.pointers.first().map(|p| p.rsplit('/').next().unwrap_or("k").to_string()).unwrap_or_else(|| "k".into());
    for size in [1_024usize, 16_384, env.max_body.max(1_024)] {
        let mut corpus: Vec<(String, Vec<u8>)> = Vec::new();
        corpus.push(("max nesting".into(), format!("{}{}", "[".repeat(size.min(4_000)), "]".repeat(size.min(4_000))).into_bytes()));
        corpus.push(("dense escapes".into(), format!("{{\"{key}\":\"{}\"}}", "\\u0041\\n".repeat(size / 8)).into_bytes()));
        let small: String = (0..size / 12).map(|i| format!("\"k{i}\":1,")).collect();
        corpus.push(("many small keys".into(), format!("{{{small}\"{key}\":\"1\"}}").into_bytes()));
        corpus.push(("long keys".into(), format!("{{\"{}\":\"1\",\"{key}\":\"2\"}}", key.repeat(64)).into_bytes()));
        corpus.push(("many matches".into(), format!("[{}]", format!("{{\"{key}\":\"1\"}},").repeat(size / 16)).into_bytes()));
        for (label, body) in corpus {
            let case = Case { kind: Kind::NearMiss, body: body.clone(), headers: Vec::new(), clean: false, valid_shape: false, label: label.clone() };
            let req = env.request(&case, Framing::H1ContentLength, Vec::new());
            for mode in MODES {
                let o = env.graft.run(mode, UpstreamProto::H1, &req);
                if let Some(d) = &o.decision {
                    if d.spans.len() > env.spec.max_spans {
                        return Err(Failure::new("I-4", mode.as_str(), format!("{label}: {} spans exceed max_spans {}", d.spans.len(), env.spec.max_spans)).with_input(body, label));
                    }
                }
                if let Some(v) = o.upstream.as_ref().and_then(framing_violation) {
                    return Err(Failure::new("I-3", mode.as_str(), format!("{label}: {v}")));
                }
                n += 1;
            }
        }
    }
    Ok(n)
}

// ---------------------------------------------------------------- the whole graft evidence run

pub struct EvidenceInputs<'a> {
    pub admitted: &'a Admitted,
    pub env: Env<'a>,
    pub corpus: &'a Corpus,
    pub seed: u64,
    pub n_iid: u64,
    pub min_cases: u64,
    pub max_shrink_calls: usize,
}

/// Counts and facts the certificate records.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EvidenceReport {
    pub seed: u64,
    pub n_iid: u64,
    pub n_directed: u64,
    pub n_corpus: u64,
    pub matrix: MatrixResult,
    pub isolation_cases: u64,
    pub decision_cases: u64,
    pub accounting_cases: u64,
    pub bounded_work_cases: u64,
    pub expiry_cases: u64,
    pub sentence_fields: u64,
    pub parsers_checked: Vec<String>,
}

/// Run I-1, I-2A/B, I-2B-obs, I-2B-D, I-3, I-4, I-6, I-7, I-8, I-13, I-15 and I-16 in both modes.
pub fn run_graft_evidence(inp: &EvidenceInputs<'_>) -> Result<EvidenceReport, crate::error::VerifyError> {
    use crate::error::VerifyError;
    if inp.n_iid < inp.min_cases {
        return Err(VerifyError::InsufficientCases { requested: inp.n_iid, min: inp.min_cases });
    }
    let env = &inp.env;
    let mut rng = Rng::new(inp.seed);
    let wrap = |f: Failure| VerifyError::EvidenceFailed(Box::new(f.with_seed(inp.seed)));

    // Gen_iid
    let mut local = Rng::new(inp.seed ^ 0x1D);
    let mut remaining = inp.n_iid;
    let mut iid_iter = std::iter::from_fn(|| {
        if remaining == 0 {
            None
        } else {
            remaining -= 1;
            Some(gen_iid(env.spec, &mut local))
        }
    });
    let n_iid = run_cases(env, &mut iid_iter, &mut rng, inp.seed, inp.max_shrink_calls).map_err(wrap)?;

    // Gen_directed
    let directed = gen_directed(env.spec);
    let n_directed = run_cases(env, &mut directed.clone().into_iter(), &mut rng, inp.seed, inp.max_shrink_calls).map_err(wrap)?;

    // Corpus_live_accepted: healthy by definition, identity required (I-1).
    let mut corp = inp.corpus.items.iter().map(|b| Case { kind: Kind::Healthy, body: b.clone(), headers: Vec::new(), clean: false, valid_shape: false, label: "corpus".into() });
    let n_corpus = run_cases(env, &mut corp, &mut rng, inp.seed, inp.max_shrink_calls).map_err(wrap)?;

    let isolation_cases = check_route_isolation(env).map_err(wrap)?;
    let matrix = check_matrix(env).map_err(wrap)?;
    let expiry_cases = check_expiry(env).map_err(wrap)?;
    let sentence_fields = check_sentence_injective(&inp.admitted.ir).map_err(wrap)?;
    let mut bodies: Vec<Vec<u8>> = directed.iter().map(|c| c.body.clone()).filter(|b| b.len() <= 4_096).collect();
    let mut r50 = local_rng(inp.seed);
    bodies.extend((0..50).map(|_| gen_iid(env.spec, &mut r50).body));
    let decision_cases = check_decision_equivalence(env, &bodies, &mut rng).map_err(wrap)?;
    let accounting_cases = check_buffer_accounting(env, &mut rng, 600).map_err(wrap)?;
    let bounded_work_cases = check_bounded_work(env).map_err(wrap)?;

    Ok(EvidenceReport {
        seed: inp.seed,
        n_iid,
        n_directed,
        n_corpus,
        matrix,
        isolation_cases,
        decision_cases,
        accounting_cases,
        bounded_work_cases,
        expiry_cases,
        sentence_fields,
        parsers_checked: vec!["serde_json".to_string()],
    })
}

fn local_rng(seed: u64) -> Rng {
    Rng::new(seed ^ 0x77)
}

// ---------------------------------------------------------------- interpreter-level properties (§6.2)

const KEYS: [&str; 9] = ["a", "b", "limit", "n", "é", "a~0b", "a~1b", "k", "x"];

fn decoded(token: &str) -> String {
    token.replace("~1", "/").replace("~0", "~")
}

fn json_escape_key(k: &str, rng: &mut Rng) -> String {
    let mut out = String::new();
    for (i, c) in k.chars().enumerate() {
        if i == 0 && rng.chance(1, 4) {
            out.push_str(&format!("\\u{:04x}", c as u32));
        } else {
            match c {
                '"' => out.push_str("\\\""),
                '\\' => out.push_str("\\\\"),
                c => out.push(c),
            }
        }
    }
    out
}

fn gen_ir_doc(tokens: &[Vec<String>], rng: &mut Rng, depth: usize) -> String {
    let n = rng.range_usize(0, 4);
    let mut parts: Vec<String> = Vec::new();
    for _ in 0..n {
        let key = rng.pick(&KEYS).map(|k| decoded(k)).unwrap_or_default();
        let k = json_escape_key(&key, rng);
        let val = match rng.below(8) {
            0 => "\"25\"".to_string(),
            1 => "\"-7\"".to_string(),
            2 => "\"007\"".to_string(),
            3 => format!("{}", rng.below(1000)),
            4 => "\"abc\\n\"".to_string(),
            5 if depth < 5 => gen_ir_doc(tokens, rng, depth + 1),
            6 if depth < 5 => format!("[{}]", gen_ir_doc(tokens, rng, depth + 1)),
            _ => "\"1\"".to_string(),
        };
        parts.push(format!("\"{k}\"{}:{}{val}", if rng.chance(1, 3) { " " } else { "" }, if rng.chance(1, 3) { " " } else { "" }));
        if rng.chance(1, 10) {
            parts.push(format!("\"{k}\":\"1\""));
        }
    }
    // Make sure a declared pointer is often present.
    if depth == 0 && rng.chance(2, 3) {
        if let Some(t) = rng.pick(tokens) {
            let mut leaf = if rng.chance(1, 2) { "\"42\"".to_string() } else { "42".to_string() };
            for tok in t.iter().skip(1).rev() {
                leaf = format!("{{\"{}\":{leaf}}}", json_escape_key(tok, rng));
            }
            if let Some(first) = t.first() {
                parts.push(format!("\"{}\":{leaf}", json_escape_key(first, rng)));
            }
        }
    }
    format!("{{{}}}", parts.join(","))
}

fn gen_ir_config(rng: &mut Rng) -> (Config, Vec<Vec<String>>) {
    let mut cfg = Config::new(rng.range_usize(1, 8)).unwrap_or_default();
    let mut tokens = Vec::new();
    for _ in 0..rng.range_usize(1, 3) {
        let depth = rng.range_usize(1, 4);
        let toks: Vec<String> = (0..depth).map(|_| rng.pick(&KEYS).map(|k| decoded(k)).unwrap_or_default()).collect();
        let ptr: String = toks.iter().map(|t| format!("/{}", t.replace('~', "~0").replace('/', "~1"))).collect();
        if cfg.add_int(&ptr, tokenizer::IntRule::default()).is_ok() {
            tokens.push(toks);
        }
    }
    (cfg, tokens)
}

fn decision_matches_chunking(cfg: &Config, body: &[u8], rng: &mut Rng) -> bool {
    let whole = plan(cfg, body);
    let mut t = Tokenizer::new(cfg);
    let mut at = 0usize;
    for sz in random_chunks(body.len(), rng) {
        let end = (at + sz).min(body.len());
        t.feed(body.get(at..end).unwrap_or(&[]));
        at = end;
    }
    t.feed(body.get(at..).unwrap_or(&[]));
    t.finish() == whole
}

fn splice_is_minimal(cfg: &Config, body: &[u8]) -> Result<(), String> {
    let d = plan(cfg, body);
    let spans = d.splice_spans();
    let mut buf = body.to_vec();
    let n = compact_in_place(&mut buf, spans).map_err(|e| format!("compact refused the planned spans: {e:?}"))?;
    buf.truncate(n);
    if n != length_after_splice(body.len(), spans) {
        return Err("length_after_splice disagrees with compaction".into());
    }
    if spans.iter().any(|&(a, b)| body.get(a) != Some(&b'"') || body.get(b) != Some(&b'"') || a >= b) {
        return Err("a span does not point at two quote bytes".into());
    }
    match only_quotes_removed(body, &buf) {
        Some(k) if k == spans.len() * 2 => Ok(()),
        _ => Err("the output is not the input minus exactly the span quote bytes".into()),
    }
}

/// I-4, I-15 and I-16 over `Gen_ir`: arbitrary valid pointer sets (escaped keys, duplicates, depths),
/// random chunking, and the host model with random stream termination. Runs against the native
/// tokenizer and host model; the Wasm module is certified against the same properties by GO-2 `[VERIFY-BUILD]`.
pub fn interpreter_properties(seed: u64, cases: u64) -> Result<Vec<&'static str>, Failure> {
    let mut rng = Rng::new(seed);
    let mut seen: BTreeSet<&'static str> = BTreeSet::new();
    for i in 0..cases.max(1) {
        let (cfg, tokens) = gen_ir_config(&mut rng);
        let mut body = gen_ir_doc(&tokens, &mut rng, 0).into_bytes();
        if rng.chance(1, 6) {
            body = {
                let mut r2 = rng.clone();
                let mut b = body.clone();
                if !b.is_empty() {
                    let at = r2.below(b.len() as u64) as usize;
                    b.remove(at);
                }
                b
            };
        }
        let fails_15 = |b: &[u8]| !decision_matches_chunking(&cfg, b, &mut Rng::new(seed ^ i));
        if fails_15(&body) {
            let shrunk = shrink(&body, 2_000, &mut |b| fails_15(b));
            return Err(Failure::new("I-15", "OBSERVE", "decision depends on chunking").with_input(shrunk, "Gen_ir").with_seed(seed));
        }
        seen.insert("I-15");
        if let Err(e) = splice_is_minimal(&cfg, &body) {
            let shrunk = shrink(&body, 2_000, &mut |b| splice_is_minimal(&cfg, b).is_err());
            return Err(Failure::new("I-2B", "ENFORCE", e).with_input(shrunk, "Gen_ir").with_seed(seed));
        }
        // I-16 with the host model and a random termination.
        let model = NativeFilter::from_config(cfg.clone(), "POST", "/p", &["application/json"], "ir");
        let term = Termination::ABNORMAL.get(rng.below(6) as usize).copied().unwrap_or(Termination::Reset);
        let chunks = random_chunks(body.len(), &mut rng);
        let cut = rng.range_usize(0, chunks.len());
        let req = Request::new("POST", "/p", Some("application/json"), &body, Framing::H2NoContentLength).with_chunks(chunks).with_termination(term, cut);
        for mode in MODES {
            let o = model.run(mode, UpstreamProto::H1, &req);
            if o.gauge_after != o.gauge_before {
                return Err(Failure::new("I-16", mode.as_str(), format!("gauge leaks after {term:?}")).with_input(body, "Gen_ir").with_seed(seed));
            }
        }
        seen.insert("I-16");
    }
    // I-4: worst-case inputs finish and stay within max_spans, per size class.
    let mut cfg = Config::new(4).unwrap_or_default();
    let _ = cfg.add_int("/limit", tokenizer::IntRule::default());
    for size in [1_024usize, 16_384, 65_536] {
        for body in [
            format!("{}{}", "[".repeat(size / 2), "]".repeat(size / 2)),
            format!("{{\"limit\":\"{}\"}}", "\\u0041".repeat(size / 6)),
            format!("[{}]", "{\"limit\":\"1\"},".repeat(size / 16)),
        ] {
            let d = plan(&cfg, body.as_bytes());
            if d.spans.len() > cfg.max_spans() {
                return Err(Failure::new("I-4", "ENFORCE", "more spans than max_spans").with_input(body.into_bytes(), "worst case").with_seed(seed));
            }
        }
    }
    seen.insert("I-4");
    Ok(seen.into_iter().collect())
}
