//! Tap receiver, RAM ring and typed features (design §6.8, §9.2, §9.3; REQ-CT-10, REQ-CT-11.1).
//!
//! - Tap messages arrive over a Unix socket as JSON Lines (Envoy `TraceWrapper` with a
//!   `socket_buffered_trace`). `read` events are the request, `write` events the response.
//! - Truncation is counted from `read_truncated`.
//! - Raw bytes are copied only into the RAM ring (guardable routes only, TTL ≤ 15 min, oldest dropped
//!   first). Every buffer that held raw bytes is zeroized after copying: the input line, the decoded
//!   base64, and the strings inside the parsed JSON. Allocations made inside `serde_json` while parsing are
//!   outside this crate's reach; swap and core dumps are disabled in the container for that reason.
//! - Typed features only: enums, route ids from the route table and pointers from the spec's own pointer
//!   set. No text from a request is ever emitted.

use std::collections::{BTreeSet, VecDeque};

use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use serde::Serialize;
use serde_json::Value;
use zeroize::{Zeroize, Zeroizing};

use crate::types::RouteEntry;

/// The ring's TTL can never exceed 15 minutes.
pub const MAX_TTL_MS: u64 = 15 * 60 * 1000;
/// A tap line larger than this is dropped (and counted).
pub const MAX_TAP_LINE: usize = 1 << 20;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
pub enum StatusClass {
    #[serde(rename = "2xx")]
    S2xx,
    #[serde(rename = "400")]
    S400,
    #[serde(rename = "413")]
    S413,
    #[serde(rename = "415")]
    S415,
    #[serde(rename = "422")]
    S422,
    #[serde(rename = "5xx")]
    S5xx,
    #[serde(rename = "other")]
    Other,
}

impl StatusClass {
    pub fn of(status: Option<u16>) -> StatusClass {
        match status {
            Some(200..=299) => StatusClass::S2xx,
            Some(400) => StatusClass::S400,
            Some(413) => StatusClass::S413,
            Some(415) => StatusClass::S415,
            Some(422) => StatusClass::S422,
            Some(500..=599) => StatusClass::S5xx,
            _ => StatusClass::Other,
        }
    }

