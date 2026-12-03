//! Tasks 1, 10 and 11: the fixed-schema RPC, domain separation (no internet listener in the controller,
//! no keys in wg-api), the §8.4 endpoints with their auth and rate limits, SSE per
//! `schemas/sse-event.json`, `/tier` and `/sandbox/{room}/cheat`.

mod common;

use std::io::{Cursor, Read, Write};

use common::*;
use proptest::prelude::*;
use serde_json::{json, Value};
use wg_controller::api::{Api, ApiConfig, Binding, D1Token, HttpRequest, ENDPOINTS, TIER_MAX_BYTES};
use wg_controller::canon::sha256_hex;
use wg_controller::fixtures::{self, CATALOG_GRAFT_ID};
use wg_controller::http::{parse_response, read_request, write_response};
use wg_controller::rpc::{decode_request, encode, serve_stream, Op, Rpc, RpcRequest, RpcResponse, MAX_RPC_BYTES, RPC_VERSION};
use wg_controller::types::{Identity, IdentityKind};

/// The RPC as wg-api uses it, through the wire format (encode → decode → handle → encode → decode).
struct Wire<'a> {
    rig: &'a mut Rig,
}

impl Rpc for Wire<'_> {
    fn call(&mut self, req: RpcRequest) -> RpcResponse {
        let line = encode(&req).expect("encode");
        let decoded = decode_request(line.strip_suffix(b"\n").unwrap_or(&line)).expect("decode");
        let resp = self.rig.ctl.handle(decoded, &mut self.rig.sim, None, self.rig.now);
        let out = encode(&resp).expect("encode response");
        serde_json::from_slice(&out).expect("decode response")
    }
}

const AGENT_TOKEN: &str = "d1-secret-token-for-tests";
const CERT_TOKEN: &str = "d1-cert-bound-token";

fn api() -> Api {
    let mut approvers = wg_controller::policyfile::Approvers::parse(wg_controller::policyfile::DEFAULT_APPROVERS).expect("approvers");
    approvers.add_keyed(fixtures::keyed_approver(&["sandbox-room-*"]));
    Api::new(ApiConfig {
        d1_tokens: vec![
            D1Token { token_id: "agent-1".into(), token_sha256: sha256_hex(AGENT_TOKEN.as_bytes()), binding: Binding::SourceIp("10.1.1.1".into()) },
            D1Token { token_id: "agent-2".into(), token_sha256: sha256_hex(CERT_TOKEN.as_bytes()), binding: Binding::ClientCert(fixtures::hex_of('c')) },
        ],
        routes: vec![fixtures::route()],
        approvers,
        ..ApiConfig::default()
    })
}

fn call(api: &mut Api, rig: &mut Rig, req: &HttpRequest) -> (u16, Value) {
    let now = rig.now;
    let resp = api.handle(req, &mut Wire { rig }, now);
    (resp.status, resp.body_json())
}

fn bearer(req: HttpRequest, token: &str) -> HttpRequest {
    req.with_header("authorization", &format!("Bearer {token}"))
}

#[test]
fn exactly_the_endpoints_of_8_4_exist() {
    assert_eq!(ENDPOINTS.len(), 16);
    let mut r = Rig::demo();
    let mut a = api();
    let (s, b) = call(&mut a, &mut r, &HttpRequest::new("GET", "/healthz", "1.2.3.4"));
    assert_eq!((s, b), (200, Value::Null));
    for (m, p) in [("GET", "/api/v1/admin"), ("POST", "/api/v1/grafts/x/activate"), ("GET", "/api/v2/grafts"), ("DELETE", "/api/v1/sandbox/rooms")] {
        let (s, _) = call(&mut a, &mut r, &HttpRequest::new(m, p, "1.2.3.4"));
        assert!(s == 404 || s == 405, "{m} {p} -> {s}");
    }
    assert_eq!(call(&mut a, &mut r, &HttpRequest::new("POST", "/api/v1/grafts", "1.2.3.4")).0, 405);
    assert_eq!(call(&mut a, &mut r, &HttpRequest::new("GET", "/api/v1/grafts/..", "1.2.3.4")).0, 404, "path parameters are plain segments");
    // Rejections from anonymous callers land in the audit log.
    assert!(a.audit.entries().len() >= 4);
}

