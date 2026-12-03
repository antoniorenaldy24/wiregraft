//! Host model for wg-block: a per-stream fake Envoy with local replies and containment tracking.
//!
//! `Model` implements `Host` with Envoy's observable semantics (buffering after a pause, header release on
//! the first Continue, a local reply ending the stream). `Env` drives one stream. The model knows nothing about
//! how wg-block works internally.
#![allow(dead_code)]

use std::cell::RefCell;

use base64::Engine;
use ed25519_dalek::{Signer, SigningKey};
use serde_json::{json, Value};
use wg_abi::{Action, HeaderPairs, HostError, LogLevel, MetricId, MetricKind, MetricsHost};
use wg_block::{Host, Root, Stream};

pub const SPEC_SHA: &str = "abb56b9d2e07a3d910fbf8fac7ab427ad0c64914a9e4914c2fe5518a46dd9f1e";
pub const APPROVER: &str = "keyed-approver";

pub fn signing_key() -> SigningKey {
    SigningKey::from_bytes(&[7u8; 32])
}

pub fn approver_hex() -> String {
    signing_key().verifying_key().as_bytes().iter().map(|b| format!("{b:02x}")).collect()
}

/// A BLOCK IR for `trigger` (JSON). A2 triggers get an amendment signed by the test approver.
pub fn ir_value(trigger: Value, overflow: &str) -> Value {
    let a2 = trigger["group"] == "A2_CONTRACT";
    let mut ir = json!({
        "ir_version": "wiregraft.ir.v2", "graft_id": "graft-20261202-002",
        "route_scope": {"method": "POST", "path": "/api/v1/items"},
        "openapi_spec_sha256": SPEC_SHA, "media_types": ["application/json"],
        "action": "BLOCK", "transforms": [], "trigger": trigger,
        "policy": {"overflow": overflow, "content_encoding": "PASSTHROUGH", "signed_requests": "PASSTHROUGH", "max_spans": 16, "ttl_seconds": 86400}
    });
    if a2 {
        ir["schema_amendment"] = json!({
            "description": "the contract does not accept this input", "rule": "reject it at the edge",
            "rejected_examples": ["x"], "signer": APPROVER, "sig": "AAAA"
        });
        let parsed = graft_ir::from_value(&ir).expect("a loadable IR");
        let message = graft_ir::amendment_message(&parsed).expect("message");
        let sig = signing_key().sign(&message);
        ir["schema_amendment"]["sig"] = json!(base64::engine::general_purpose::STANDARD.encode(sig.to_bytes()));
    }
    ir
}

pub fn a1(kind: &str) -> Value {
    json!({"group": "A1_SYNTAX", "kind": kind})
}

pub fn json_syntax() -> Value {
    a1("json_syntax_error")
}

pub fn invalid_utf8() -> Value {
    a1("invalid_utf8")
}

pub fn nul_at(pointer: &str) -> Value {
    json!({"group": "A2_CONTRACT", "kind": "string_contains_nul", "json_pointer": pointer})
}

pub fn depth_over(n: u32) -> Value {
    json!({"group": "A2_CONTRACT", "kind": "json_depth_exceeds", "limit": n})
}

pub fn body_over(n: u32) -> Value {
    json!({"group": "A2_CONTRACT", "kind": "body_exceeds", "limit": n})
}

pub fn encoding() -> Value {
    json!({"group": "A2_CONTRACT", "kind": "unsupported_content_encoding"})
}

/// Plugin configuration JSON: `extra` is a comma-free list of extra members ("" for none).
pub fn config(mode: &str, trigger: Value, extra: &str) -> String {
    config_with_overflow(mode, trigger, "PASSTHROUGH", extra)
}

