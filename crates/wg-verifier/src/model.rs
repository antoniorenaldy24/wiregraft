//! Native model of Envoy plus one graft slot: the speed and shrinking harness of design §6.1.4.
//!
//! It models what the invariants look at: route matching, the §7.3 eligibility rules, the state machine
//! (buffer in ENFORCE, stream in OBSERVE, one decision per request, one gauge decrement per termination),
//! Envoy-owned header injection and upstream framing. Splicing and decisions call the real `tokenizer`
//! crate. It is not Envoy: query handling, path normalization and codec rejects are `[VERIFY-BUILD]`
//! until the GO-2 `Pipeline` implementation runs the real containers.
//!
//! `Fault` injects the deliberately wrong behaviors of §6.9 (REQ-V-11).

use graft_ir::{GraftIr, BLOCK_TABLE};
use serde_json::Value;
use tokenizer::{compact_in_place, plan, Config, Tokenizer};

use crate::error::VerifyError;
use crate::pipeline::{
    Counters, Dec, Framing, Mode, Observation, Pipeline, Request, Termination, UpstreamMsg, UpstreamProto,
};
use crate::schema::RouteSchema;

pub const DEFAULT_MAX_BODY: usize = 65_536;

/// Deliberately wrong variants (§6.9). `None` is the correct implementation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Fault {
    None,
    /// The splice removes the byte after the closing quote instead of the closing quote.
    OffByOneSplice,
    /// `content-length` is not rewritten after a splice.
    StaleContentLength,
    /// The depth counter is a wrapping `u8` (Block `json_depth_exceeds`).
    DepthWrap,
    /// The buffered-stream gauge is not decremented on `RST_STREAM`.
    LeakingCounter,
    /// OBSERVE applies the splice to the forwarded request.
    ObserveMutates,
}

impl Fault {
    pub const MUTANTS: [Fault; 5] =
        [Fault::OffByOneSplice, Fault::StaleContentLength, Fault::DepthWrap, Fault::LeakingCounter, Fault::ObserveMutates];

