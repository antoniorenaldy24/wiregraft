//! Per-stream state machine for Block (design §7.3, §5.4). Generic over `Host`, so the same code runs in
//! Envoy (through `wasm.rs`) and in the host model.
//!
//! - ENFORCE: pause and buffer, decide at the end of the body (or earlier when the trigger is already
//!   proven), then either send one local reply and return `Pause` (0 bytes upstream, I-2A) or return exactly one
//!   `Continue`. If the reply cannot be sent the request continues (FAIL_OPEN).
//! - OBSERVE: never pauses, buffers, replies or modifies (REQ-A-05). The decision is recorded at the end.
//! - The buffered-stream slot is released exactly once on every termination path (REQ-S-01, I-16).

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::rc::Rc;

use tokenizer::{plan, Config as TokConfig, SyntaxClass, Tokenizer};
use wg_abi::{Action, LogLevel};

use crate::config::{Limits, Mode, ModuleConfig, Trigger};
use crate::eval::{fires, DepthScan, Evidence};
use crate::host::{Host, WHOLE_BUFFER};
use crate::meta::{self, Bypass as Reason};
use crate::metrics::{accepted, bump, MetricIds};
use crate::reply::{self, Reply};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Cap {
    Global,
    PerSource,
}

/// State shared by the streams of one root context: metric ids and buffer-slot accounting.
#[derive(Debug)]
pub struct Shared {
    pub ids: MetricIds,
    buffered: Cell<u32>,
    per_source: RefCell<BTreeMap<String, u32>>,
}

impl Shared {
    pub fn new(ids: MetricIds) -> Self {
        Shared { ids, buffered: Cell::new(0), per_source: RefCell::new(BTreeMap::new()) }
    }

    pub fn buffered(&self) -> u32 {
        self.buffered.get()
    }

    pub fn tracked_sources(&self) -> usize {
        self.per_source.try_borrow().map_or(0, |m| m.len())
    }

    fn acquire(&self, source: &str, limits: &Limits) -> Result<(), Cap> {
        if self.buffered.get() >= limits.max_buffered_streams {
            return Err(Cap::Global);
        }
        let Ok(mut map) = self.per_source.try_borrow_mut() else {
            return Err(Cap::Global);
        };
        let count = map.get(source).copied().unwrap_or(0);
        if count >= limits.max_per_source {
            return Err(Cap::PerSource);
        }
        map.insert(source.to_string(), count.saturating_add(1));
        self.buffered.set(self.buffered.get().saturating_add(1));
        Ok(())
    }