pub fn config_with_overflow(mode: &str, trigger: Value, overflow: &str, extra: &str) -> String {
    let sep = if extra.is_empty() { "" } else { "," };
    format!(r#"{{"mode":"{mode}","ir":{},"approvers":{{"{APPROVER}":"{}"}}{sep}{extra}}}"#, ir_value(trigger, overflow), approver_hex())
}

/// Request-scoped state of one stream.
#[derive(Default)]
pub struct Req {
    pub req_headers: HeaderPairs,
    pub headers_released: bool,
    pub resp_status: Option<u16>,
    pub buffer: Vec<u8>,
    pub local_reply: Option<LocalReply>,
}

#[derive(Clone, Debug)]
pub struct LocalReply {
    pub status: u32,
    pub details: String,
    pub body: Vec<u8>,
    pub headers: Vec<(String, String)>,
}

#[derive(Default)]
pub struct State {
    pub parked: Vec<Req>,
    pub cur: usize,
    pub slots: usize,
    pub req: Req,
    pub metrics: Vec<(String, MetricKind, i64)>,
    pub plugin_config: Option<Vec<u8>>,
    pub now_ns: u64,
    pub clock_fails: bool,
    pub fail_get_body: bool,
    pub fail_reply: bool,
    pub logs: Vec<(LogLevel, String)>,
    pub calls: Vec<&'static str>,
    pub total_replies: usize,
}

#[derive(Default)]
pub struct Model {
    pub s: RefCell<State>,
}

impl Model {
    pub fn new() -> Self {
        Model::default()
    }

    pub fn with_config(json: &str) -> Self {
        let m = Model::new();
        m.s.borrow_mut().plugin_config = Some(json.as_bytes().to_vec());
        m
    }

    pub fn metric(&self, name: &str) -> i64 {
        self.s.borrow().metrics.iter().find(|(n, _, _)| n == name).map_or(0, |(_, _, v)| *v)
    }

    pub fn calls_to(&self, name: &str) -> usize {
        self.s.borrow().calls.iter().filter(|c| **c == name).count()
    }

    pub fn clear_calls(&self) {
        self.s.borrow_mut().calls.clear();
    }

    pub fn alloc_slot(&self) -> usize {
        let mut s = self.s.borrow_mut();
        s.slots += 1;
        s.slots - 1
    }

    /// Make `slot` the stream the host calls refer to (Envoy does this implicitly per callback).
    pub fn select(&self, slot: usize) {
        let mut s = self.s.borrow_mut();
        if s.cur == slot {
            return;
        }
        let need = s.cur.max(slot) + 1;
        while s.parked.len() < need {
            s.parked.push(Req::default());
        }
        let leaving = std::mem::take(&mut s.req);
        let cur = s.cur;
        s.parked[cur] = leaving;
        s.req = std::mem::take(&mut s.parked[slot]);
        s.cur = slot;
    }

    pub fn set_request(&self, headers: HeaderPairs) {
        self.s.borrow_mut().req = Req { req_headers: headers, ..Req::default() };
    }

    pub fn reply(&self) -> Option<LocalReply> {
        self.s.borrow().req.local_reply.clone()
    }
}

impl MetricsHost for Model {
    fn define_metric(&self, kind: MetricKind, name: &str) -> Result<MetricId, HostError> {
        let mut s = self.s.borrow_mut();
        s.calls.push("define_metric");
        if let Some(i) = s.metrics.iter().position(|(n, _, _)| n == name) {
            return Ok(MetricId(i as u32));
        }
        s.metrics.push((name.to_string(), kind, 0));
        Ok(MetricId((s.metrics.len() - 1) as u32))
    }
    fn increment_metric(&self, id: MetricId, delta: i64) {
        let mut s = self.s.borrow_mut();
        s.calls.push("increment_metric");
        s.metrics[id.0 as usize].2 += delta;
    }
    fn log(&self, level: LogLevel, message: &str) {
        self.s.borrow_mut().logs.push((level, message.to_string()));
    }
}

impl Host for Model {
    fn now_ns(&self) -> Result<u64, HostError> {
        let mut s = self.s.borrow_mut();
        s.calls.push("now_ns");
        if s.clock_fails {
            Err(HostError::Unavailable)
        } else {
            Ok(s.now_ns)
        }
    }
    fn plugin_configuration(&self) -> Result<Vec<u8>, HostError> {
        let mut s = self.s.borrow_mut();
        s.calls.push("plugin_configuration");
        s.plugin_config.clone().ok_or(HostError::NotFound)
    }
    fn request_headers(&self) -> Result<HeaderPairs, HostError> {
        let mut s = self.s.borrow_mut();
        s.calls.push("request_headers");
        Ok(s.req.req_headers.clone())
    }
    fn response_header(&self, name: &str) -> Result<Option<Vec<u8>>, HostError> {
        let mut s = self.s.borrow_mut();
        s.calls.push("response_header");
        Ok(if name == ":status" { s.req.resp_status.map(|c| c.to_string().into_bytes()) } else { None })
    }
    fn request_body(&self, start: usize, max: usize) -> Result<Vec<u8>, HostError> {
        let mut s = self.s.borrow_mut();
        s.calls.push("request_body");
        if s.fail_get_body {
            return Err(HostError::Unavailable);
        }
        let from = start.min(s.req.buffer.len());
        let to = from.saturating_add(max).min(s.req.buffer.len());
        Ok(s.req.buffer[from..to].to_vec())
    }
    fn send_local_response(&self, status: u32, details: &str, body: &[u8], headers: &[(&str, &str)]) -> Result<(), HostError> {
        let mut s = self.s.borrow_mut();
        s.calls.push("send_local_response");
        if s.fail_reply {
            return Err(HostError::Unavailable);
        }
        s.total_replies += 1;
        s.req.local_reply = Some(LocalReply {
            status,
            details: details.to_string(),
            body: body.to_vec(),
            headers: headers.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect(),
        });
        Ok(())
    }
}

// ---------------------------------------------------------------- requests

pub fn pairs(items: &[(&str, &str)]) -> HeaderPairs {
    items.iter().map(|(k, v)| (k.as_bytes().to_vec(), v.as_bytes().to_vec())).collect()
}

pub fn headers_with(len: Option<usize>, extra: &[(&str, &str)]) -> HeaderPairs {
    let mut h = vec![(":method".to_string(), "POST".to_string()), (":path".into(), "/api/v1/items".into()), ("content-type".into(), "application/json".into())];
    if let Some(n) = len {
        h.push(("content-length".into(), n.to_string()));
    }
    for (k, v) in extra {
        h.push((k.to_string(), v.to_string()));
    }
    h.into_iter().map(|(k, v)| (k.into_bytes(), v.into_bytes())).collect()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BodySize {
    Chunk,
    Cumulative,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum End {
    Normal,
    DeleteOnly,
    DoneDelete,
}

/// Drives one stream the way Envoy would.
pub struct Env<'a> {
    pub host: &'a Model,
    pub stream: Stream,
    pub semantics: BodySize,
    pub buffering: bool,
    buffered: Vec<u8>,
    pub actions: Vec<Action>,
    /// Body bytes that reached the upstream.
    pub upstream_body: Vec<u8>,
    pub headers_released: bool,
    pub ended: bool,
    slot: usize,
}

impl<'a> Env<'a> {
    pub fn new(host: &'a Model, root: &Root, semantics: BodySize) -> Env<'a> {
        Env {
            host,
            stream: root.new_stream().expect("configured root"),
            semantics,
            buffering: false,
            buffered: Vec::new(),
            actions: Vec::new(),
            upstream_body: Vec::new(),
            headers_released: false,
            ended: false,
            slot: host.alloc_slot(),
        }
    }

    /// The stream was answered locally: Envoy stops delivering request callbacks.
    pub fn replied(&self) -> bool {
        self.host.select(self.slot);
        self.host.s.borrow().req.local_reply.is_some()
    }

    pub fn headers(&mut self, headers: HeaderPairs, eos: bool) -> Action {
        self.host.select(self.slot);
        self.host.set_request(headers);
        let a = self.stream.on_request_headers(self.host, eos);
        self.actions.push(a);
        match a {
            Action::Pause => self.buffering = true,
            Action::Continue => self.headers_released = true,
        }
        a
    }

    pub fn body(&mut self, chunk: &[u8], eos: bool) -> Action {
        if self.replied() {
            return Action::Pause;
        }
        let body_size;
        if self.buffering {
            self.buffered.extend_from_slice(chunk);
            self.host.s.borrow_mut().req.buffer = self.buffered.clone();
            body_size = if self.semantics == BodySize::Cumulative { self.buffered.len() } else { chunk.len() };
        } else {
            self.host.s.borrow_mut().req.buffer = chunk.to_vec();
            body_size = chunk.len();
        }
        let a = self.stream.on_request_body(self.host, body_size, eos);
        self.after_body_callback(a);
        a
    }

    pub fn trailers(&mut self) -> Action {
        if self.replied() {
            return Action::Pause;
        }
        let a = self.stream.on_request_trailers(self.host);
        self.after_body_callback(a);
        a
    }

    fn after_body_callback(&mut self, a: Action) {
        self.actions.push(a);
        self.host.select(self.slot);
        match a {
            Action::Pause => self.buffering = true,
            Action::Continue => {
                self.headers_released = true;
                let flowing = self.host.s.borrow().req.buffer.clone();
                self.upstream_body.extend_from_slice(&flowing);
                self.buffering = false;
                self.buffered.clear();
            }
        }
    }

    pub fn respond(&mut self, status: u16) {
        self.host.select(self.slot);
        self.host.s.borrow_mut().req.resp_status = Some(status);
        assert_eq!(self.stream.on_response_headers(self.host), Action::Continue, "response headers never pause");
    }

    pub fn end(&mut self, how: End) {
        if self.ended {
            return;
        }
        self.ended = true;
        self.host.select(self.slot);
        match how {
            End::Normal => {
                self.stream.on_log(self.host);
                assert!(self.stream.on_done(self.host));
                self.stream.on_delete(self.host);
            }
            End::DoneDelete => {
                assert!(self.stream.on_done(self.host));
                self.stream.on_delete(self.host);
            }
            End::DeleteOnly => self.stream.on_delete(self.host),
        }
    }

    /// A complete request. If the graft replies, the reply is what the client sees and the stream ends.
    pub fn run(&mut self, headers: HeaderPairs, chunks: &[&[u8]], status: u16) {
        self.headers(headers, chunks.is_empty());
        for (i, c) in chunks.iter().enumerate() {
            self.body(c, i + 1 == chunks.len());
        }
        let status = self.host_reply_status().unwrap_or(status);
        self.respond(status);
        self.end(End::Normal);
    }

    fn host_reply_status(&self) -> Option<u16> {
        self.host.select(self.slot);
        self.host.s.borrow().req.local_reply.as_ref().map(|r| r.status as u16)
    }
}

pub fn configured(json: &str) -> (Model, Root) {
    let host = Model::with_config(json);
    let mut root = Root::new();
    assert!(root.on_configure(&host), "configuration accepted: {:?}", host.s.borrow().logs);
    (host, root)
}

/// Assert I-2A for a stream: it was answered locally and nothing reached the upstream.
pub fn assert_contained(env: &Env) {
    assert!(env.replied(), "expected a local reply");
    assert!(env.upstream_body.is_empty(), "0 bytes upstream, got {}", env.upstream_body.len());
    assert!(!env.headers_released, "the request headers were never released");
    assert!(!env.actions.contains(&Action::Continue), "no Continue after the reply: {:?}", env.actions);
}
