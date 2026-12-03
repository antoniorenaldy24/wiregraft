//! `wg-api` (D3b): exactly the endpoints of design §8.4, their authentication and rate limits, SSE, the
//! sandbox rooms, the stateless `/tier` and the audit log of anonymous rejections (tasks 10, 11).
//!
//! `wg-api` holds no keys. It authenticates callers (D1 tokens bound to an mTLS client certificate or a
//! source IP; room tokens), sets their identity, and forwards everything stateful to `wg-controller` over
//! the fixed-schema RPC.

use std::collections::BTreeMap;

use graft_ir::{tier, TierContext};
use serde::Deserialize;
use serde_json::{json, Value};

use crate::audit::{AuditLimits, AuditLog};
use crate::canon::sha256_hex;
use crate::error::{other, Reject};
use crate::policyfile::Approvers;
use crate::rpc::{Op, Rpc, RpcRequest, RpcResponse, RPC_VERSION};
use crate::types::{Identity, IdentityKind, RouteEntry};

pub const MAX_BODY: usize = 64 * 1024;
pub const TIER_MAX_BYTES: usize = 16 * 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HttpRequest {
    pub method: String,
    pub path: String,
    pub query: String,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
    pub peer_ip: String,
    /// SHA-256 of the verified mTLS client certificate, set by the server from the trusted proxy.
    pub client_cert_sha256: Option<String>,
}

impl HttpRequest {
    pub fn new(method: &str, path: &str, peer_ip: &str) -> HttpRequest {
        let (p, q) = path.split_once('?').unwrap_or((path, ""));
        HttpRequest { method: method.into(), path: p.into(), query: q.into(), headers: Vec::new(), body: Vec::new(), peer_ip: peer_ip.into(), client_cert_sha256: None }
    }

    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers.iter().find(|(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| v.as_str())
    }

    pub fn with_header(mut self, k: &str, v: &str) -> HttpRequest {
        self.headers.push((k.to_ascii_lowercase(), v.to_string()));
        self
    }

    pub fn with_body(mut self, b: &[u8]) -> HttpRequest {
        self.body = b.to_vec();
        self
    }

    pub fn with_json(self, v: &Value) -> HttpRequest {
        let b = serde_json::to_vec(v).unwrap_or_default();
        self.with_header("content-type", "application/json").with_body(&b)
    }

    fn bearer(&self) -> Option<&str> {
        self.header("authorization").and_then(|v| v.strip_prefix("Bearer ")).map(str::trim)
    }

    fn query_param(&self, k: &str) -> Option<&str> {
        self.query.split('&').filter_map(|kv| kv.split_once('=')).find(|(a, _)| *a == k).map(|(_, v)| v)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HttpResponse {
    pub status: u16,
    pub content_type: &'static str,
    pub body: Vec<u8>,
    /// For `/events`: the stream continues after this sequence number, for this room (if any).
    pub sse: Option<(Option<u64>, Option<String>)>,
}

impl HttpResponse {
    pub fn json(status: u16, v: &Value) -> HttpResponse {
        HttpResponse { status, content_type: "application/json", body: serde_json::to_vec(v).unwrap_or_default(), sse: None }
    }

    pub fn reject(r: &Reject) -> HttpResponse {
        HttpResponse::json(r.status, &r.to_json())
    }

    pub fn body_json(&self) -> Value {
        serde_json::from_slice(&self.body).unwrap_or(Value::Null)
    }
}

/// How a D1 token is bound (REQ-CT-08.2).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Binding {
    ClientCert(String),
    SourceIp(String),
}

/// A D1 token, stored as its SHA-256 only.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct D1Token {
    pub token_id: String,
    pub token_sha256: String,
    pub binding: Binding,
}

#[derive(Debug, Clone)]
pub struct ApiConfig {
    pub d1_tokens: Vec<D1Token>,
    /// Route schemas for the stateless `/tier` oracle (public data).
    pub routes: Vec<RouteEntry>,
    /// Keyed approver public keys (public data), for A2 amendment signatures in `/tier`.
    pub approvers: Approvers,
    pub audit: AuditLimits,
    pub tier_per_min_ip: u32,
    pub approvals_per_min_room: u32,
    pub d1_per_min_token: u32,
    pub rooms_per_ip: usize,
    pub room_token_ttl_ms: u64,
}