    pub fn is_rejection(self) -> bool {
        matches!(self, StatusClass::S400 | StatusClass::S422)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum MediaClass {
    Json,
    JsonPlus,
    Form,
    Text,
    None,
    Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum CharsetClass {
    Utf8,
    Absent,
    Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SyntaxErrorClass {
    InvalidUtf8,
    Unterminated,
    Trailing,
    Depth,
    Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
pub enum SizeBucket {
    #[serde(rename = "empty")]
    Empty,
    #[serde(rename = "lt_1k")]
    Lt1k,
    #[serde(rename = "lt_16k")]
    Lt16k,
    #[serde(rename = "lt_256k")]
    Lt256k,
    #[serde(rename = "ge_256k")]
    Ge256k,
}

impl SizeBucket {
    pub fn of(n: usize) -> SizeBucket {
        match n {
            0 => SizeBucket::Empty,
            1..=1023 => SizeBucket::Lt1k,
            1024..=16_383 => SizeBucket::Lt16k,
            16_384..=262_143 => SizeBucket::Lt256k,
            _ => SizeBucket::Ge256k,
        }
    }
}

/// The only things the incident engine (and anything downstream, including agents) ever sees.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Features {
    pub route_id: Option<String>,
    pub status_class: StatusClass,
    pub media_class: MediaClass,
    pub charset_class: CharsetClass,
    pub quoted_int_at: Vec<String>,
    pub syntax_error_class: Option<SyntaxErrorClass>,
    pub size_bucket: SizeBucket,
}

/// A parsed HTTP/1.1 request (in memory only).
struct ParsedRequest {
    method: String,
    path: String,
    content_type: Option<String>,
    body: Zeroizing<Vec<u8>>,
}

fn find(hay: &[u8], needle: &[u8]) -> Option<usize> {
    hay.windows(needle.len()).position(|w| w == needle)
}

fn dechunk(mut rest: &[u8]) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    loop {
        let eol = find(rest, b"\r\n")?;
        let size_text = std::str::from_utf8(rest.get(..eol)?).ok()?;
        let size = usize::from_str_radix(size_text.split(';').next()?.trim(), 16).ok()?;
        rest = rest.get(eol + 2..)?;
        if size == 0 {
            return Some(out);
        }
        out.extend_from_slice(rest.get(..size)?);
        rest = rest.get(size + 2..)?;
    }
}

fn parse_request(raw: &[u8]) -> Option<ParsedRequest> {
    let head_end = find(raw, b"\r\n\r\n")?;
    let head = std::str::from_utf8(raw.get(..head_end)?).ok()?;
    let mut lines = head.split("\r\n");
    let mut rl = lines.next()?.split(' ');
    let (method, target) = (rl.next()?.to_string(), rl.next()?);
    let path = target.split('?').next().unwrap_or("").to_string();
    let mut content_type = None;
    let mut content_length = None;
    let mut chunked = false;
    for l in lines {
        let (k, v) = l.split_once(':')?;
        match k.trim().to_ascii_lowercase().as_str() {
            "content-type" => content_type = Some(v.trim().to_string()),
            "content-length" => content_length = v.trim().parse::<usize>().ok(),
            "transfer-encoding" => chunked = v.to_ascii_lowercase().contains("chunked"),
            _ => {}
        }
    }
    let rest = raw.get(head_end + 4..)?;
    let body = if chunked {
        dechunk(rest).unwrap_or_else(|| rest.to_vec())
    } else {
        match content_length {
            Some(n) => rest.get(..n.min(rest.len()))?.to_vec(),
            None => rest.to_vec(),
        }
    };
    Some(ParsedRequest { method, path, content_type, body: Zeroizing::new(body) })
}

fn parse_status(raw: &[u8]) -> Option<u16> {
    let line_end = find(raw, b"\r\n").unwrap_or(raw.len());
    let line = std::str::from_utf8(raw.get(..line_end)?).ok()?;
    let mut parts = line.split(' ');
    let proto = parts.next()?;
    if !proto.starts_with("HTTP/") {
        return None;
    }
    parts.next()?.parse().ok()
}

fn media_and_charset(ct: Option<&str>) -> (MediaClass, CharsetClass) {
    let Some(ct) = ct else { return (MediaClass::None, CharsetClass::Absent) };
    let mut parts = ct.split(';');
    let essence = parts.next().unwrap_or("").trim().to_ascii_lowercase();
    let media = match essence.as_str() {
        "application/json" => MediaClass::Json,
        e if e.starts_with("application/") && e.ends_with("+json") => MediaClass::JsonPlus,
        "application/x-www-form-urlencoded" | "multipart/form-data" => MediaClass::Form,
        e if e.starts_with("text/") => MediaClass::Text,
        "" => MediaClass::None,
        _ => MediaClass::Other,
    };
    let mut charset = CharsetClass::Absent;
    for p in parts {
        if let Some((k, v)) = p.split_once('=') {
            if k.trim().eq_ignore_ascii_case("charset") {
                let v = v.trim().trim_matches('"').to_ascii_lowercase();
                charset = if v == "utf-8" || v == "utf8" { CharsetClass::Utf8 } else { CharsetClass::Other };
            }
        }
    }
    (media, charset)
}

fn syntax_class(body: &[u8]) -> Option<SyntaxErrorClass> {
    use tokenizer::SyntaxClass;
    match tokenizer::plan(&tokenizer::Config::default(), body).syntax {
        Ok(()) => None,
        Err(SyntaxClass::InvalidUtf8) => Some(SyntaxErrorClass::InvalidUtf8),
        Err(SyntaxClass::Unterminated) => Some(SyntaxErrorClass::Unterminated),
        Err(SyntaxClass::Trailing) => Some(SyntaxErrorClass::Trailing),
        Err(SyntaxClass::Depth) => Some(SyntaxErrorClass::Depth),
        Err(SyntaxClass::Other) => Some(SyntaxErrorClass::Other),
    }
}

fn lexical_int(s: &str) -> bool {
    let d = s.strip_prefix('-').unwrap_or(s);
    (s == "0") || (!d.is_empty() && !d.starts_with('0') && d.bytes().all(|b| b.is_ascii_digit()))
}

/// Pointers of the spec's integer set whose value in `body` is a quoted lexical integer.
fn quoted_ints(body: &[u8], pointers: &[String]) -> Vec<String> {
    let Ok(mut v) = serde_json::from_slice::<Value>(body) else { return Vec::new() };
    let out = pointers.iter().filter(|p| v.pointer(p).and_then(Value::as_str).is_some_and(lexical_int)).cloned().collect();
    wipe(&mut v);
    out
}

/// Zeroize every string inside a parsed JSON value.
pub fn wipe(v: &mut Value) {
    match v {
        Value::String(s) => s.zeroize(),
        Value::Array(a) => a.iter_mut().for_each(wipe),
        Value::Object(m) => m.values_mut().for_each(wipe),
        _ => {}
    }
}

/// Typed features of one request/response pair. Only data from `routes` names anything.
pub fn features(routes: &[RouteEntry], request: &[u8], response: &[u8]) -> Features {
    let status = parse_status(response);
    let Some(req) = parse_request(request) else {
        return Features {
            route_id: None,
            status_class: StatusClass::of(status),
            media_class: MediaClass::None,
            charset_class: CharsetClass::Absent,
            quoted_int_at: Vec::new(),
            syntax_error_class: None,
            size_bucket: SizeBucket::of(request.len()),
        };
    };
    let route = routes.iter().find(|r| r.matches(&req.method, &req.path));
    let (media_class, charset_class) = media_and_charset(req.content_type.as_deref());
    let json_like = matches!(media_class, MediaClass::Json | MediaClass::JsonPlus);
    Features {
        route_id: route.map(|r| r.route_id.clone()),
        status_class: StatusClass::of(status),
        media_class,
        charset_class,
        quoted_int_at: match (route, json_like) {
            (Some(r), true) => quoted_ints(&req.body, &r.integer_pointers()),
            _ => Vec::new(),
        },
        syntax_error_class: if json_like { syntax_class(&req.body) } else { None },
        size_bucket: SizeBucket::of(req.body.len()),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SampleKind {
    Accepted,
    Poison,
}

#[derive(Debug)]
pub struct RingEntry {
    pub at_ms: u64,
    pub route_id: String,
    pub kind: SampleKind,
    pub bytes: Zeroizing<Vec<u8>>,
}

/// RAM-only ring of raw request bytes. Zeroized on eviction (drop).
#[derive(Debug)]
pub struct RawRing {
    ttl_ms: u64,
    max_entries: usize,
    max_bytes: usize,
    bytes: usize,
    entries: VecDeque<RingEntry>,
    pub evicted: u64,
}

impl RawRing {
    pub fn new(ttl_ms: u64, max_entries: usize, max_bytes: usize) -> RawRing {
        RawRing { ttl_ms: ttl_ms.min(MAX_TTL_MS), max_entries, max_bytes, bytes: 0, entries: VecDeque::new(), evicted: 0 }
    }

    pub fn ttl_ms(&self) -> u64 {
        self.ttl_ms
    }

    pub fn expire(&mut self, now_ms: u64) {
        while self.entries.front().is_some_and(|e| now_ms.saturating_sub(e.at_ms) > self.ttl_ms) {
            self.pop_oldest();
        }
    }

    fn pop_oldest(&mut self) {
        if let Some(e) = self.entries.pop_front() {
            self.bytes = self.bytes.saturating_sub(e.bytes.len());
            self.evicted = self.evicted.saturating_add(1);
        }
    }

    pub fn push(&mut self, now_ms: u64, route_id: &str, kind: SampleKind, raw: &[u8]) {
        self.expire(now_ms);
        if raw.len() > self.max_bytes {
            return;
        }
        while !self.entries.is_empty() && (self.entries.len() >= self.max_entries || self.bytes + raw.len() > self.max_bytes) {
            self.pop_oldest();
        }
        self.bytes += raw.len();
        self.entries.push_back(RingEntry { at_ms: now_ms, route_id: route_id.to_string(), kind, bytes: Zeroizing::new(raw.to_vec()) });
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn bytes(&self) -> usize {
        self.bytes
    }

    pub fn entries(&self) -> impl Iterator<Item = &RingEntry> {
        self.entries.iter()
    }

    /// Copies for the verifier (sent only over the D2 Unix socket).
    pub fn corpus(&self, route_id: &str, kind: SampleKind) -> Vec<Zeroizing<Vec<u8>>> {
        self.entries.iter().filter(|e| e.route_id == route_id && e.kind == kind).map(|e| Zeroizing::new(e.bytes.to_vec())).collect()
    }
}

#[derive(Debug)]
pub struct TapReceiver {
    pub ring: RawRing,
    pub messages: u64,
    pub read_truncated: u64,
    pub malformed: u64,
    pub oversize: u64,
    sources: BTreeSet<String>,
}

pub const MAX_TRACKED_SOURCES: usize = 10_000;

fn collect(events: &[Value], side: &str) -> Result<Zeroizing<Vec<u8>>, String> {
    let mut out = Zeroizing::new(Vec::new());
    for e in events {
        let Some(d) = e.get(side).and_then(|s| s.get("data")) else { continue };
        if let Some(b) = d.get("as_bytes").and_then(Value::as_str) {
            let dec = Zeroizing::new(STANDARD.decode(b).map_err(|_| "as_bytes is not base64".to_string())?);
            out.extend_from_slice(&dec);
        } else if let Some(s) = d.get("as_string").and_then(Value::as_str) {
            out.extend_from_slice(s.as_bytes());
        }
    }
    Ok(out)
}

impl TapReceiver {
    pub fn new(ring: RawRing) -> TapReceiver {
        TapReceiver { ring, messages: 0, read_truncated: 0, malformed: 0, oversize: 0, sources: BTreeSet::new() }
    }

    /// Distinct client sources seen (hashed; the address itself is not kept).
    pub fn distinct_sources(&self) -> u64 {
        self.sources.len() as u64
    }

    pub fn reset_sources(&mut self) {
        self.sources.clear();
    }

    /// Ingest one tap line. The line is zeroized before returning, whatever the outcome.
    pub fn ingest(&mut self, now_ms: u64, routes: &[RouteEntry], line: &mut Vec<u8>) -> Option<Features> {
        let out = self.ingest_inner(now_ms, routes, line);
        line.zeroize();
        out
    }

    fn ingest_inner(&mut self, now_ms: u64, routes: &[RouteEntry], line: &[u8]) -> Option<Features> {
        if line.len() > MAX_TAP_LINE {
            self.oversize = self.oversize.saturating_add(1);
            return None;
        }
        let Ok(mut v) = serde_json::from_slice::<Value>(line) else {
            self.malformed = self.malformed.saturating_add(1);
            return None;
        };
        let result = self.parse_trace(now_ms, routes, &v);
        wipe(&mut v);
        if result.is_none() {
            self.malformed = self.malformed.saturating_add(1);
        }
        result
    }

    fn parse_trace(&mut self, now_ms: u64, routes: &[RouteEntry], v: &Value) -> Option<Features> {
        let t = v.get("socket_buffered_trace")?;
        self.messages = self.messages.saturating_add(1);
        if t.get("read_truncated").and_then(Value::as_bool) == Some(true) {
            self.read_truncated = self.read_truncated.saturating_add(1);
        }
        let events = t.get("events").and_then(Value::as_array)?;
        let request = collect(events, "read").ok()?;
        let response = collect(events, "write").ok()?;
        if let Some(addr) = t.pointer("/connection/remote_address/socket_address/address").and_then(Value::as_str) {
            if self.sources.len() < MAX_TRACKED_SOURCES {
                self.sources.insert(crate::canon::sha256_hex(addr.as_bytes()));
            }
        }
        let f = features(routes, &request, &response);
        let guardable = f.route_id.as_deref().is_some_and(|id| routes.iter().any(|r| r.route_id == id && r.guardable));
        if guardable {
            let kind = match f.status_class {
                StatusClass::S2xx => Some(SampleKind::Accepted),
                s if s.is_rejection() => Some(SampleKind::Poison),
                _ => None,
            };
            if let (Some(kind), Some(id)) = (kind, f.route_id.as_deref()) {
                self.ring.push(now_ms, id, kind, &request);
            }
        }
        Some(f)
    }
}
