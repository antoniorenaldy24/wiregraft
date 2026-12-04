//! Per-stream state machine (design Â§7.3): `Idle -> Buffering -> Done` or `Idle -> Bypass`, plus
//! `Observing` for the streaming OBSERVE path. Generic over `Host`, so the same code runs in Envoy
//! (through `wasm.rs`) and in the host model.
//!
//! Rules enforced here:
//! - Exactly one `Continue` after a pause; `proxy_continue_stream` is not in the import set.
//! - The body is read with `request_body(0, u32::MAX)` and `orig_len` is that buffer's length (REQ-N-04).
//! - Only `content-length` is replaced on the request and only `x-wiregraft-action` is added to the
//!   response (REQ-N-05.2). `transfer-encoding` is never read for writing.
//! - The buffered-stream slot is released exactly once, on every termination path (REQ-S-01, I-16).
//! - OBSERVE never pauses, buffers or modifies (REQ-N-01.3, REQ-O-01).

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::rc::Rc;

use tokenizer::{compact_in_place, plan, Config as TokConfig, Decision, Outcome, Tokenizer};
use wg_abi::{Action, LogLevel};

use crate::config::{Limits, Mode, ModuleConfig};
use crate::host::{Host, WHOLE_BUFFER};
use crate::meta::{self, Bypass as Reason};
use crate::metrics::{accepted, bump, MetricIds};

/// Value of the response header added after a splice.
pub const ACTION_HEADER: &str = "x-wiregraft-action";
pub const ACTION_NORMALIZE: &[u8] = b"normalize";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Cap {
    Global,
    PerSource,
}

/// State shared by every stream of one root context: metric ids and buffer-slot accounting.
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

    /// Streams currently holding a buffer slot.
    pub fn buffered(&self) -> u32 {
        self.buffered.get()
    }

    /// Number of distinct sources with at least one slot (zero when everything was released).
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
    /// OBSERVE: streaming tokenizer, traffic untouched.
    Observing,
    Done,
    Bypass,
}

pub struct Stream {
    cfg: Rc<ModuleConfig>,
    shared: Rc<Shared>,
    st: St,
    reason: Option<Reason>,
    holds_slot: bool,
    source: String,
    has_content_length: bool,
    seen: usize,
    acted: bool,
    observing: bool,
    tok: Option<Tokenizer<'static, Rc<TokConfig>>>,
    observe_total: usize,
    request_ended: bool,
    would_act: bool,
    response_status: Option<u16>,
    response_before_end: bool,
    /// The upstream status after a splice was already looked at (counted at most once).
    acted_status_seen: bool,
    media_index: usize,
    finalized: bool,
}

