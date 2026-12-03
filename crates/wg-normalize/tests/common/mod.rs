//! Host model: a fake Envoy for the stream state machine.
//!
//! `Model` implements the `Host` trait with Envoy's observable semantics (buffering after a pause,
//! header release on the first Continue, body replacement), records every host call, and counts
//! metrics. `Env` drives one stream through headers, body chunks, trailers, a response and a
//! termination path. Nothing here knows how `wg-normalize` works internally.
#![allow(dead_code)]

use std::cell::RefCell;

use tokenizer::{plan, Config as TokConfig, IntRule, Op};
use wg_abi::{Action, HeaderPairs, HostError, LogLevel, MetricId, MetricKind, MetricsHost};
use wg_normalize::{Host, Root, Stream};

pub const IR: &str = r#"{"ir_version":"wiregraft.ir.v2","graft_id":"graft-20261202-001","route_scope":{"method":"POST","path":"/api/v1/items"},"openapi_spec_sha256":"abb56b9d2e07a3d910fbf8fac7ab427ad0c64914a9e4914c2fe5518a46dd9f1e","media_types":["application/json"],"action":"NORMALIZE","transforms":[{"op":"int_from_lexical","json_pointer":"/limit"}],"policy":{"overflow":"PASSTHROUGH","content_encoding":"PASSTHROUGH","signed_requests":"PASSTHROUGH","max_spans":16,"ttl_seconds":86400}}"#;

