//! Event log and SSE framing per `schemas/sse-event.json` (REQ-CT-08.3). The UI renders only from these.
//! `detail` never carries raw captured request bytes.

use std::collections::VecDeque;

use serde::Serialize;
use serde_json::Value;

use crate::types::Mode;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum EventType {
    Incident,
    IrSuggested,
    VerifyProgress,
    Certified,
    Counterexample,
    ObserveTick,
    Veto,
    PromotionReady,
    Approved,
    Activation,
    Canary,
    BreakerTrip,
    Ungraft,
    RetireProgress,
    Retired,
    Expired,
    Revoked,
    CheatRejected,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum Label {
    Live,
    Recorded,
    Replay,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ActivationState {
    Idle,
    Pushing,
    WorkersReady,
    Canary,
    Active,
    RolledBack,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ActivationView {
    pub state: ActivationState,
    pub k: u64,
    pub n: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum BreakerState {
    Armed,
    Tripped,
    Disarmed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum LastCanary {
    Pass,
    Fail,
    None,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct BreakerView {
    pub state: BreakerState,
    pub last_canary: LastCanary,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Event {
    pub seq: u64,
    pub ts: String,
    /// Required by the schema; `null` for events outside a room.
    pub room_session: Option<String>,
    #[serde(rename = "type")]
    pub kind: EventType,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub graft_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mode: Option<Mode>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tier: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub window_s: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub requests_seen: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub would_act: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub vetoes: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub accepted_not_acted: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub undetermined: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub aborted: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub v_min: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub t_min: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub activation: Option<ActivationView>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub breaker: Option<BreakerView>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ttl_remaining_s: Option<u64>,
    /// Two-cohort KPI over the last 10 s (`crate::kpi`), on `observe_tick` and `canary` events.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub kpi: Option<crate::kpi::Kpi>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detail: Option<Value>,
    pub label: Label,
}

impl Event {
    pub fn new(kind: EventType) -> Event {
        Event {
            seq: 0,
            ts: String::new(),
            room_session: None,
            kind,
            graft_id: None,
            mode: None,
            tier: None,
            window_s: None,
            requests_seen: None,
            would_act: None,
            vetoes: None,
            accepted_not_acted: None,
            undetermined: None,
            aborted: None,
            v_min: None,
            t_min: None,
            activation: None,
            breaker: None,
            ttl_remaining_s: None,
            kpi: None,
            detail: None,
            label: Label::Live,
        }
    }

    pub fn graft(mut self, graft_id: &str) -> Event {
        self.graft_id = Some(graft_id.to_string());
        self
    }

    pub fn room(mut self, room_session: Option<&str>) -> Event {
        self.room_session = room_session.map(str::to_string);
        self
    }

    pub fn mode(mut self, m: Mode) -> Event {
        self.mode = Some(m);
        self
    }

    pub fn detail(mut self, d: Value) -> Event {
        self.detail = Some(d);
        self
    }

    pub fn label(mut self, l: Label) -> Event {
        self.label = l;
        self
    }

    pub fn to_value(&self) -> Value {
        serde_json::to_value(self).unwrap_or(Value::Null)
    }

    /// One SSE frame: `id`, `event` and a single-line `data`.
    pub fn sse_frame(&self) -> String {
        let data = serde_json::to_string(self).unwrap_or_default();
        let kind = serde_json::to_value(self.kind).ok().and_then(|v| v.as_str().map(str::to_string)).unwrap_or_default();
        format!("id: {}\nevent: {kind}\ndata: {data}\n\n", self.seq)
    }
}

/// Room for the RPC envelope (`{"status":200,"body":...}`) around an events page.
pub const MAX_EVENTS_PAGE_BYTES: usize = crate::rpc::MAX_RPC_RESPONSE_BYTES - 16 * 1024;
/// An event the controller emits is a few hundred bytes; anything above this is truncated in a page.
pub const MAX_EVENT_BYTES: usize = 64 * 1024;

/// In-memory event log with a fixed capacity; sequence numbers never repeat.
#[derive(Debug, Clone)]
pub struct EventLog {
    next_seq: u64,
    cap: usize,
    events: VecDeque<Event>,
}

impl Default for EventLog {
    fn default() -> Self {
        EventLog { next_seq: 0, cap: 10_000, events: VecDeque::new() }
    }
}

impl EventLog {
    pub fn push(&mut self, now_ms: u64, mut e: Event) -> u64 {
        e.seq = self.next_seq;
        e.ts = crate::time::utc_ms(now_ms);
        self.next_seq = self.next_seq.saturating_add(1);
        if self.events.len() >= self.cap {
            self.events.pop_front();
        }
        let seq = e.seq;
        self.events.push_back(e);
        seq
    }

    /// Events after `after_seq` (`None`: all), visible to `room_session`: events of that room and events
    /// outside any room. Public readers (`room_session = None`) see only events outside rooms.
    pub fn since(&self, after_seq: Option<u64>, room_session: Option<&str>) -> Vec<&Event> {
        self.events
            .iter()
            .filter(|e| after_seq.is_none_or(|a| e.seq > a))
            .filter(|e| e.room_session.is_none() || e.room_session.as_deref() == room_session)
            .collect()
    }

    /// One page of `since(after_seq, room_session)` as JSON, oldest first, whose serialized size stays within
    /// `max_bytes` (an array of the events, commas included). The caller asks again after the last `seq` it
    /// got, so a backlog larger than one RPC response is delivered over several polls instead of failing.
    /// A single event larger than `MAX_EVENT_BYTES` is sent with `detail: {"truncated": true}` so the stream
    /// always moves forward.
    pub fn page(&self, after_seq: Option<u64>, room_session: Option<&str>, max_bytes: usize) -> Vec<Value> {
        let mut out = Vec::new();
        let mut used: usize = 2; // "[" and "]"
        for e in self.since(after_seq, room_session) {
            let mut v = e.to_value();
            let mut len = serde_json::to_vec(&v).map(|b| b.len()).unwrap_or(usize::MAX);
            if len > MAX_EVENT_BYTES {
                v["detail"] = serde_json::json!({"truncated": true});
                len = serde_json::to_vec(&v).map(|b| b.len()).unwrap_or(usize::MAX);
            }
            let next = used.saturating_add(len).saturating_add(1);
            if next > max_bytes && !out.is_empty() {
                break;
            }
            used = next;
            out.push(v);
        }
        out
    }

    pub fn all(&self) -> impl Iterator<Item = &Event> {
        self.events.iter()
    }

    pub fn last_of(&self, kind: EventType) -> Option<&Event> {
        self.events.iter().rev().find(|e| e.kind == kind)
    }
}
