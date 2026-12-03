//! Incident engine (design §8.7, REQ-CT-11): typed features in, a candidate IR out. It has no access to
//! the activation path, so it cannot activate anything.
//!
//! Rule for the demo wedge: on a guardable route the upstream 400/422 rate jumps, and the dominant typed
//! feature of the rejected requests is `quoted_int_at(<pointer>)` with schema type integer → suggest
//! `int_from_lexical(<pointer>)`.

use std::collections::BTreeMap;

use graft_ir::{tier, Tier, TierContext};
use serde_json::{json, Value};

use crate::tap::Features;
use crate::types::RouteEntry;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct Counts {
    total: u64,
    rejected: u64,
    quoted: BTreeMap<String, u64>,
}

impl Counts {
    fn rate_per_mille(&self) -> u64 {
        self.rejected.saturating_mul(1000).checked_div(self.total).unwrap_or(0)
    }
}

#[derive(Debug, Clone, Default)]
struct RouteWindow {
    start_ms: u64,
    cur: Counts,
    prev: Option<Counts>,
    reported: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Incident {
    pub route_id: String,
    pub rate_before_per_mille: u64,
    pub rate_now_per_mille: u64,
    pub requests: u64,
    pub dominant_pointer: String,
    pub share_per_mille: u64,
}

impl Incident {
    /// Typed detail for events and the `ir_suggest` reply.
    pub fn to_json(&self) -> Value {
        json!({
            "route_id": self.route_id,
            "rate_before_per_mille": self.rate_before_per_mille,
            "rate_now_per_mille": self.rate_now_per_mille,
            "requests": self.requests,
            "feature": {"quoted_int_at": self.dominant_pointer},
            "share_per_mille": self.share_per_mille,
        })
    }
}

#[derive(Debug, Clone)]
pub struct EngineParams {
    pub window_ms: u64,
    pub min_requests: u64,
    /// The rejected rate must reach this and at least `2 × before + jump_margin`.
    pub min_rate_per_mille: u64,
    pub jump_margin_per_mille: u64,
    pub min_share_per_mille: u64,
}

impl Default for EngineParams {
    fn default() -> Self {
        EngineParams { window_ms: 10_000, min_requests: 20, min_rate_per_mille: 200, jump_margin_per_mille: 50, min_share_per_mille: 500 }
    }
}

#[derive(Debug, Clone, Default)]
pub struct IncidentEngine {
    pub params: EngineParams,
    routes: BTreeMap<String, RouteWindow>,
}

impl IncidentEngine {
    pub fn new(params: EngineParams) -> IncidentEngine {
        IncidentEngine { params, routes: BTreeMap::new() }
    }

    fn roll(&mut self, now_ms: u64) {
        let w = self.params.window_ms.max(1);
        for rw in self.routes.values_mut() {
            if now_ms.saturating_sub(rw.start_ms) >= w {
                rw.prev = Some(std::mem::take(&mut rw.cur));
                rw.start_ms = now_ms;
                rw.reported = false;
            }
        }
    }

    pub fn observe(&mut self, now_ms: u64, f: &Features, routes: &[RouteEntry]) {
        let Some(id) = f.route_id.as_deref() else { return };
        if !routes.iter().any(|r| r.route_id == id && r.guardable) {
            return;
        }
        self.roll(now_ms);
        let rw = self.routes.entry(id.to_string()).or_insert_with(|| RouteWindow { start_ms: now_ms, ..Default::default() });
        rw.cur.total += 1;
        if f.status_class.is_rejection() {
            rw.cur.rejected += 1;
            for p in &f.quoted_int_at {
                *rw.cur.quoted.entry(p.clone()).or_insert(0) += 1;
            }
        }
    }

    /// Incidents in the current windows, each reported once per window.
    pub fn detect(&mut self, now_ms: u64) -> Vec<Incident> {
        self.roll(now_ms);
        let p = self.params.clone();
        let mut out = Vec::new();
        for (id, rw) in self.routes.iter_mut() {
            if rw.reported || rw.cur.total < p.min_requests || rw.cur.rejected == 0 {
                continue;
            }
            let now = rw.cur.rate_per_mille();
            let before = rw.prev.as_ref().map(Counts::rate_per_mille).unwrap_or(0);
            if now < p.min_rate_per_mille || now < before.saturating_mul(2).saturating_add(p.jump_margin_per_mille) {
                continue;
            }
            let Some((ptr, n)) = rw.cur.quoted.iter().max_by_key(|(k, n)| (**n, std::cmp::Reverse((*k).clone()))) else { continue };
            let share = n.saturating_mul(1000) / rw.cur.rejected;
            if share < p.min_share_per_mille {
                continue;
            }
            rw.reported = true;
            out.push(Incident {
                route_id: id.clone(),
                rate_before_per_mille: before,
                rate_now_per_mille: now,
                requests: rw.cur.total,
                dominant_pointer: ptr.clone(),
                share_per_mille: share,
            });
        }
        out
    }
}

/// A suggested graft: the IR, its computed tier and behavior sentence. Nothing is activated.
#[derive(Debug, Clone)]
pub struct Candidate {
    pub ir: Value,
    pub tier: Tier,
    pub sentence: Option<String>,
}

/// `graft-YYYYMMDD-NNN` from a UTC time and a counter.
pub fn graft_id(now_s: u64, n: u64) -> String {
    let d = crate::time::utc(now_s);
    format!("graft-{}{}{}-{:03}", d.get(0..4).unwrap_or("1970"), d.get(5..7).unwrap_or("01"), d.get(8..10).unwrap_or("01"), n % 1000)
}

/// The candidate IR for an incident. The pointer must be one of the route's integer pointers.
pub fn candidate(inc: &Incident, route: &RouteEntry, ttl_s: u64, graft_id: &str, amendments: &graft_ir::Ed25519Registry) -> Option<Candidate> {
    if !route.integer_pointers().contains(&inc.dominant_pointer) {
        return None;
    }
    let media: Vec<String> = route.schema.media_types.iter().take(4).cloned().collect();
    let ir = json!({
        "ir_version": "wiregraft.ir.v2",
        "graft_id": graft_id,
        "route_scope": {"method": route.method, "path": route.path},
        "openapi_spec_sha256": route.openapi_spec_sha256,
        "media_types": media,
        "action": "NORMALIZE",
        "transforms": [{"op": "int_from_lexical", "json_pointer": inc.dominant_pointer}],
        "policy": {"overflow": "PASSTHROUGH", "content_encoding": "PASSTHROUGH", "signed_requests": "PASSTHROUGH", "max_spans": 8, "ttl_seconds": ttl_s.clamp(60, 86_400)},
    });
    let typed = graft_ir::from_value(&ir).ok();
    let t = typed.as_ref().map(|g| tier(g, &TierContext { schema: &route.schema, amendments })).unwrap_or(Tier::Refuse);
    Some(Candidate { sentence: typed.as_ref().map(graft_ir::behavior_sentence), tier: t, ir })
}