    fn release(&self, source: &str) {
        if let Ok(mut map) = self.per_source.try_borrow_mut() {
            let left = map.get(source).copied().unwrap_or(0).saturating_sub(1);
            if left == 0 {
                map.remove(source);
            } else {
                map.insert(source.to_string(), left);
            }
        }
        self.buffered.set(self.buffered.get().saturating_sub(1));
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum St {
    Idle,
    /// ENFORCE: paused, holding a buffer slot.
    Buffering,
    /// OBSERVE: streaming evidence, traffic untouched.
    Observing,
    Done,
    Bypass,
    /// A local reply was sent: nothing more goes upstream.
    Replied,
}

pub struct Stream {
    cfg: Rc<ModuleConfig>,
    shared: Rc<Shared>,
    st: St,
    reason: Option<Reason>,
    holds_slot: bool,
    source: String,
    encoded: bool,
    seen: usize,
    observing: bool,
    tok: Option<Tokenizer<'static, Rc<TokConfig>>>,
    depth: DepthScan,
    nul_buf: Vec<u8>,
    observe_total: usize,
    decision_closed: bool,
    would_act: bool,
    replied: bool,
    response_status: Option<u16>,
    response_before_decision: bool,
    media_index: usize,
    finalized: bool,
}

impl Stream {
    pub fn new(cfg: Rc<ModuleConfig>, shared: Rc<Shared>) -> Self {
        Stream {
            cfg,
            shared,
            st: St::Idle,
            reason: None,
            holds_slot: false,
            source: String::new(),
            encoded: false,
            seen: 0,
            observing: false,
            tok: None,
            depth: DepthScan::new(),
            nul_buf: Vec::new(),
            observe_total: 0,
            decision_closed: false,
            would_act: false,
            replied: false,
            response_status: None,
            response_before_decision: false,
            media_index: 0,
            finalized: false,
        }
    }

    // ---- read-only view (tests and logs)
    pub fn state(&self) -> St {
        self.st
    }
    pub fn bypass_reason(&self) -> Option<Reason> {
        self.reason
    }
    pub fn replied(&self) -> bool {
        self.replied
    }
    pub fn would_act(&self) -> bool {
        self.would_act
    }
    pub fn holds_slot(&self) -> bool {
        self.holds_slot
    }

    fn bypass(&mut self, reason: Option<Reason>) {
        self.st = St::Bypass;
        self.reason = reason;
    }

    /// Self-expiry (REQ-S-03). An unreadable clock counts as expired: the safe direction is OFF.
    fn expired<H: Host>(&self, host: &H) -> bool {
        match self.cfg.expires_at_ns {
            None => false,
            Some(at) => host.now_ns().map_or(true, |now| now >= at),
        }
    }

    fn release_slot<H: Host>(&mut self, host: &H) {
        if self.holds_slot {
            self.holds_slot = false;
            self.shared.release(&self.source);
            bump(host, self.shared.ids.buffered_streams, -1);
        }
    }

    /// Send the local reply. `false` means the host refused it and the request must continue (FAIL_OPEN).
    fn send<H: Host>(&mut self, host: &H, reply: &Reply) -> bool {
        match host.send_local_response(u32::from(reply.status), &reply.details, &reply.body, &reply.headers) {
            Ok(()) => {
                self.replied = true;
                self.st = St::Replied;
                bump(host, self.shared.ids.acted, 1);
                true
            }
            Err(_) => {
                host.log(LogLevel::Error, "wg-block: local reply failed, passing the request through");
                false
            }
        }
    }

    // ------------------------------------------------------------ request headers

    pub fn on_request_headers<H: Host>(&mut self, host: &H, end_of_stream: bool) -> Action {
        if self.st != St::Idle {
            return Action::Continue;
        }
        let ids = self.shared.ids;
        let cfg = Rc::clone(&self.cfg);
        if cfg.mode == Mode::Off {
            self.bypass(None);
            return Action::Continue;
        }
        if self.expired(host) {
            bump(host, ids.expired, 1);
            self.bypass(None);
            return Action::Continue;
        }
        let Some(trigger) = cfg.trigger.as_ref() else {
            self.bypass(None);
            return Action::Continue;
        };
        let pairs = match host.request_headers() {
            Ok(p) => p,
            Err(_) => {
                host.log(LogLevel::Warn, "wg-block: request headers unavailable, passing through");
                self.bypass(None);
                return Action::Continue;
            }
        };
        let eligible = match meta::analyze(&pairs, &cfg) {
            Ok(e) => e,
            Err(reason) => {
                self.bypass(Some(reason));
                return Action::Continue;
            }
        };
        self.encoded = eligible.encoded;
        self.source = eligible.source;
        self.media_index = eligible.media_index;
        if cfg.mode == Mode::Observe {
            self.observing = true;
        }

        // Triggers that are already proven by the headers.
        let proven = match trigger {
            Trigger::UnsupportedContentEncoding => eligible.encoded,
            Trigger::BodyExceeds(limit) => eligible.declared_len.is_some_and(|d| usize::try_from(d).map_or(true, |d| d > *limit)),
            _ => false,
        };
        if proven {
            return self.hit(host, trigger);
        }
        if eligible.declared_len.is_some_and(|d| usize::try_from(d).map_or(true, |d| d > cfg.limits.max_body)) {
            return self.overflow(host);
        }
        if end_of_stream {
            return self.decide_empty(host, trigger);
        }
        if cfg.mode == Mode::Observe {
            if matches!(trigger, Trigger::InvalidUtf8 | Trigger::JsonSyntaxError) {
                self.tok = Some(Tokenizer::with_config(Rc::clone(&cfg.tokenizer)));
            }
            self.st = St::Observing;
            return Action::Continue;
        }
        match self.shared.acquire(&self.source, &cfg.limits) {
            Ok(()) => {
                self.holds_slot = true;
                bump(host, ids.buffered_streams, 1);
                self.st = St::Buffering;
                Action::Pause
            }
            Err(_) => {
                bump(host, ids.cap_bypass, 1);
                self.bypass(None);
                Action::Continue
            }
        }
    }

    /// Headers with end_of_stream: evaluate the empty body now, after the media and encoding checks (REQ-A-04).
    fn decide_empty<H: Host>(&mut self, host: &H, trigger: &Trigger) -> Action {
        let ev = Evidence {
            syntax: Err(SyntaxClass::Unterminated),
            max_depth: 0,
            total: 0,
            body: Some(&[]),
            encoded: self.encoded,
            requires_body: self.cfg.requires_body,
        };
        if fires(trigger, &ev) {
            return self.hit(host, trigger);
        }
        self.close_no_hit(host)
    }

    /// The decision is "no trigger".
    fn close_no_hit<H: Host>(&mut self, host: &H) -> Action {
        self.decision_closed = true;
        self.would_act = false;
        if self.cfg.mode == Mode::Enforce {
            bump(host, self.shared.ids.decisions, 1);
        }
        self.st = St::Done;
        Action::Continue
    }

    /// A trigger fired. ENFORCE replies and stops the request; OBSERVE only records it.
    fn hit<H: Host>(&mut self, host: &H, trigger: &Trigger) -> Action {
        self.release_slot(host);
        if self.cfg.mode == Mode::Observe {
            self.tok = None;
            self.nul_buf = Vec::new();
            self.decision_closed = true;
            self.would_act = true;
            self.st = St::Done;
            return Action::Continue;
        }
        let reply = reply::for_trigger(trigger);
        if self.send(host, &reply) {
            self.decision_closed = true;
            bump(host, self.shared.ids.decisions, 1);
            Action::Pause
        } else {
            self.st = St::Done;
            Action::Continue
        }
    }

    /// Over `MAX_BODY`: bypass, or 503 when the certified IR carries `REJECT_503` (REQ-A-06.2, never in OBSERVE).
    fn overflow<H: Host>(&mut self, host: &H) -> Action {
        bump(host, self.shared.ids.overflow_bypass, 1);
        self.release_slot(host);
        if self.cfg.mode == Mode::Enforce && self.cfg.reject_503_on_overflow {
            let reply = reply::overflow_503();
            if self.send(host, &reply) {
                return Action::Pause;
            }
        }
        self.tok = None;
        self.nul_buf = Vec::new();
        self.observing = false;
        self.bypass(None);
        Action::Continue
    }

    // ------------------------------------------------------------ request body and trailers

    pub fn on_request_body<H: Host>(&mut self, host: &H, body_size: usize, end_of_stream: bool) -> Action {
        match self.st {
            St::Buffering => self.enforce_body(host, body_size, end_of_stream),
            St::Observing => self.observe_body(host, body_size, end_of_stream),
            _ => Action::Continue,
        }
    }

    pub fn on_request_trailers<H: Host>(&mut self, host: &H) -> Action {
        match self.st {
            St::Buffering => self.finish_enforce(host),
            St::Observing => self.close_observe(host),
            _ => Action::Continue,
        }
    }

    fn enforce_body<H: Host>(&mut self, host: &H, body_size: usize, end_of_stream: bool) -> Action {
        let cfg = Rc::clone(&self.cfg);
        // `body_size` is the chunk or the cumulative length (D-07, GO-14 S10): the maximum is a safe lower bound.
        self.seen = self.seen.max(body_size);
        if let Some(trigger @ Trigger::BodyExceeds(limit)) = cfg.trigger.as_ref() {
            if self.seen > *limit {
                return self.hit(host, trigger);
            }
        }
        if self.seen > cfg.limits.max_body {
            return self.overflow(host);
        }
        if !end_of_stream {
            return Action::Pause;
        }
        self.finish_enforce(host)
    }

    fn finish_enforce<H: Host>(&mut self, host: &H) -> Action {
        let cfg = Rc::clone(&self.cfg);
        let ids = self.shared.ids;
        self.release_slot(host);
        self.st = St::Done;
        let Some(trigger) = cfg.trigger.as_ref() else {
            return Action::Continue;
        };
        if self.expired(host) {
            bump(host, ids.expired, 1);
            return Action::Continue;
        }
        let body = match host.request_body(0, WHOLE_BUFFER) {
            Ok(b) => b,
            Err(_) => {
                host.log(LogLevel::Warn, "wg-block: body unavailable, passing through");
                return Action::Continue;
            }
        };
        if body.len() > cfg.limits.max_body {
            return self.overflow(host);
        }
        let syntax = if matches!(trigger, Trigger::InvalidUtf8 | Trigger::JsonSyntaxError) { plan(&cfg.tokenizer, &body).syntax } else { Ok(()) };
        let mut depth = DepthScan::new();
        if matches!(trigger, Trigger::JsonDepthExceeds(_)) {
            depth.feed(&body);
        }
        let ev = Evidence {
            syntax,
            max_depth: depth.max_depth(),
            total: body.len(),
            body: Some(&body),
            encoded: self.encoded,
            requires_body: cfg.requires_body,
        };
        if fires(trigger, &ev) {
            return self.hit(host, trigger);
        }
        self.close_no_hit(host)
    }

    fn observe_body<H: Host>(&mut self, host: &H, body_size: usize, end_of_stream: bool) -> Action {
        let cfg = Rc::clone(&self.cfg);
        let Some(trigger) = cfg.trigger.as_ref() else {
            return Action::Continue;
        };
        let chunk = if body_size > 0 { host.request_body(0, body_size) } else { Ok(Vec::new()) };
        let Ok(chunk) = chunk else {
            host.log(LogLevel::Warn, "wg-block: observed body unavailable, ignoring the stream");
            self.observing = false;
            self.tok = None;
            self.bypass(None);
            return Action::Continue;
        };
        // Not buffering, so each callback carries only the new bytes.
        self.observe_total = self.observe_total.saturating_add(chunk.len());
        if let Trigger::BodyExceeds(limit) = trigger {
            if self.observe_total > *limit {
                return self.hit(host, trigger);
            }
        }
        if self.observe_total > cfg.limits.max_body {
            return self.overflow(host);
        }
        match trigger {
            Trigger::InvalidUtf8 | Trigger::JsonSyntaxError => {
                if let Some(tok) = self.tok.as_mut() {
                    tok.feed(&chunk);
                }
            }
            Trigger::JsonDepthExceeds(_) => self.depth.feed(&chunk),
            Trigger::StringContainsNul(_) => self.nul_buf.extend_from_slice(&chunk),
            Trigger::BodyExceeds(_) | Trigger::UnsupportedContentEncoding => {}
        }
        if end_of_stream {
            return self.close_observe(host);
        }
        Action::Continue
    }

    /// Close the OBSERVE decision at the end of the body: would ENFORCE have replied?
    fn close_observe<H: Host>(&mut self, host: &H) -> Action {
        let cfg = Rc::clone(&self.cfg);
        let Some(trigger) = cfg.trigger.as_ref() else {
            return Action::Continue;
        };
        let syntax = match self.tok.take() {
            Some(tok) => tok.finish().syntax,
            None => Ok(()),
        };
        let ev = Evidence {
            syntax,
            max_depth: self.depth.max_depth(),
            total: self.observe_total,
            body: Some(&self.nul_buf),
            encoded: self.encoded,
            requires_body: cfg.requires_body,
        };
        let fired = fires(trigger, &ev);
        self.nul_buf = Vec::new();
        if fired {
            return self.hit(host, trigger);
        }
        self.close_no_hit(host)
    }

    // ------------------------------------------------------------ response and end of stream

    pub fn on_response_headers<H: Host>(&mut self, host: &H) -> Action {
        if self.observing && self.response_status.is_none() {
            self.response_status = host
                .response_header(":status")
                .ok()
                .flatten()
                .and_then(|v| std::str::from_utf8(&v).ok().and_then(|s| s.trim().parse::<u16>().ok()));
            self.response_before_decision = !self.decision_closed;
        }
        Action::Continue
    }

    pub fn on_log<H: Host>(&mut self, host: &H) {
        self.finalize(host);
    }

    pub fn on_done<H: Host>(&mut self, host: &H) -> bool {
        self.finalize(host);
        true
    }

    /// The host is deleting the context, possibly without `on_done` (trap or reload).
    pub fn on_delete<H: Host>(&mut self, host: &H) {
        self.finalize(host);
    }

    /// Run once: give back any buffer slot (I-16) and classify an observed stream (REQ-N-07 via REQ-A-06).
    fn finalize<H: Host>(&mut self, host: &H) {
        if self.finalized {
            return;
        }
        self.finalized = true;
        self.release_slot(host);
        self.tok = None;
        if !self.observing {
            return;
        }
        let ids = self.shared.ids;
        bump(host, ids.requests_seen, 1);
        if self.response_before_decision {
            bump(host, ids.undetermined, 1);
        } else if !self.decision_closed || self.response_status.is_none() {
            bump(host, ids.aborted, 1);
        } else {
            bump(host, ids.decisions, 1);
            let status = self.response_status.unwrap_or(0);
            if self.would_act {
                bump(host, ids.would_act, 1);
                if !self.cfg.failure_statuses.contains(&status) {
                    bump(host, ids.vetoes, 1);
                }
            } else if accepted(status, &self.cfg.failure_statuses) {
                bump(host, ids.accepted_not_acted, 1);
                bump(host, ids.healthy_for(self.media_index), 1);
            }
        }
    }
}