#[test]
fn the_sandbox_lane_end_to_end_through_the_api() {
    let mut r = Rig::demo();
    let mut a = api();
    let (s, room) = call(&mut a, &mut r, &HttpRequest::new("POST", "/api/v1/sandbox/rooms", "5.5.5.5"));
    assert_eq!(s, 200, "{room}");
    let token = room["room_token"].as_str().expect("token").to_string();
    let session = room["room_session"].as_str().expect("session").to_string();
    let code = room["pairing_code"].as_str().expect("code").to_string();
    assert!(wg_controller::approval::is_pairing_code(&code));
    // One active room per IP.
    assert_eq!(call(&mut a, &mut r, &HttpRequest::new("POST", "/api/v1/sandbox/rooms", "5.5.5.5")).0, 429);
    // Another IP while the room is active: the controller says the room is busy.
    let (s, b) = call(&mut a, &mut r, &HttpRequest::new("POST", "/api/v1/sandbox/rooms", "6.6.6.6"));
    assert_eq!((s, b["error"].as_str()), (409, Some("ROOM_BUSY")));
    // Room actions need the room's token.
    assert_eq!(call(&mut a, &mut r, &HttpRequest::new("POST", "/api/v1/sandbox/room-1/break", "5.5.5.5")).0, 401);
    assert_eq!(call(&mut a, &mut r, &bearer(HttpRequest::new("POST", "/api/v1/sandbox/room-2/break", "5.5.5.5"), &token)).0, 403);
    let (s, b) = call(&mut a, &mut r, &bearer(HttpRequest::new("POST", "/api/v1/sandbox/room-1/break", "5.5.5.5"), &token));
    assert_eq!(s, 202, "{b}");
    r.run(200, 10);
    r.traffic(22, 10, 3, 0, 0);
    let promo = r.promotion_sha().expect("promotion");
    // A2 with a wrong pairing code: 403 and an audit entry; with the right one: 202.
    let mut appr = r.demo_a2(&session, &code).to_value();
    appr["pairing_code"] = json!(if code == "ABCDEF" { "ABCDEG" } else { "ABCDEF" });
    let before = a.audit.entries().len();
    let req = bearer(HttpRequest::new("POST", "/api/v1/approvals", "7.7.7.7").with_json(&appr), &token).with_header("x-wg-demo-session", "demo-1");
    let (s, b) = call(&mut a, &mut r, &req);
    assert_eq!((s, b["error"].as_str()), (403, Some("APPROVAL_INVALID")));
    assert_eq!(a.audit.entries().len(), before + 1);
    let appr = r.demo_a2(&session, &code).to_value();
    assert_eq!(appr["promotion_record_sha256"], json!(promo));
    let req = bearer(HttpRequest::new("POST", "/api/v1/approvals", "7.7.7.7").with_json(&appr), &token).with_header("x-wg-demo-session", "demo-1");
    assert_eq!(call(&mut a, &mut r, &req).0, 202);
    r.run(200, 10);
    let (s, g) = call(&mut a, &mut r, &HttpRequest::new("GET", &format!("/api/v1/grafts/{CATALOG_GRAFT_ID}"), "8.8.8.8"));
    assert_eq!((s, g["state"].as_str()), (200, Some("enforcing")));
    // Public certificate read, by hash.
    let sha = g["cert_sha256"].as_str().expect("sha").to_string();
    let (s, c) = call(&mut a, &mut r, &HttpRequest::new("GET", &format!("/api/v1/certs/{sha}"), "8.8.8.8"));
    assert_eq!((s, c["payloadType"].as_str()), (200, Some("application/vnd.wiregraft.graft-evidence.v4+json")));
    let (s, p) = call(&mut a, &mut r, &HttpRequest::new("GET", &format!("/api/v1/certs/{promo}"), "8.8.8.8"));
    assert_eq!((s, p["payloadType"].as_str()), (200, Some("application/vnd.wiregraft.promotion-record.v1+json")));
}

