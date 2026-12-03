//! The seam between the checks and whatever runs the traffic.
//!
//! Every invariant is written against `Pipeline`: send one downstream request, observe the upstream
//! message, the local reply, the bytes that reached the upstream socket, the filter counters and the
//! buffered-stream gauge. `model::NativeFilter` implements it natively (fast, shrinkable, used by the
//! tests). A GO-2 run implements it over the real `envoy-ref` and `envoy-graft` containers; that
//! implementation is `[VERIFY-BUILD]` and is not part of this crate yet.

use crate::policy::NormalizationPolicy;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Mode {
    Off,
    Observe,
    Enforce,
}

impl Mode {
    pub fn as_str(self) -> &'static str {
        match self {
            Mode::Off => "OFF",
            Mode::Observe => "OBSERVE",
            Mode::Enforce => "ENFORCE",
        }
    }
}

/// Downstream framing (I-7).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Framing {
    H1ContentLength,
    H1Chunked,
    H2WithContentLength,
    H2NoContentLength,
    H2Trailers,
    H2EmptyEndStreamOnHeaders,
    H2EmptyDataEndStream,
}

impl Framing {
    pub const ALL: [Framing; 7] = [
        Framing::H1ContentLength,
        Framing::H1Chunked,
        Framing::H2WithContentLength,
        Framing::H2NoContentLength,
        Framing::H2Trailers,
        Framing::H2EmptyEndStreamOnHeaders,
        Framing::H2EmptyDataEndStream,
    ];

    /// Does the request header map carry `content-length`? It decides upstream framing (I-3).
    pub fn has_content_length(self) -> bool {
        matches!(self, Framing::H1ContentLength | Framing::H2WithContentLength)
    }

    /// Framings whose body is empty by definition.
    pub fn forces_empty_body(self) -> bool {
        matches!(self, Framing::H2EmptyEndStreamOnHeaders | Framing::H2EmptyDataEndStream)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum UpstreamProto {
    H1,
    H2,
}

/// How a stream ends (I-16). `EndOfStream` is the normal end.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Termination {
    EndOfStream,
    Reset,
    ClientDisconnect,
    IdleTimeout,
    LocalReply,
    Trap,
    CancelledExpect,
}

impl Termination {
    pub const ABNORMAL: [Termination; 6] = [
        Termination::Reset,
        Termination::ClientDisconnect,
        Termination::IdleTimeout,
        Termination::LocalReply,
        Termination::Trap,
        Termination::CancelledExpect,
    ];
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Request {
    pub method: String,
    /// Path plus optional query, as sent.
    pub target: String,
    /// Lowercase names. Framing headers are derived from `framing` by `Request::new`.
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
    pub framing: Framing,
    /// Body chunk sizes as delivered to the filter. Empty means one chunk. The last chunk takes any remainder.
    pub chunks: Vec<usize>,
    pub termination: Termination,
    /// For an abnormal termination: how many body chunks arrived first.
    pub cut_after_chunks: usize,
    /// Epoch seconds the filter sees as now (I-8).
    pub now: u64,
}

impl Request {
    pub fn new(method: &str, target: &str, content_type: Option<&str>, body: &[u8], framing: Framing) -> Request {
        let body: Vec<u8> = if framing.forces_empty_body() { Vec::new() } else { body.to_vec() };
        let mut headers = vec![
            ("host".to_string(), "api.test".to_string()),
            ("user-agent".to_string(), "wg-verifier".to_string()),
            ("accept".to_string(), "application/json".to_string()),
        ];
        if let Some(ct) = content_type {
            headers.push(("content-type".to_string(), ct.to_string()));
        }
        if framing.has_content_length() {
            headers.push(("content-length".to_string(), body.len().to_string()));
        }
        Request {
            method: method.to_string(),
            target: target.to_string(),
            headers,
            body,
            framing,
            chunks: Vec::new(),
            termination: Termination::EndOfStream,
            cut_after_chunks: 0,
            now: 0,
        }
    }

    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers.iter().find(|(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| v.as_str())
    }

    pub fn with_header(mut self, name: &str, value: &str) -> Request {
        self.headers.push((name.to_ascii_lowercase(), value.to_string()));
        self
    }

    pub fn with_chunks(mut self, chunks: Vec<usize>) -> Request {
        self.chunks = chunks;
        self
    }

    pub fn with_now(mut self, now: u64) -> Request {
        self.now = now;
        self
    }

    pub fn with_termination(mut self, t: Termination, cut_after_chunks: usize) -> Request {
        self.termination = t;
        self.cut_after_chunks = cut_after_chunks;
        self
    }