impl Default for ApiConfig {
    fn default() -> Self {
        ApiConfig {
            d1_tokens: Vec::new(),
            routes: Vec::new(),
            approvers: Approvers::default(),
            audit: AuditLimits::default(),
            tier_per_min_ip: 10,
            approvals_per_min_room: 20,
            d1_per_min_token: 60,
            rooms_per_ip: 1,
            room_token_ttl_ms: 15 * 60 * 1000,
        }
    }
}

/// Fixed one-minute windows per key.
#[derive(Debug, Clone, Default)]
pub struct RateLimiter {
    windows: BTreeMap<String, (u64, u32)>,
}

pub const MAX_LIMITER_KEYS: usize = 50_000;

impl RateLimiter {
    pub fn allow(&mut self, key: &str, limit: u32, now_ms: u64) -> bool {
        if self.windows.len() >= MAX_LIMITER_KEYS && !self.windows.contains_key(key) {
            self.windows.retain(|_, (t, _)| now_ms.saturating_sub(*t) < 60_000);
        }
        let w = self.windows.entry(key.to_string()).or_insert((now_ms, 0));
        if now_ms.saturating_sub(w.0) >= 60_000 {
            *w = (now_ms, 0);
        }
        if w.1 >= limit {
            return false;
        }
        w.1 += 1;
        true
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct RoomToken {
    room_session: String,
    ip: String,
    created_ms: u64,
}

/// The endpoints of §8.4: (method, path pattern). `{}` matches one path segment.
pub const ENDPOINTS: [(&str, &str); 16] = [
    ("GET", "/api/v1/events"),
    ("GET", "/api/v1/grafts"),
    ("GET", "/api/v1/grafts/{}"),
    ("GET", "/api/v1/certs/{}"),
    ("POST", "/api/v1/tier"),
    ("POST", "/api/v1/sandbox/rooms"),
    ("POST", "/api/v1/sandbox/{}/break"),
    ("POST", "/api/v1/sandbox/{}/probe"),
    ("POST", "/api/v1/sandbox/{}/cheat"),
    ("POST", "/api/v1/sandbox/{}/retire"),
    ("POST", "/api/v1/approvals"),
    ("POST", "/api/v1/d1/ir_suggest"),
    ("POST", "/api/v1/d1/verify"),
    ("POST", "/api/v1/d1/activate_observe"),
    ("POST", "/api/v1/d1/status"),
    ("GET", "/healthz"),
];

fn matches(pattern: &str, path: &str) -> Option<Vec<String>> {
    let (p, q): (Vec<&str>, Vec<&str>) = (pattern.split('/').collect(), path.split('/').collect());
    if p.len() != q.len() {
        return None;
    }
    let mut params = Vec::new();
    for (a, b) in p.iter().zip(q.iter()) {
        if *a == "{}" {
            if b.is_empty() || !b.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-' || c == b'_') {
                return None;
            }
            params.push(b.to_string());
        } else if a != b {
            return None;
        }
    }
    Some(params)
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct IrSuggestBody {
    #[serde(default)]
    route_id: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct VerifyBody {
    ir: Value,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct GraftBody {
    graft_id: String,
}

pub struct Api {
    cfg: ApiConfig,
    rooms: BTreeMap<String, RoomToken>,
    limiter: RateLimiter,
    pub audit: AuditLog,
}

impl Api {
    pub fn new(cfg: ApiConfig) -> Api {
        Api { audit: AuditLog::new(cfg.audit), cfg, rooms: BTreeMap::new(), limiter: RateLimiter::default() }
    }

    pub fn config(&self) -> &ApiConfig {
        &self.cfg
    }

    fn rpc(&self, rpc: &mut dyn Rpc, caller: Identity, op: Op) -> RpcResponse {
        rpc.call(RpcRequest { v: RPC_VERSION, caller, op })
    }

    fn from_rpc(r: RpcResponse) -> HttpResponse {
        HttpResponse::json(r.status, &r.body)
    }

    /// Record an anonymous rejection and return it.
    fn anon_reject(&mut self, req: &HttpRequest, r: Reject, now_ms: u64) -> HttpResponse {
        self.audit.record(now_ms, &req.peer_ip, &req.path, r.status, r.code, &r.detail);
        HttpResponse::reject(&r)
    }

    fn room_of(&mut self, req: &HttpRequest, now_ms: u64) -> Option<String> {
        let token = req.bearer()?;
        let key = sha256_hex(token.as_bytes());
        let t = self.rooms.get(&key)?;
        if now_ms.saturating_sub(t.created_ms) > self.cfg.room_token_ttl_ms {
            self.rooms.remove(&key);
            return None;
        }
        Some(t.room_session.clone())
    }

    fn d1_of(&self, req: &HttpRequest) -> Result<String, Reject> {
        let token = req.bearer().ok_or_else(|| other::unauthorized("a D1 token is required"))?;
        let sha = sha256_hex(token.as_bytes());
        let t = self.cfg.d1_tokens.iter().find(|t| t.token_sha256 == sha).ok_or_else(|| other::unauthorized("unknown D1 token"))?;
        let bound = match &t.binding {
            Binding::ClientCert(c) => req.client_cert_sha256.as_deref() == Some(c.as_str()),
            Binding::SourceIp(ip) => req.peer_ip == *ip,
        };
        if !bound {
            return Err(other::unauthorized("the D1 token is bound to another client certificate or source IP"));
        }
        Ok(t.token_id.clone())
    }

    pub fn handle(&mut self, req: &HttpRequest, rpc: &mut dyn Rpc, now_ms: u64) -> HttpResponse {
        if req.body.len() > MAX_BODY {
            return self.anon_reject(req, other::too_large("request body over 64 KiB"), now_ms);
        }
        let mut found = None;
        let mut path_known = false;
        for (m, p) in ENDPOINTS {
            if let Some(params) = matches(p, &req.path) {
                path_known = true;
                if m == req.method {
                    found = Some((p, params));
                    break;
                }
            }
        }
        let Some((pattern, params)) = found else {
            let r = if path_known { other::method_not_allowed(format!("{} is not allowed here", req.method)) } else { other::not_found("no such endpoint") };
            return self.anon_reject(req, r, now_ms);
        };
        let public = Identity::new(IdentityKind::Controller, "wg-api:public");
        match pattern {
            "/healthz" => HttpResponse { status: 200, content_type: "text/plain", body: b"ok".to_vec(), sse: None },
            "/api/v1/events" => {
                let room = self.room_of(req, now_ms);
                let after = req.header("last-event-id").or_else(|| req.query_param("after")).and_then(|s| s.parse::<u64>().ok());
                let caller = room.as_ref().map(|r| Identity::new(IdentityKind::Room, r)).unwrap_or(public);
                let r = self.rpc(rpc, caller, Op::Events { after_seq: after, room_session: room.clone() });
                if r.status != 200 {
                    return Self::from_rpc(r);
                }
                let events = r.body.as_array().cloned().unwrap_or_default();
                let mut last = after;
                let mut body = String::new();
                for e in &events {
                    let seq = e.get("seq").and_then(Value::as_u64).unwrap_or(0);
                    let kind = e.get("type").and_then(Value::as_str).unwrap_or("event");
                    body.push_str(&format!("id: {seq}\nevent: {kind}\ndata: {}\n\n", serde_json::to_string(e).unwrap_or_default()));
                    last = Some(seq);
                }
                HttpResponse { status: 200, content_type: "text/event-stream", body: body.into_bytes(), sse: Some((last, room)) }
            }
            "/api/v1/grafts" => Self::from_rpc(self.rpc(rpc, public, Op::ListGrafts)),
            "/api/v1/grafts/{}" => Self::from_rpc(self.rpc(rpc, public, Op::GetGraft { graft_id: params.first().cloned().unwrap_or_default() })),
            "/api/v1/certs/{}" => Self::from_rpc(self.rpc(rpc, public, Op::GetCert { sha256: params.first().cloned().unwrap_or_default() })),
            "/api/v1/tier" => {
                if !self.limiter.allow(&format!("tier:{}", req.peer_ip), self.cfg.tier_per_min_ip, now_ms) {
                    return self.anon_reject(req, other::rate_limited("/tier allows 10 requests per minute per IP"), now_ms);
                }
                if req.body.len() > TIER_MAX_BYTES {
                    return self.anon_reject(req, other::too_large("/tier accepts at most 16 KiB"), now_ms);
                }
                HttpResponse::json(200, &self.tier(&req.body))
            }
            "/api/v1/sandbox/rooms" => {
                let live = self.rooms.values().filter(|t| t.ip == req.peer_ip && now_ms.saturating_sub(t.created_ms) <= self.cfg.room_token_ttl_ms).count();
                if live >= self.cfg.rooms_per_ip {
                    return self.anon_reject(req, other::rate_limited("one active room per IP"), now_ms);
                }
                let r = self.rpc(rpc, public, Op::OpenRoom);
                if r.status != 200 {
                    return Self::from_rpc(r);
                }
                let Ok(token) = crate::canon::random_hex16() else {
                    return HttpResponse::reject(&other::internal("no CSPRNG"));
                };
                let session = r.body.get("room_session").and_then(Value::as_str).unwrap_or("").to_string();
                self.rooms.retain(|_, t| now_ms.saturating_sub(t.created_ms) <= self.cfg.room_token_ttl_ms);
                self.rooms.insert(sha256_hex(token.as_bytes()), RoomToken { room_session: session.clone(), ip: req.peer_ip.clone(), created_ms: now_ms });
                let mut body = r.body.clone();
                body["room_token"] = json!(token);
                HttpResponse::json(200, &body)
            }
            p if p.starts_with("/api/v1/sandbox/{}/") => {
                let Some(room) = self.room_of(req, now_ms) else {
                    return self.anon_reject(req, other::unauthorized("a room token is required"), now_ms);
                };
                let want = params.first().cloned().unwrap_or_default();
                if room.split(':').next() != Some(want.as_str()) {
                    return self.anon_reject(req, other::forbidden("the room token belongs to another room"), now_ms);
                }
                let caller = Identity::new(IdentityKind::Room, &room);
                let op = match p.rsplit('/').next().unwrap_or("") {
                    "break" => Op::RoomBreak { room_session: room },
                    "probe" => Op::RoomProbe { room_session: room },
                    "cheat" => Op::RoomCheat { room_session: room },
                    _ => Op::RoomRetire { room_session: room },
                };
                let is_cheat = matches!(op, Op::RoomCheat { .. });
                let r = self.rpc(rpc, caller, op);
                if is_cheat && r.status >= 400 {
                    let code = r.code.clone().unwrap_or_default();
                    self.audit.record(now_ms, &req.peer_ip, &req.path, r.status, &code, "cheat rejected by Layer 2");
                }
                Self::from_rpc(r)
            }
            "/api/v1/approvals" => self.approvals(req, rpc, now_ms),
            d1 => {
                let token_id = match self.d1_of(req) {
                    Ok(t) => t,
                    Err(r) => return self.anon_reject(req, r, now_ms),
                };
                if !self.limiter.allow(&format!("d1:{token_id}"), self.cfg.d1_per_min_token, now_ms) {
                    return HttpResponse::reject(&other::rate_limited("D1 endpoints allow 60 requests per minute per token"));
                }
                let caller = Identity::new(IdentityKind::D1, &token_id);
                let bad = |e: serde_json::Error| HttpResponse::reject(&other::bad_request(e.to_string()));
                let body = if req.body.is_empty() { b"{}".as_slice() } else { req.body.as_slice() };
                let op = match d1 {
                    "/api/v1/d1/ir_suggest" => match serde_json::from_slice::<IrSuggestBody>(body) {
                        Ok(b) => Op::IrSuggest { route_id: b.route_id },
                        Err(e) => return bad(e),
                    },
                    "/api/v1/d1/verify" => match serde_json::from_slice::<VerifyBody>(body) {
                        Ok(b) => Op::Verify { ir: b.ir },
                        Err(e) => return bad(e),
                    },
                    "/api/v1/d1/activate_observe" => match serde_json::from_slice::<GraftBody>(body) {
                        Ok(b) => Op::ActivateObserve { graft_id: b.graft_id },
                        Err(e) => return bad(e),
                    },
                    _ => match serde_json::from_slice::<GraftBody>(body) {
                        Ok(b) => Op::Status { graft_id: b.graft_id },
                        Err(e) => return bad(e),
                    },
                };
                Self::from_rpc(self.rpc(rpc, caller, op))
            }
        }
    }

    fn approvals(&mut self, req: &HttpRequest, rpc: &mut dyn Rpc, now_ms: u64) -> HttpResponse {
        let Ok(approval) = serde_json::from_slice::<Value>(&req.body) else {
            return self.anon_reject(req, other::bad_request("the approval is not JSON"), now_ms);
        };
        let class = approval.get("approver_class").and_then(Value::as_str).unwrap_or("").to_string();
        let (approver, rate_key) = match class.as_str() {
            "sandbox_demo" => {
                let Some(room) = self.room_of(req, now_ms) else {
                    return self.anon_reject(req, other::unauthorized("a demo approval needs the room token"), now_ms);
                };
                if approval.get("room_session").and_then(Value::as_str) != Some(room.as_str()) {
                    return self.anon_reject(req, other::forbidden("the approval names another room session"), now_ms);
                }
                // An unauthenticated demo dashboard session ("Demo approval (unauthenticated session)").
                let session = req.header("x-wg-demo-session").unwrap_or("anonymous").to_string();
                (Identity::new(IdentityKind::DemoSession, &session), format!("approvals:{room}"))
            }
            "keyed" => {
                let id = approval.get("approver_id").and_then(Value::as_str).unwrap_or("").to_string();
                (Identity::new(IdentityKind::Keyed, &id), format!("approvals:keyed:{id}"))
            }
            _ => (Identity::auto_demo(), format!("approvals:ip:{}", req.peer_ip)),
        };
        if !self.limiter.allow(&rate_key, self.cfg.approvals_per_min_room, now_ms) {
            return self.anon_reject(req, other::rate_limited("/approvals allows 20 requests per minute per room"), now_ms);
        }
        let r = self.rpc(rpc, approver.clone(), Op::Approve { approval, approver });
        if r.status >= 400 && class == "sandbox_demo" {
            // Bad pairing codes and other demo rejections are anonymous: audit log, not ledger.
            let code = r.code.clone().unwrap_or_default();
            let detail = r.body.get("detail").and_then(Value::as_str).unwrap_or("").to_string();
            self.audit.record(now_ms, &req.peer_ip, &req.path, r.status, &code, &detail);
        }
        Self::from_rpc(r)
    }

    /// The same `tier()`, stateless: route schema from the spec, keyed approvers' public keys.
    pub fn tier(&self, body: &[u8]) -> Value {
        let ir = match graft_ir::load(body) {
            Ok(ir) => ir,
            Err(e) => return json!({"tier": "REFUSE", "reason": e.code()}),
        };
        let v = graft_ir::ir_value(&ir).unwrap_or(Value::Null);
        let m = v.pointer("/route_scope/method").and_then(Value::as_str).unwrap_or("");
        let p = v.pointer("/route_scope/path").and_then(Value::as_str).unwrap_or("");
        let amend = self.cfg.approvers.amendment_registry();
        let t = match self.cfg.routes.iter().find(|r| r.matches(m, p)) {
            Some(r) => tier(&ir, &TierContext { schema: &r.schema, amendments: &amend }),
            None => tier(&ir, &TierContext { schema: &graft_ir::NoSchema, amendments: &amend }),
        };
        json!({
            "tier": t.as_str(),
            "semantic_ir_sha256": graft_ir::semantic_ir_sha256(&ir).ok(),
            "behavior_sentence": graft_ir::behavior_sentence(&ir),
        })
    }
}