#[test]
fn approvals_are_rate_limited_per_room() {
    let mut r = Rig::demo();
    let mut a = api();
    let (_, room) = call(&mut a, &mut r, &HttpRequest::new("POST", "/api/v1/sandbox/rooms", "5.5.5.5"));
    let token = room["room_token"].as_str().expect("token").to_string();
    let session = room["room_session"].as_str().expect("session").to_string();
    let appr = r.demo_a2(&session, "ABCD23").to_value();
    let mut statuses = Vec::new();
    for _ in 0..21 {
        let req = bearer(HttpRequest::new("POST", "/api/v1/approvals", "7.7.7.7").with_json(&appr), &token);
        statuses.push(call(&mut a, &mut r, &req).0);
    }
    assert!(statuses[..20].iter().all(|s| *s != 429), "{statuses:?}");
    assert_eq!(statuses[20], 429);
}

#[test]
fn the_cheat_endpoint_returns_the_real_layer_2_answer() {
    let mut r = Rig::demo();
    let mut a = api();
    let (_, room) = call(&mut a, &mut r, &HttpRequest::new("POST", "/api/v1/sandbox/rooms", "5.5.5.5"));
    let token = room["room_token"].as_str().expect("token").to_string();
    let session = room["room_session"].as_str().expect("session").to_string();
    call(&mut a, &mut r, &bearer(HttpRequest::new("POST", "/api/v1/sandbox/room-1/break", "5.5.5.5"), &token));
    r.run(200, 10);
    let pushes = r.ctl.pushes().len();
    let (s, b) = call(&mut a, &mut r, &bearer(HttpRequest::new("POST", "/api/v1/sandbox/room-1/cheat", "5.5.5.5"), &token));
    assert_eq!(s, 403);
    // The same Layer 2 run directly gives the same answer: nothing canned.
    let direct = r.ctl.room_cheat(&session, &mut r.sim, r.now);
    assert_eq!((b["error"].as_str(), b["check"].as_u64()), (Some(direct.code), Some(u64::from(direct.check))));
    assert_eq!(direct.code, "TIER_MISMATCH");
    assert!(direct.detail.contains("REFUSE"));
    assert_eq!(r.ctl.pushes().len(), pushes, "the cheat never pushes");
    // And tier() of the cheat IR is REFUSE.
    let cheat = r.ctl.cheat_ir().expect("cheat ir");
    let (_, t) = call(&mut a, &mut r, &HttpRequest::new("POST", "/api/v1/tier", "5.5.5.5").with_json(&graft_ir::ir_value(&cheat).expect("value")));
    assert_eq!(t["tier"], "REFUSE");
    assert!(r.ctl.events().all().any(|e| e.kind == wg_controller::events::EventType::CheatRejected));
    assert!(a.audit.entries().iter().any(|e| e.endpoint.ends_with("/cheat") && e.code == "TIER_MISMATCH"));
}