    pub fn name(self) -> &'static str {
        match self {
            Fault::None => "none",
            Fault::OffByOneSplice => "off-by-one-splice",
            Fault::StaleContentLength => "stale-content-length",
            Fault::DepthWrap => "depth-wrap",
            Fault::LeakingCounter => "leaking-counter",
            Fault::ObserveMutates => "observe-mutates",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BlockTrigger {
    pub kind: String,
    pub pointer: Option<String>,
    pub limit: Option<u64>,
    pub status: u16,
}

#[derive(Debug, Clone)]
enum Act {
    None,
    Normalize(Box<Config>),
    Block(BlockTrigger),
}

#[derive(Debug, Clone)]
pub struct NativeFilter {
    label: String,
    salt: String,
    graft_in_slot: bool,
    method: String,
    path: String,
    media: Vec<String>,
    act: Act,
    max_body: usize,
    expires_at: u64,
    fault: Fault,
}

/// Deepest `{`/`[` nesting by a byte scan that ignores string contents.
pub fn max_depth(body: &[u8]) -> u64 {
    let (mut d, mut max, mut in_str, mut esc) = (0u64, 0u64, false, false);
    for &b in body {
        if in_str {
            if esc {
                esc = false;
            } else if b == b'\\' {
                esc = true;
            } else if b == b'"' {
                in_str = false;
            }
        } else {
            match b {
                b'"' => in_str = true,
                b'{' | b'[' => {
                    d += 1;
                    max = max.max(d);
                }
                b'}' | b']' => d = d.saturating_sub(1),
                _ => {}
            }
        }
    }
    max
}

fn essence_and_params(ct: &str) -> (String, Vec<(String, String)>) {
    let mut parts = ct.split(';');
    let essence = parts.next().unwrap_or("").trim().to_ascii_lowercase();
    let params = parts
        .filter_map(|p| p.split_once('='))
        .map(|(k, v)| (k.trim().to_ascii_lowercase(), v.trim().trim_matches('"').to_ascii_lowercase()))
        .collect();
    (essence, params)
}

impl NativeFilter {
    /// The `envoy-ref` side: same Envoy, the slot runs `wg-passthrough`.
    pub fn passthrough(salt: &str) -> NativeFilter {
        NativeFilter {
            label: format!("ref:{salt}"),
            salt: salt.to_string(),
            graft_in_slot: false,
            method: String::new(),
            path: String::new(),
            media: Vec::new(),
            act: Act::None,
            max_body: DEFAULT_MAX_BODY,
            expires_at: u64::MAX,
            fault: Fault::None,
        }
    }

    /// The `envoy-graft` side for a validated IR. Ranges come from the route schema.
    pub fn from_ir(ir: &GraftIr, schema: &RouteSchema, salt: &str) -> Result<NativeFilter, VerifyError> {
        let v = graft_ir::ir_value(ir).map_err(|e| VerifyError::IrInvalid(e.to_string()))?;
        let s = |p: &str| v.pointer(p).and_then(Value::as_str).map(str::to_string);
        let bad = |m: &'static str| VerifyError::IrInvalid(m.to_string());
        let method = s("/route_scope/method").ok_or_else(|| bad("route_scope.method"))?;
        let path = s("/route_scope/path").ok_or_else(|| bad("route_scope.path"))?;
        let media: Vec<String> = v
            .get("media_types")
            .and_then(Value::as_array)
            .map(|a| a.iter().filter_map(|x| x.as_str().map(|m| m.to_ascii_lowercase())).collect())
            .unwrap_or_default();
        let act = match s("/action").as_deref() {
            Some("NORMALIZE") => {
                let max_spans = v.pointer("/policy/max_spans").and_then(Value::as_u64).unwrap_or(1);
                let mut cfg = Config::new(usize::try_from(max_spans).unwrap_or(1))
                    .map_err(|e| VerifyError::IrInvalid(format!("max_spans: {e:?}")))?;
                for t in v.get("transforms").and_then(Value::as_array).map(Vec::as_slice).unwrap_or(&[]) {
                    let ptr = t.get("json_pointer").and_then(Value::as_str).ok_or_else(|| bad("transform pointer"))?;
                    match t.get("op").and_then(Value::as_str) {
                        Some("int_from_lexical") => {
                            let rule = schema.int_rule(ptr).ok_or_else(|| bad("int_from_lexical needs an integer field"))?;
                            cfg.add_int(ptr, rule).map_err(|e| VerifyError::IrInvalid(format!("pointer {ptr}: {e:?}")))?;
                        }
                        Some("bool_from_lexical") => {
                            cfg.add_bool(ptr).map_err(|e| VerifyError::IrInvalid(format!("pointer {ptr}: {e:?}")))?;
                        }
                        _ => return Err(bad("unknown transform op")),
                    }
                }
                Act::Normalize(Box::new(cfg))
            }
            Some("BLOCK") => {
                let t = v.get("trigger").ok_or_else(|| bad("trigger"))?;
                let kind = t.get("kind").and_then(Value::as_str).ok_or_else(|| bad("trigger.kind"))?.to_string();
                let status = BLOCK_TABLE
                    .iter()
                    .find(|e| serde_json::to_value(e.kind).ok().and_then(|k| k.as_str().map(|x| x == kind)).unwrap_or(false))
                    .map(|e| e.status)
                    .ok_or_else(|| bad("trigger kind is not in the block table"))?;
                Act::Block(BlockTrigger {
                    kind,
                    pointer: t.get("json_pointer").and_then(Value::as_str).map(str::to_string),
                    limit: t.get("limit").and_then(Value::as_u64),
                    status,
                })
            }
            _ => return Err(bad("action")),
        };
        Ok(NativeFilter {
            label: format!("graft:{salt}"),
            salt: salt.to_string(),
            graft_in_slot: true,
            method,
            path,
            media,
            act,
            max_body: DEFAULT_MAX_BODY,
            expires_at: u64::MAX,
            fault: Fault::None,
        })
    }

    /// A Normalize graft from a bare tokenizer configuration (interpreter-level properties, §6.2).
    pub fn from_config(cfg: Config, method: &str, path: &str, media: &[&str], salt: &str) -> NativeFilter {
        NativeFilter {
            label: format!("graft:{salt}"),
            salt: salt.to_string(),
            graft_in_slot: true,
            method: method.to_string(),
            path: path.to_string(),
            media: media.iter().map(|m| m.to_ascii_lowercase()).collect(),
            act: Act::Normalize(Box::new(cfg)),
            max_body: DEFAULT_MAX_BODY,
            expires_at: u64::MAX,
            fault: Fault::None,
        }
    }

    pub fn with_fault(mut self, f: Fault) -> NativeFilter {
        self.fault = f;
        self.label = format!("{}+{}", self.label, f.name());
        self
    }

    pub fn with_max_body(mut self, n: usize) -> NativeFilter {
        self.max_body = n;
        self
    }

    /// Epoch second after which the graft behaves exactly like mode OFF (I-8).
    pub fn with_expiry(mut self, expires_at: u64) -> NativeFilter {
        self.expires_at = expires_at;
        self
    }

    pub fn max_body(&self) -> usize {
        self.max_body
    }

    pub fn is_normalize(&self) -> bool {
        matches!(self.act, Act::Normalize(_))
    }

    pub fn block_trigger(&self) -> Option<&BlockTrigger> {
        match &self.act {
            Act::Block(t) => Some(t),
            _ => None,
        }
    }

    pub fn config(&self) -> Option<&Config> {
        match &self.act {
            Act::Normalize(c) => Some(c.as_ref()),
            _ => None,
        }
    }

    pub fn route_matches(&self, req: &Request) -> bool {
        let path = req.target.split('?').next().unwrap_or("");
        req.method == self.method && path == self.path
    }

    fn media_ok(&self, req: &Request) -> bool {
        let Some(ct) = req.header("content-type") else { return false };
        let (essence, params) = essence_and_params(ct);
        self.media.contains(&essence) && params.iter().all(|(k, v)| k != "charset" || v == "utf-8")
    }

    fn signed(req: &Request) -> bool {
        req.headers.iter().any(|(k, _)| k.ends_with("-signature") || k == "signature")
    }

    fn encoded(req: &Request) -> bool {
        req.header("content-encoding").is_some_and(|v| !v.trim().eq_ignore_ascii_case("identity"))
    }

    fn forward(&self, up: UpstreamProto, req: &Request, body: &[u8], cl: Option<String>) -> UpstreamMsg {
        let mut headers: Vec<(String, String)> = req
            .headers
            .iter()
            .filter(|(k, _)| k != "content-length" && k != "transfer-encoding")
            .cloned()
            .collect();
        // Envoy-owned fields (policy/normalization.toml).
        headers.push(("x-request-id".into(), format!("{}-{}", self.salt, body.len())));
        headers.push(("x-forwarded-proto".into(), "http".into()));
        headers.push(("x-envoy-expected-rq-timeout-ms".into(), "15000".into()));
        if req.header("traceparent").is_none() {
            headers.push(("traceparent".into(), format!("00-{:032x}-{:016x}-01", body.len(), self.salt.len())));
        }
        let trailers: Vec<(String, String)> =
            if req.framing == Framing::H2Trailers { vec![("x-trailer".into(), "1".into())] } else { Vec::new() };
        if req.framing.has_content_length() {
            let value = cl.or_else(|| req.header("content-length").map(str::to_string)).unwrap_or_default();
            headers.push(("content-length".into(), value));
        } else if up == UpstreamProto::H1 && (!body.is_empty() || !trailers.is_empty()) {
            headers.push(("transfer-encoding".into(), "chunked".into()));
        }
        UpstreamMsg { method: req.method.clone(), target: req.target.clone(), headers, trailers, body: body.to_vec() }
    }

    fn splice(&self, body: &[u8], spans: &[(usize, usize)]) -> Option<Vec<u8>> {
        let spans: Vec<(usize, usize)> = if self.fault == Fault::OffByOneSplice {
            spans.iter().map(|&(a, b)| if b + 1 < body.len() { (a, b + 1) } else { (a, b) }).collect()
        } else {
            spans.to_vec()
        };
        let mut buf = body.to_vec();
        let n = compact_in_place(&mut buf, &spans).ok()?;
        buf.truncate(n);
        Some(buf)
    }

    /// Shared decision function: OBSERVE feeds the tokenizer chunk by chunk, ENFORCE plans the whole body (I-15).
    fn decide_normalize(cfg: &Config, mode: Mode, slices: &[&[u8]], whole: &[u8]) -> tokenizer::Decision {
        if mode == Mode::Observe {
            let mut t = Tokenizer::new(cfg);
            for s in slices {
                t.feed(s);
            }
            t.finish()
        } else {
            plan(cfg, whole)
        }
    }

    fn block_status(&self, trig: &BlockTrigger, req: &Request, body: &[u8]) -> Option<u16> {
        let encoded = Self::encoded(req);
        let hit = match trig.kind.as_str() {
            "unsupported_content_encoding" => encoded,
            "body_exceeds" => !encoded && trig.limit.is_some_and(|l| body.len() as u64 > l),
            _ if encoded || body.len() > self.max_body => false,
            "invalid_utf8" => plan(&Config::default(), body).syntax == Err(tokenizer::SyntaxClass::InvalidUtf8),
            "json_syntax_error" => matches!(
                plan(&Config::default(), body).syntax,
                Err(tokenizer::SyntaxClass::Unterminated) | Err(tokenizer::SyntaxClass::Trailing) | Err(tokenizer::SyntaxClass::Other)
            ),
            "string_contains_nul" => serde_json::from_slice::<Value>(body)
                .ok()
                .and_then(|v| trig.pointer.as_deref().and_then(|p| v.pointer(p).and_then(Value::as_str).map(|s| s.contains('\0'))))
                .unwrap_or(false),
            "json_depth_exceeds" => {
                let d = max_depth(body);
                let d = if self.fault == Fault::DepthWrap { d % 256 } else { d };
                trig.limit.is_some_and(|l| d > l)
            }
            _ => false,
        };
        hit.then_some(trig.status)
    }
}

fn wire_len(m: &UpstreamMsg) -> usize {
    let head: usize = m.headers.iter().map(|(k, v)| k.len() + v.len() + 4).sum();
    m.method.len() + m.target.len() + 12 + head + m.body.len()
}

impl Pipeline for NativeFilter {
    fn name(&self) -> String {
        self.label.clone()
    }

    fn run(&self, mode: Mode, up: UpstreamProto, req: &Request) -> Observation {
        let slices = req.slices();
        let terminated = req.termination != Termination::EndOfStream;
        let delivered = if terminated { req.cut_after_chunks.min(slices.len()) } else { slices.len() };
        let got: Vec<u8> = slices.iter().take(delivered).flat_map(|s| s.iter().copied()).collect();
        let in_scope = self.route_matches(req);
        let effective = if req.now >= self.expires_at { Mode::Off } else { mode };
        let active = self.graft_in_slot && in_scope && effective != Mode::Off && !matches!(self.act, Act::None);

        let mut counters = Counters::default();
        let mut obs = Observation {
            upstream: None,
            reply: None,
            upstream_bytes: 0,
            counters,
            gauge_before: 0,
            gauge_after: 0,
            decision: None,
            codec_rejected: false,
        };
        let finish = |mut o: Observation, msg: Option<UpstreamMsg>| -> Observation {
            o.upstream_bytes = msg.as_ref().map_or(0, wire_len);
            o.upstream = msg;
            o
        };

        if !active {
            let msg = if terminated { self.forward(up, req, &got, None) } else { self.forward(up, req, &req.body, None) };
            return finish(obs, Some(msg));
        }
        counters.filter_runs = 1;

        // Eligibility (§7.3): same in OBSERVE and ENFORCE.
        let basic = self.media_ok(req) && !Self::signed(req);
        let eos_on_headers = req.framing == Framing::H2EmptyEndStreamOnHeaders;
        let buffering = effective == Mode::Enforce && basic && !eos_on_headers;
        let mut gauge = 0i64;
        if buffering {
            gauge += 1;
        }

        if terminated {
            if buffering && !(self.fault == Fault::LeakingCounter && req.termination == Termination::Reset) {
                gauge -= 1;
            }
            obs.gauge_after = gauge;
            obs.counters = counters;
            let msg = (effective == Mode::Observe).then(|| self.forward(up, req, &got, None));
            return finish(obs, msg);
        }

        let body: &[u8] = &req.body;
        let mut out_msg = None;
        match &self.act {
            Act::None => {}
            Act::Normalize(cfg) => {
                let encoded = Self::encoded(req);
                if !basic || encoded || body.len() > self.max_body {
                    counters.bypass = 1;
                } else {
                    let d = Self::decide_normalize(cfg, effective, &slices, body);
                    counters.decisions = 1;
                    let spans = d.splice_spans().to_vec();
                    obs.decision = Some(Dec { outcome: format!("{:?}/{:?}", d.outcome, d.syntax), spans: spans.clone(), status: None });
                    if !spans.is_empty() {
                        counters.acted = 1;
                    }
                    let apply = !spans.is_empty() && (effective == Mode::Enforce || self.fault == Fault::ObserveMutates);
                    if apply {
                        if let Some(new) = self.splice(body, &spans) {
                            let cl = (self.fault != Fault::StaleContentLength).then(|| new.len().to_string());
                            out_msg = Some(self.forward(up, req, &new, cl));
                        }
                    }
                }
            }
            Act::Block(trig) => {
                if !basic {
                    counters.bypass = 1;
                } else {
                    let status = self.block_status(trig, req, body);
                    counters.decisions = 1;
                    obs.decision = Some(Dec {
                        outcome: if status.is_some() { "Block".into() } else { "Pass".into() },
                        spans: Vec::new(),
                        status,
                    });
                    if let Some(s) = status {
                        counters.acted = 1;
                        if effective == Mode::Enforce {
                            obs.reply = Some(s);
                            if buffering {
                                gauge -= 1;
                            }
                            obs.gauge_after = gauge;
                            obs.counters = counters;
                            return finish(obs, None);
                        }
                    }
                }
            }
        }
        if buffering {
            gauge -= 1;
        }
        obs.gauge_after = gauge;
        obs.counters = counters;
        let msg = out_msg.unwrap_or_else(|| self.forward(up, req, body, None));
        finish(obs, Some(msg))
    }
}