/// Plugin configuration for `mode` (`OFF`, `OBSERVE`, `ENFORCE`) with extra top-level members.
pub fn config_json(mode: &str, extra: &str) -> String {
    let sep = if extra.is_empty() { "" } else { "," };
    format!(r#"{{"mode":"{mode}","ir":{IR},"fields":[{{"pointer":"/limit","min":0,"max":100000}}]{sep}{extra}}}"#)
}

/// The tokenizer configuration equal to what `config_json` produces (for oracles).
pub fn oracle_config() -> TokConfig {
    let mut c = TokConfig::new(16).unwrap();
    c.add("/limit", Op::Int(IntRule { min: 0, max: 100_000, int64_exact: false })).unwrap();
    c
}

/// Request-scoped state of a stream that is not the currently selected one.
#[derive(Default)]
pub struct Req {
    pub req_headers: HeaderPairs,
    pub headers_released: bool,
    pub resp_status: Option<u16>,
    pub added_response_headers: Vec<(String, Vec<u8>)>,
    pub replaced_request_headers: Vec<(String, Vec<u8>)>,
    pub buffer: Vec<u8>,
    pub set_body_calls: Vec<(usize, usize, Vec<u8>)>,
}

#[derive(Default)]
pub struct State {
    /// Streams not currently selected (indexed by slot); the fields below belong to cur.
    pub parked: Vec<Req>,
    pub cur: usize,
    pub slots: usize,
    pub metrics: Vec<(String, MetricKind, i64)>,
    pub refuse_metrics: bool,
    pub plugin_config: Option<Vec<u8>>,
    pub req_headers: HeaderPairs,
    pub headers_released: bool,
    pub resp_status: Option<u16>,
    pub added_response_headers: Vec<(String, Vec<u8>)>,
    pub replaced_request_headers: Vec<(String, Vec<u8>)>,
    pub late_header_edit: bool,
    pub buffer: Vec<u8>,
    pub set_body_calls: Vec<(usize, usize, Vec<u8>)>,
    pub body_len_mismatch: bool,
    pub now_ns: u64,
    pub clock_fails: bool,
    pub fail_get_body: bool,
    pub fail_set_body: bool,
    pub fail_replace: bool,
    pub logs: Vec<(LogLevel, String)>,
    /// Names of host calls made, in order.
    pub calls: Vec<&'static str>,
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

    pub fn defined(&self, name: &str) -> bool {
        self.s.borrow().metrics.iter().any(|(n, _, _)| n == name)
    }

    pub fn calls_to(&self, name: &str) -> usize {
        self.s.borrow().calls.iter().filter(|c| **c == name).count()
    }

    pub fn clear_calls(&self) {
        self.s.borrow_mut().calls.clear();
    }

    /// Give a new stream its own request state.
    pub fn alloc_slot(&self) -> usize {
        let mut s = self.s.borrow_mut();
        s.slots += 1;
        s.slots - 1
    }

    /// Make slot the stream the host calls refer to (Envoy does this implicitly per callback).
    pub fn select(&self, slot: usize) {
        let mut s = self.s.borrow_mut();
        if s.cur == slot {
            return;
        }
        let need = s.cur.max(slot) + 1;
        while s.parked.len() < need {
            s.parked.push(Req::default());
        }
        let leaving = Req {
            req_headers: std::mem::take(&mut s.req_headers),
            headers_released: std::mem::take(&mut s.headers_released),
            resp_status: s.resp_status.take(),
            added_response_headers: std::mem::take(&mut s.added_response_headers),
            replaced_request_headers: std::mem::take(&mut s.replaced_request_headers),
            buffer: std::mem::take(&mut s.buffer),
            set_body_calls: std::mem::take(&mut s.set_body_calls),
        };
        let cur = s.cur;
        s.parked[cur] = leaving;
        let arriving = std::mem::take(&mut s.parked[slot]);
        s.req_headers = arriving.req_headers;
        s.headers_released = arriving.headers_released;
        s.resp_status = arriving.resp_status;
        s.added_response_headers = arriving.added_response_headers;
        s.replaced_request_headers = arriving.replaced_request_headers;
        s.buffer = arriving.buffer;
        s.set_body_calls = arriving.set_body_calls;
        s.cur = slot;
    }

    pub fn set_request(&self, headers: HeaderPairs) {
        let mut s = self.s.borrow_mut();
        s.req_headers = headers;
        s.headers_released = false;
        s.resp_status = None;
        s.added_response_headers.clear();
        s.replaced_request_headers.clear();
        s.set_body_calls.clear();
        s.buffer.clear();
    }

    pub fn req_header(&self, name: &str) -> Option<Vec<u8>> {
        self.s.borrow().req_headers.iter().find(|(k, _)| k.eq_ignore_ascii_case(name.as_bytes())).map(|(_, v)| v.clone())
    }
}

impl MetricsHost for Model {
    fn define_metric(&self, kind: MetricKind, name: &str) -> Result<MetricId, HostError> {
        let mut s = self.s.borrow_mut();
        s.calls.push("define_metric");
        if s.refuse_metrics {
            return Err(HostError::Unavailable);
        }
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
        Ok(s.req_headers.clone())
    }
    fn response_header(&self, name: &str) -> Result<Option<Vec<u8>>, HostError> {
        let mut s = self.s.borrow_mut();
        s.calls.push("response_header");
        Ok(if name == ":status" { s.resp_status.map(|c| c.to_string().into_bytes()) } else { None })
    }
    fn request_body(&self, start: usize, max: usize) -> Result<Vec<u8>, HostError> {
        let mut s = self.s.borrow_mut();
        s.calls.push("request_body");
        if s.fail_get_body {
            return Err(HostError::Unavailable);
        }
        let from = start.min(s.buffer.len());
        let to = from.saturating_add(max).min(s.buffer.len());
        Ok(s.buffer[from..to].to_vec())
    }
    fn set_request_body(&self, start: usize, size: usize, data: &[u8]) -> Result<(), HostError> {
        let mut s = self.s.borrow_mut();
        s.calls.push("set_request_body");
        if s.fail_set_body {
            return Err(HostError::Unavailable);
        }
        if start != 0 || size != s.buffer.len() {
            s.body_len_mismatch = true;
        }
        let from = start.min(s.buffer.len());
        let to = from.saturating_add(size).min(s.buffer.len());
        s.buffer.splice(from..to, data.iter().copied());
        s.set_body_calls.push((start, size, data.to_vec()));
        Ok(())
    }
    fn replace_request_header(&self, name: &str, value: &[u8]) -> Result<(), HostError> {
        let mut s = self.s.borrow_mut();
        s.calls.push("replace_request_header");
        if s.fail_replace {
            return Err(HostError::Unavailable);
        }
        if s.headers_released {
            s.late_header_edit = true;
        }
        let mut found = false;
        for (k, v) in s.req_headers.iter_mut() {
            if k.eq_ignore_ascii_case(name.as_bytes()) {
                *v = value.to_vec();
                found = true;
            }
        }
        if !found {
            s.req_headers.push((name.as_bytes().to_vec(), value.to_vec()));
        }
        s.replaced_request_headers.push((name.to_string(), value.to_vec()));
        Ok(())
    }
    fn add_response_header(&self, name: &str, value: &[u8]) -> Result<(), HostError> {
        let mut s = self.s.borrow_mut();
        s.calls.push("add_response_header");
        s.added_response_headers.push((name.to_string(), value.to_vec()));
        Ok(())
    }
}

// ---------------------------------------------------------------- requests

pub fn pairs(items: &[(&str, &str)]) -> HeaderPairs {
    items.iter().map(|(k, v)| (k.as_bytes().to_vec(), v.as_bytes().to_vec())).collect()
}

/// Headers of an eligible request on the guarded route.
pub fn base_headers() -> Vec<(&'static str, String)> {
    vec![(":method", "POST".into()), (":path", "/api/v1/items".into()), ("content-type", "application/json".into())]
}

pub fn headers_with(len: Option<usize>, extra: &[(&str, &str)]) -> HeaderPairs {
    let mut h: Vec<(String, String)> = base_headers().into_iter().map(|(k, v)| (k.to_string(), v)).collect();
    if let Some(n) = len {
        h.push(("content-length".into(), n.to_string()));
    }
    for (k, v) in extra {
        h.push((k.to_string(), v.to_string()));
    }
    h.into_iter().map(|(k, v)| (k.into_bytes(), v.into_bytes())).collect()
}

/// What `body_size` means in the host (D-07, GO-14 S10 is still open): the chunk or the buffer so far.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BodySize {
    Chunk,
    Cumulative,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum End {
    /// `on_log`, `on_done`, `on_delete` (normal end, RST_STREAM, disconnect, idle timeout all look like this to the filter).
    Normal,
    /// Only `on_delete` (a trap or reload: the host drops the context).
    DeleteOnly,
    /// `on_done` then `on_delete`, no `on_log`.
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
    pub upstream_body: Vec<u8>,
    pub upstream_headers: Option<HeaderPairs>,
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
            upstream_headers: None,
            ended: false,
            slot: host.alloc_slot(),
        }
    }

    fn release_headers(&mut self) {
        if self.upstream_headers.is_none() {
            let mut s = self.host.s.borrow_mut();
            s.headers_released = true;
            self.upstream_headers = Some(s.req_headers.clone());
        }
    }

    fn after(&mut self, action: Action) {
        self.actions.push(action);
        match action {
            Action::Pause => self.buffering = true,
            Action::Continue => self.release_headers(),
        }
    }

    pub fn headers(&mut self, headers: HeaderPairs, eos: bool) -> Action {
        self.host.select(self.slot);
        self.host.set_request(headers);
        let a = self.stream.on_request_headers(self.host, eos);
        self.after(a);
        a
    }

    pub fn body(&mut self, chunk: &[u8], eos: bool) -> Action {
        self.host.select(self.slot);
        let body_size;
        if self.buffering {
            self.buffered.extend_from_slice(chunk);
            self.host.s.borrow_mut().buffer = self.buffered.clone();
            body_size = if self.semantics == BodySize::Cumulative { self.buffered.len() } else { chunk.len() };
        } else {
            self.host.s.borrow_mut().buffer = chunk.to_vec();
            body_size = chunk.len();
        }
        let a = self.stream.on_request_body(self.host, body_size, eos);
        self.finish_body_callback(a);
        a
    }

    pub fn trailers(&mut self) -> Action {
        self.host.select(self.slot);
        let a = self.stream.on_request_trailers(self.host);
        self.finish_body_callback(a);
        a
    }

    fn finish_body_callback(&mut self, a: Action) {
        self.actions.push(a);
        match a {
            Action::Pause => self.buffering = true,
            Action::Continue => {
                self.release_headers();
                // data flows upstream: the (possibly replaced) buffer
                let flowing = self.host.s.borrow().buffer.clone();
                self.upstream_body.extend_from_slice(&flowing);
                self.buffering = false;
                self.buffered.clear();
            }
        }
    }

    pub fn respond(&mut self, status: u16) {
        self.host.select(self.slot);
        self.host.s.borrow_mut().resp_status = Some(status);
        let a = self.stream.on_response_headers(self.host);
        assert_eq!(a, Action::Continue, "response headers never pause");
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

    /// A complete request: headers, chunks (last one with end_of_stream), a response and a normal end.
    pub fn run(&mut self, headers: HeaderPairs, chunks: &[&[u8]], status: u16) {
        let eos_at_headers = chunks.is_empty();
        self.headers(headers, eos_at_headers);
        for (i, c) in chunks.iter().enumerate() {
            self.body(c, i + 1 == chunks.len());
        }
        self.respond(status);
        self.end(End::Normal);
    }
}

/// A root configured with `json`, and the model it lives in.
pub fn configured(json: &str) -> (Model, Root) {
    let host = Model::with_config(json);
    let mut root = Root::new();
    assert!(root.on_configure(&host), "configuration accepted: {:?}", host.s.borrow().logs);
    (host, root)
}

/// Bytes with only the planned quote bytes removed (the I-2B oracle).
pub fn expected_after_splice(body: &[u8]) -> Vec<u8> {
    let d = plan(&oracle_config(), body);
    body.iter()
        .enumerate()
        .filter(|(i, _)| !d.splice_spans().iter().any(|(o, c)| i == o || i == c))
        .map(|(_, b)| *b)
        .collect()
}