#[test]
fn tier_is_stateless_size_limited_and_rate_limited() {
    let mut r = Rig::demo();
    let mut a = api();
    let ir = fixtures::normalize_ir(CATALOG_GRAFT_ID, &["/limit"]);
    let (s, b) = call(&mut a, &mut r, &HttpRequest::new("POST", "/api/v1/tier", "9.9.9.9").with_json(&ir));
    assert_eq!((s, b["tier"].as_str()), (200, Some("NORMALIZE")));
    assert!(b["behavior_sentence"].as_str().unwrap_or("").contains("/api/v1/items"));
    let (_, b) = call(&mut a, &mut r, &HttpRequest::new("POST", "/api/v1/tier", "9.9.9.9").with_body(b"{not json"));
    assert_eq!(b["tier"], "REFUSE");
    assert!(b["reason"].is_string());
    let (_, b) = call(&mut a, &mut r, &HttpRequest::new("POST", "/api/v1/tier", "9.9.9.9").with_json(&fixtures::block_a1_ir(CATALOG_GRAFT_ID, "invalid_utf8")));
    assert_eq!(b["tier"], "BLOCK");
    // 16 KiB limit.
    let big = vec![b' '; TIER_MAX_BYTES + 1];
    assert_eq!(call(&mut a, &mut r, &HttpRequest::new("POST", "/api/v1/tier", "9.9.9.8").with_body(&big)).0, 413);
    // 10 per minute per IP (three used above from 9.9.9.9).
    let statuses: Vec<u16> = (0..8).map(|_| call(&mut a, &mut r, &HttpRequest::new("POST", "/api/v1/tier", "9.9.9.9").with_json(&ir)).0).collect();
    assert_eq!(statuses, vec![200, 200, 200, 200, 200, 200, 200, 429]);
    r.now += 60_000;
    assert_eq!(call(&mut a, &mut r, &HttpRequest::new("POST", "/api/v1/tier", "9.9.9.9").with_json(&ir)).0, 200);
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(48))]
    // `/tier` runs the same tier() the controller re-derives.
    #[test]
    fn tier_matches_the_controller(ptrs in proptest::sample::subsequence(vec!["/limit", "/count", "/nested/qty", "/name", "/tags", "/x"], 1..4), max_spans in 1u64..70) {
        let r = Rig::demo();
        let a = api();
        let mut ir = fixtures::normalize_ir(CATALOG_GRAFT_ID, &ptrs);
        ir["policy"]["max_spans"] = json!(max_spans);
        let body = serde_json::to_vec(&ir).expect("bytes");
        let api_tier = a.tier(&body)["tier"].as_str().unwrap_or("").to_string();
        let route = fixtures::route();
        let direct = match graft_ir::load(&body) {
            Ok(g) => graft_ir::tier(&g, &graft_ir::TierContext { schema: &route.schema, amendments: &r.ctl.config().approvers.amendment_registry() }).as_str().to_string(),
            Err(_) => "REFUSE".into(),
        };
        prop_assert_eq!(api_tier, direct);
    }
}

#[test]
fn d1_tokens_are_bound_and_rate_limited() {
    let mut r = Rig::demo();
    let mut a = api();
    let body = json!({"graft_id": CATALOG_GRAFT_ID});
    let req = |ip: &str| bearer(HttpRequest::new("POST", "/api/v1/d1/status", ip).with_json(&body), AGENT_TOKEN);
    assert_eq!(call(&mut a, &mut r, &req("10.1.1.2")).0, 401, "wrong source IP");
    assert_eq!(call(&mut a, &mut r, &HttpRequest::new("POST", "/api/v1/d1/status", "10.1.1.1").with_json(&body)).0, 401, "no token");
    assert_eq!(call(&mut a, &mut r, &bearer(HttpRequest::new("POST", "/api/v1/d1/status", "10.1.1.1").with_json(&body), "guess")).0, 401);
    assert_eq!(call(&mut a, &mut r, &req("10.1.1.1")).0, 404, "authenticated; the graft does not exist yet");
    // Client-certificate binding.
    let mut c = bearer(HttpRequest::new("POST", "/api/v1/d1/status", "10.2.2.2").with_json(&body), CERT_TOKEN);
    assert_eq!(call(&mut a, &mut r, &c).0, 401);
    c.client_cert_sha256 = Some(fixtures::hex_of('c'));
    assert_eq!(call(&mut a, &mut r, &c).0, 404);
    // 60 per minute per token.
    let n = (0..70).filter(|_| call(&mut a, &mut r, &req("10.1.1.1")).0 == 429).count();
    assert_eq!(n, 70 - 59);
}