/// The `:status` of the response, if the host has one.
fn response_status<H: Host>(host: &H) -> Option<u16> {
    host.response_header(":status").ok().flatten().and_then(|v| std::str::from_utf8(&v).ok().and_then(|s| s.trim().parse::<u16>().ok()))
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
            has_content_length: false,
            seen: 0,
            acted: false,
            observing: false,
            tok: None,
            observe_total: 0,
            request_ended: false,
            would_act: false,
            response_status: None,
            response_before_end: false,
            acted_status_seen: false,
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
    pub fn acted(&self) -> bool {
        self.acted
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

    fn count_tokenizer<H: Host>(&self, host: &H, d: &Decision) {
        let ids = self.shared.ids;
        bump(host, ids.depth_bypass, i64::from(d.metrics.depth_bypass));
        bump(host, ids.dup_key, i64::from(d.metrics.dup_key));
        bump(host, ids.span_limit, i64::from(d.metrics.span_limit));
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
        let pairs = match host.request_headers() {
            Ok(p) => p,
            Err(_) => {
                host.log(LogLevel::Warn, "wg-normalize: request headers unavailable, passing through");
                self.bypass(None);
                return Action::Continue;
            }
        };
        let eligible = match meta::analyze(&pairs, &cfg) {
            Ok(e) => e,
            Err(reason) => {
                if reason == Reason::Oversize {
                    bump(host, ids.overflow_bypass, 1);
                }
                self.bypass(Some(reason));
                return Action::Continue;
            }
        };
        self.has_content_length = eligible.has_content_length;
        self.source = eligible.source;
        self.media_index = eligible.media_index;
        match cfg.mode {
            Mode::Enforce => self.enforce_headers(host, end_of_stream, &cfg),
            Mode::Observe => self.observe_headers(end_of_stream, &cfg),
            Mode::Off => Action::Continue,
        }
    }

    fn enforce_headers<H: Host>(&mut self, host: &H, end_of_stream: bool, cfg: &ModuleConfig) -> Action {
        if end_of_stream {
            // No body: a Normalize graft has nothing to do and never replies. It is still a decision
            // ("no"), counted like the OBSERVE decision on an empty body (I-15 parity).
            bump(host, self.shared.ids.decisions, 1);
            self.st = St::Done;
            return Action::Continue;
        }
        match self.shared.acquire(&self.source, &cfg.limits) {
            Ok(()) => {
                self.holds_slot = true;
                bump(host, self.shared.ids.buffered_streams, 1);
                self.st = St::Buffering;
                Action::Pause
            }
            Err(_) => {
                bump(host, self.shared.ids.cap_bypass, 1);
                self.bypass(None);
                Action::Continue
            }
        }
    }

    fn observe_headers(&mut self, end_of_stream: bool, cfg: &ModuleConfig) -> Action {
        self.observing = true;
        if end_of_stream {
            self.request_ended = true;
            self.would_act = false;
            self.st = St::Done;
        } else {
            self.tok = Some(Tokenizer::with_config(Rc::clone(&cfg.tokenizer)));
            self.st = St::Observing;
        }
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
            St::Observing => {
                self.close_observe(host);
                Action::Continue
            }
            _ => Action::Continue,
        }
    }

    fn enforce_body<H: Host>(&mut self, host: &H, body_size: usize, end_of_stream: bool) -> Action {
        // `body_size` is either the chunk or the cumulative length (D-07, GO-14 S10). Taking the maximum is
        // right for both readings when it is used as a lower bound; the actual buffer is measured at the end.
        self.seen = self.seen.max(body_size);
        if self.seen > self.cfg.limits.max_body {
            bump(host, self.shared.ids.overflow_bypass, 1);
            self.release_slot(host);
            self.bypass(None);
            return Action::Continue;
        }
        if !end_of_stream {
            return Action::Pause;
        }
        self.finish_enforce(host)
    }

    /// The body or trailers ended while buffering: decide, splice, and resume with exactly one Continue.
    fn finish_enforce<H: Host>(&mut self, host: &H) -> Action {
        let ids = self.shared.ids;
        let cfg = Rc::clone(&self.cfg);
        self.release_slot(host);
        self.st = St::Done;
        if self.expired(host) {
            bump(host, ids.expired, 1);
            return Action::Continue;
        }
        let body = match host.request_body(0, WHOLE_BUFFER) {
            Ok(b) => b,
            Err(_) => {
                host.log(LogLevel::Warn, "wg-normalize: body unavailable, passing through");
                return Action::Continue;
            }
        };
        let orig_len = body.len();
        if orig_len > cfg.limits.max_body {
            bump(host, ids.overflow_bypass, 1);
            return Action::Continue;
        }
        let decision = plan(&cfg.tokenizer, &body);
        self.count_tokenizer(host, &decision);
        bump(host, ids.decisions, 1);
        if decision.outcome != Outcome::Splice {
            return Action::Continue;
        }
        let mut spliced = body.clone();
        let new_len = match compact_in_place(&mut spliced, decision.splice_spans()) {
            Ok(n) => n,
            Err(_) => {
                host.log(LogLevel::Error, "wg-normalize: planned spans were refused, passing through");
                return Action::Continue;
            }
        };
        spliced.truncate(new_len);
        if host.set_request_body(0, orig_len, &spliced).is_err() {
            host.log(LogLevel::Error, "wg-normalize: set body failed, passing through");
            return Action::Continue;
        }
        if self.has_content_length {
            let value = spliced.len().to_string();
            if host.replace_request_header("content-length", value.as_bytes()).is_err() {
                host.log(LogLevel::Error, "wg-normalize: content-length replace failed, restoring the body");
                let _ = host.set_request_body(0, spliced.len(), &body);
                return Action::Continue;
            }
        }
        self.acted = true;
        bump(host, ids.acted, 1);
        Action::Continue
    }

    fn observe_body<H: Host>(&mut self, host: &H, body_size: usize, end_of_stream: bool) -> Action {
        let chunk = if body_size > 0 { host.request_body(0, body_size) } else { Ok(Vec::new()) };
        let Ok(chunk) = chunk else {
            host.log(LogLevel::Warn, "wg-normalize: observed body unavailable, ignoring the stream");
            self.abandon_observe();
            return Action::Continue;
        };
        // Not buffering, so each callback carries only the new bytes.
        self.observe_total = self.observe_total.saturating_add(chunk.len());
        if self.observe_total > self.cfg.limits.max_body {
            bump(host, self.shared.ids.overflow_bypass, 1);
            self.abandon_observe();
            return Action::Continue;
        }
        if let Some(tok) = self.tok.as_mut() {
            tok.feed(&chunk);
        }
        if end_of_stream {
            self.close_observe(host);
        }
        Action::Continue
    }

    fn abandon_observe(&mut self) {
        self.tok = None;
        self.observing = false;
        self.bypass(None);
    }

    /// Close the OBSERVE decision: `would_act` is whether ENFORCE would have spliced.
    fn close_observe<H: Host>(&mut self, host: &H) {
        if let Some(tok) = self.tok.take() {
            let d = tok.finish();
            self.count_tokenizer(host, &d);
            self.would_act = d.outcome == Outcome::Splice;
        }
        self.request_ended = true;
        self.st = St::Done;
    }

    // ------------------------------------------------------------ response and end of stream

    pub fn on_response_headers<H: Host>(&mut self, host: &H) -> Action {
        if self.acted {
            if host.add_response_header(ACTION_HEADER, ACTION_NORMALIZE).is_err() {
                host.log(LogLevel::Warn, "wg-normalize: could not add x-wiregraft-action");
            }
            // Alert-only signal (design §6.7): the spliced request was still rejected upstream.
            if !self.acted_status_seen {
                self.acted_status_seen = true;
                if response_status(host).is_some_and(|s| self.cfg.failure_statuses.contains(&s)) {
                    bump(host, self.shared.ids.acted_upstream_rejected, 1);
                }
            }
        }
        if self.observing && self.response_status.is_none() {
            self.response_status = response_status(host);
            self.response_before_end = !self.request_ended;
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

    /// Run once: give back any buffer slot (I-16) and classify an observed stream (REQ-N-07).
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
        if self.response_before_end {
            bump(host, ids.undetermined, 1);
        } else if !self.request_ended || self.response_status.is_none() {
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