    /// The body split as the filter receives it.
    pub fn slices(&self) -> Vec<&[u8]> {
        let mut out = Vec::new();
        let mut at = 0usize;
        for &n in &self.chunks {
            if at >= self.body.len() {
                break;
            }
            let end = at.saturating_add(n.max(1)).min(self.body.len());
            out.push(self.body.get(at..end).unwrap_or(&[]));
            at = end;
        }
        if at < self.body.len() {
            out.push(self.body.get(at..).unwrap_or(&[]));
        }
        out
    }
}

/// The request as it reaches the upstream socket, parsed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UpstreamMsg {
    pub method: String,
    pub target: String,
    pub headers: Vec<(String, String)>,
    pub trailers: Vec<(String, String)>,
    /// De-framed body bytes.
    pub body: Vec<u8>,
}

impl UpstreamMsg {
    fn all(&self, name: &str) -> Vec<&str> {
        self.headers.iter().filter(|(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| v.as_str()).collect()
    }
}

/// I-3: never both `content-length` and `transfer-encoding`; `content-length` equals the forwarded body length.
pub fn framing_violation(m: &UpstreamMsg) -> Option<String> {
    let cl = m.all("content-length");
    let te = m.all("transfer-encoding");
    if !cl.is_empty() && !te.is_empty() {
        return Some("both content-length and transfer-encoding".into());
    }
    if cl.len() > 1 {
        return Some("more than one content-length".into());
    }
    if let Some(v) = cl.first() {
        match v.parse::<usize>() {
            Ok(n) if n == m.body.len() => {}
            _ => return Some(format!("content-length {v} but {} body bytes", m.body.len())),
        }
    }
    None
}

/// What the filter decided, comparable across modes and chunkings (I-15).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Dec {
    pub outcome: String,
    pub spans: Vec<(usize, usize)>,
    pub status: Option<u16>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Counters {
    /// Times the graft filter ran on a request (stays 0 outside the route scope, I-6).
    pub filter_runs: u64,
    pub decisions: u64,
    pub acted: u64,
    pub bypass: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Observation {
    pub upstream: Option<UpstreamMsg>,
    pub reply: Option<u16>,
    /// Bytes written to the upstream socket (0 after a Block, I-2A).
    pub upstream_bytes: usize,
    pub counters: Counters,
    pub gauge_before: i64,
    pub gauge_after: i64,
    pub decision: Option<Dec>,
    /// Envoy's codec rejected the request before any filter saw it (`ENVOY_REJECTS`, I-7).
    pub codec_rejected: bool,
}

pub trait Pipeline {
    fn name(&self) -> String;
    fn run(&self, mode: Mode, upstream: UpstreamProto, req: &Request) -> Observation;
}

fn normalized(m: &UpstreamMsg, policy: &NormalizationPolicy, framing: bool) -> Vec<(String, String)> {
    let mut v: Vec<(String, String)> = m
        .headers
        .iter()
        .filter(|(k, _)| !policy.is_volatile(k))
        .filter(|(k, _)| framing || !(k.eq_ignore_ascii_case("content-length") || k.eq_ignore_ascii_case("transfer-encoding")))
        .map(|(k, v)| (k.to_ascii_lowercase(), v.clone()))
        .collect();
    v.sort();
    v
}

/// Compare two upstream messages as request line, header multiset and de-framed body, after
/// `policy/normalization.toml` (I-1, REQ-V-06.2). `with_framing` also compares framing headers.
pub fn message_diff(a: &UpstreamMsg, b: &UpstreamMsg, policy: &NormalizationPolicy, with_framing: bool) -> Option<String> {
    if a.method != b.method || a.target != b.target {
        return Some(format!("request line {} {} vs {} {}", a.method, a.target, b.method, b.target));
    }
    if normalized(a, policy, with_framing) != normalized(b, policy, with_framing) {
        return Some("header multiset differs".into());
    }
    if a.trailers != b.trailers {
        return Some("trailers differ".into());
    }
    if a.body != b.body {
        return Some(format!("body differs ({} vs {} bytes)", a.body.len(), b.body.len()));
    }
    None
}

/// Whole-observation comparison used by I-1 and I-2B-obs.
pub fn observation_diff(a: &Observation, b: &Observation, policy: &NormalizationPolicy) -> Option<String> {
    if a.reply != b.reply {
        return Some(format!("reply {:?} vs {:?}", a.reply, b.reply));
    }
    match (&a.upstream, &b.upstream) {
        (Some(x), Some(y)) => message_diff(x, y, policy, true),
        (None, None) => None,
        _ => Some("one side reached the upstream, the other did not".into()),
    }
}