#[test]
fn the_agent_tools_verify_and_activate_observe() {
    let mut r = Rig::demo();
    let mut a = api();
    let at = |p: &str, b: Value| bearer(HttpRequest::new("POST", p, "10.1.1.1").with_json(&b), AGENT_TOKEN);
    // No incident yet.
    assert_eq!(call(&mut a, &mut r, &at("/api/v1/d1/ir_suggest", json!({}))).0, 404);
    // Unknown body fields are refused.
    assert_eq!(call(&mut a, &mut r, &at("/api/v1/d1/verify", json!({"ir": {}, "approve": true}))).0, 400);
    // A catalog IR is served from the cache and labeled Recorded.
    let (s, v) = call(&mut a, &mut r, &at("/api/v1/d1/verify", json!({"ir": fixtures::normalize_ir(CATALOG_GRAFT_ID, &["/limit"])})));
    assert_eq!((s, v["label"].as_str(), v["tier"].as_str()), (200, Some("Recorded"), Some("NORMALIZE")), "{v}");
    // Anything else needs the verifier, which this host does not have.
    let (s, v) = call(&mut a, &mut r, &at("/api/v1/d1/verify", json!({"ir": fixtures::normalize_ir("graft-20261203-123", &["/count"])})));
    assert_eq!((s, v["error"].as_str()), (503, Some("VERIFIER_UNAVAILABLE")));
    let (s, v) = call(&mut a, &mut r, &at("/api/v1/d1/activate_observe", json!({"graft_id": CATALOG_GRAFT_ID})));
    assert_eq!(s, 202, "{v}");
    r.run(200, 10);
    let (_, v) = call(&mut a, &mut r, &at("/api/v1/d1/status", json!({"graft_id": CATALOG_GRAFT_ID})));
    assert_eq!(v["state"], "observing");
    // Status binds the graft to its IR and carries the dry-run counts and the ledger tail (§10.6).
    let ir = graft_ir::from_value(&fixtures::normalize_ir(CATALOG_GRAFT_ID, &["/limit"])).expect("ir");
    assert_eq!(v["semantic_ir_sha256"], json!(graft_ir::semantic_ir_sha256(&ir).expect("sha")));
    r.traffic(3, 10, 3, 0, 0);
    let (_, v) = call(&mut a, &mut r, &at("/api/v1/d1/status", json!({"graft_id": CATALOG_GRAFT_ID})));
    assert!(v["dry_run"]["requests_seen"].as_u64().unwrap_or(0) > 0, "{v}");
    assert_eq!(v["dry_run"]["vetoes"], 0);
    let tail: Vec<&str> = v["ledger_tail"].as_array().expect("tail").iter().filter_map(|e| e["transition"].as_str()).collect();
    assert_eq!(tail.first().copied(), Some("CERTIFY"), "{tail:?}");
    assert!(tail.contains(&"OBSERVE_START"), "{tail:?}");
    assert!(v["ledger_tail"].as_array().is_some_and(|t| t.len() <= 5 && t.iter().all(|e| e["hash"].as_str().is_some_and(|h| h.len() == 64))));
    // The public view does not carry the D1 extras.
    let (_, pv) = call(&mut a, &mut r, &HttpRequest::new("GET", &format!("/api/v1/grafts/{CATALOG_GRAFT_ID}"), "8.8.8.8"));
    assert!(pv.get("ledger_tail").is_none() && pv.get("dry_run").is_none());
    // The agent cannot approve its own graft's A2 or reach any key: the D1 endpoints have no such op.
    assert!(!ENDPOINTS.iter().any(|(_, p)| p.contains("d1/approve") || p.contains("sign")));
}

#[test]
fn sse_streams_schema_valid_events_and_separates_rooms() {
    let mut r = Rig::demo();
    let mut a = api();
    let (_, room) = call(&mut a, &mut r, &HttpRequest::new("POST", "/api/v1/sandbox/rooms", "5.5.5.5"));
    let token = room["room_token"].as_str().expect("token").to_string();
    call(&mut a, &mut r, &bearer(HttpRequest::new("POST", "/api/v1/sandbox/room-1/break", "5.5.5.5"), &token));
    r.run(6_000, 100);
    let now = r.now;
    let with_room = a.handle(&bearer(HttpRequest::new("GET", "/api/v1/events", "5.5.5.5"), &token), &mut Wire { rig: &mut r }, now);
    assert_eq!(with_room.content_type, "text/event-stream");
    let text = String::from_utf8(with_room.body.clone()).expect("utf8");
    let v = validator("sse-event.json", None);
    let mut n = 0;
    for frame in text.split("\n\n").filter(|f| !f.is_empty()) {
        let data = frame.lines().find_map(|l| l.strip_prefix("data: ")).expect("data line");
        let e: Value = serde_json::from_str(data).expect("json");
        assert!(v.is_valid(&e), "{:?}: {e}", errors(&v, &e));
        assert!(frame.starts_with(&format!("id: {}\n", e["seq"])));
        n += 1;
    }
    assert!(n >= 5, "{n} events");
    // A public reader does not see room events.
    let public = a.handle(&HttpRequest::new("GET", "/api/v1/events", "8.8.8.8"), &mut Wire { rig: &mut r }, now);
    assert!(!String::from_utf8_lossy(&public.body).contains("room-1:"));
    // Last-Event-ID resumes after that event.
    let (last, _) = with_room.sse.clone().expect("sse");
    let again = a.handle(&bearer(HttpRequest::new("GET", "/api/v1/events", "5.5.5.5"), &token).with_header("last-event-id", &last.expect("seq").to_string()), &mut Wire { rig: &mut r }, now);
    assert!(again.body.is_empty());
}

// ---------------------------------------------------------------- the RPC and the domains

#[test]
fn the_rpc_schema_is_closed_versioned_and_capped() {
    let ok = json!({"v": RPC_VERSION, "caller": {"kind": "room", "id": "room-1:abcd"}, "op": {"op": "room_probe", "room_session": "room-1:abcd"}});
    assert!(decode_request(&serde_json::to_vec(&ok).expect("b")).is_ok());
    let mut extra = ok.clone();
    extra["op"]["force"] = json!(true);
    assert!(decode_request(&serde_json::to_vec(&extra).expect("b")).is_err(), "unknown op field");
    let mut extra = ok.clone();
    extra["sudo"] = json!(true);
    assert!(decode_request(&serde_json::to_vec(&extra).expect("b")).is_err(), "unknown top-level field");
    let mut caller = ok.clone();
    caller["caller"]["kind"] = json!("root");
    assert!(decode_request(&serde_json::to_vec(&caller).expect("b")).is_err());
    let mut v2 = ok.clone();
    v2["v"] = json!(2);
    assert!(decode_request(&serde_json::to_vec(&v2).expect("b")).is_err());
    let unknown_op = json!({"v": 1, "caller": {"kind": "room", "id": "r"}, "op": {"op": "push_ecds"}});
    assert!(decode_request(&serde_json::to_vec(&unknown_op).expect("b")).is_err());
    assert_eq!(decode_request(&vec![b' '; MAX_RPC_BYTES + 1]).expect_err("big").code, "PAYLOAD_TOO_LARGE");
}

struct Duplex {
    input: Cursor<Vec<u8>>,
    output: Vec<u8>,
}

impl Read for Duplex {
    fn read(&mut self, b: &mut [u8]) -> std::io::Result<usize> {
        self.input.read(b)
    }
}

impl Write for Duplex {
    fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
        self.output.extend_from_slice(b);
        Ok(b.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

#[test]
fn serve_stream_answers_one_line_per_request() {
    let mut r = Rig::demo();
    let req = RpcRequest { v: RPC_VERSION, caller: Identity::new(IdentityKind::Controller, "wg-api:public"), op: Op::ListGrafts };
    let mut input = encode(&req).expect("encode");
    input.extend_from_slice(b"{\"v\":1}\n");
    input.extend_from_slice(&encode(&req).expect("encode"));
    let mut d = Duplex { input: Cursor::new(input), output: Vec::new() };
    let now = r.now;
    serve_stream(&mut d, &mut |q| r.ctl.handle(q, &mut r.sim, None, now)).expect("serve");
    let lines: Vec<RpcResponse> = d.output.split(|b| *b == b'\n').filter(|l| !l.is_empty()).map(|l| serde_json::from_slice(l).expect("response")).collect();
    assert_eq!(lines.iter().map(|l| l.status).collect::<Vec<_>>(), vec![200, 400, 200]);
}

fn rust_files(dir: &std::path::Path, out: &mut Vec<std::path::PathBuf>) {
    for e in std::fs::read_dir(dir).expect("dir").flatten() {
        let p = e.path();
        if p.is_dir() {
            rust_files(&p, out);
        } else if p.extension().is_some_and(|x| x == "rs") {
            out.push(p);
        }
    }
}

#[test]
fn the_controller_has_no_internet_listener_and_wg_api_holds_no_keys() {
    let src = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut files = Vec::new();
    rust_files(&src, &mut files);
    for f in &files {
        let text = std::fs::read_to_string(f).expect("read");
        let name = f.file_name().and_then(|n| n.to_str()).unwrap_or("");
        if name != "wg-api.rs" {
            assert!(!text.contains("TcpListener"), "{} binds a TCP listener", f.display());
            assert!(!text.contains("UdpSocket"), "{} binds a UDP socket", f.display());
        }
        if name == "wg-api.rs" || name == "api.rs" || name == "http.rs" || name == "rpc.rs" {
            for needle in ["LedgerKey", "SigningKey", "from_secret_file", "ledger::", "custody::Custody"] {
                assert!(!text.contains(needle), "{} references {needle}", f.display());
            }
        }
    }
    let ctl = std::fs::read_to_string(src.join("bin").join("wg-controller.rs")).expect("bin");
    assert!(ctl.contains("UnixListener::bind"));
}

#[test]
fn http_request_and_response_round_trip() {
    let raw = b"POST /api/v1/tier?x=1 HTTP/1.1\r\nHost: a\r\nContent-Length: 2\r\nAuthorization: Bearer t\r\n\r\n{}";
    let req = read_request(&raw[..], "1.2.3.4", 1024).expect("parse");
    assert_eq!((req.method.as_str(), req.path.as_str(), req.query.as_str(), req.body.as_slice()), ("POST", "/api/v1/tier", "x=1", b"{}".as_slice()));
    assert_eq!(req.header("authorization"), Some("Bearer t"));
    assert!(read_request(&b"POST / HTTP/1.1\r\nTransfer-Encoding: chunked\r\n\r\n"[..], "ip", 1024).is_err());
    assert_eq!(read_request(&b"POST / HTTP/1.1\r\nContent-Length: 5000\r\n\r\n"[..], "ip", 1024).expect_err("big").status, 413);
    let mut out = Vec::new();
    write_response(&mut out, &wg_controller::api::HttpResponse::json(403, &json!({"error": "TIER_MISMATCH"}))).expect("write");
    let parsed = parse_response(&out).expect("parse");
    assert_eq!(parsed.status, 403);
    assert_eq!(serde_json::from_slice::<Value>(&parsed.body).expect("json")["error"], "TIER_MISMATCH");
    let chunked = parse_response(b"HTTP/1.1 200 OK\r\ntransfer-encoding: chunked\r\n\r\n3\r\nabc\r\n2\r\nde\r\n0\r\n\r\n").expect("chunked");
    assert_eq!(chunked.body, b"abcde");
}

#[test]
fn the_container_files_keep_the_domains_apart() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../deploy/controller");
    let compose = std::fs::read_to_string(dir.join("compose.controller.yml")).expect("compose");
    let (ctl, api) = compose.split_once("  wg-api:").expect("two services");
    let api = api.split("\nsecrets:").next().unwrap_or("");
    for needle in ["user: \"10020:10020\"", "read_only: true", "cap_drop: [ALL]", "memswap_limit: 1g", "mem_limit: 1g", "core: 0", "/run/secrets/wg_ledger_key", "mode: 0400", "environment: {}"] {
        assert!(ctl.contains(needle), "wg-controller lacks {needle}");
    }
    assert!(!ctl.contains("ports:"), "the controller publishes no ports");
    assert!(api.contains("user: \"10030:10030\"") && !api.contains("secrets:"), "wg-api mounts no secret");
    let docker = std::fs::read_to_string(dir.join("Dockerfile")).expect("Dockerfile");
    assert!(docker.contains("USER wgctl") && docker.contains("USER wgapi") && docker.contains("--locked"));
    assert!(!docker.lines().any(|l| l.trim_start().starts_with("ENV") || l.trim_start().starts_with("ARG")), "no build-time secrets");
}
