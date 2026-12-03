#![allow(dead_code)]
//! Shared rig: a throwaway ops workspace, wg-api + wg-controller in process, and JSON-RPC helpers.

use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};

use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use serde_json::{json, Value};
use wg_controller::api::{Api, ApiConfig, Binding, D1Token, HttpRequest};
use wg_controller::canon::sha256_hex;
use wg_controller::controller::Controller;
use wg_controller::fixtures::{self, AUDIENCE, T0_MS};
use wg_controller::profile::ProfileName;
use wg_controller::rpc::{Rpc, RpcRequest, RpcResponse};
use wg_controller::sim::SimEnvoy;
use wg_gate::Layout;
use wg_mcp::backend::{ApiReply, Backend};
use wg_mcp::Server;

pub const TOKEN: &str = "d1-token-for-wg-mcp-tests";
pub const AGENT_IP: &str = "127.0.0.1";

static SEQ: AtomicU32 = AtomicU32::new(0);

pub struct Ws {
    pub root: PathBuf,
}

impl Ws {
    pub fn new(with_spec: bool) -> Ws {
        let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.subsec_nanos()).unwrap_or(0);
        let root = std::env::temp_dir().join(format!("wg-mcp-{}-{}-{nanos}", std::process::id(), SEQ.fetch_add(1, Ordering::SeqCst)));
        let ops = root.join("ops");
        for d in [".kiro/steering", ".kiro/specs/grafts", "grafts/ir", "openapi"] {
            std::fs::create_dir_all(ops.join(d)).unwrap();
        }
        std::fs::create_dir_all(root.join("policy")).unwrap();
        std::fs::write(ops.join(".kiro/steering/incident.md"), "---\ninclusion: always\n---\n").unwrap();
        if with_spec {
            std::fs::write(ops.join("openapi/sandbox-items.json"), wg_verifier::fixtures::openapi_bytes()).unwrap();
        }
        std::fs::write(root.join("policy/approvers.toml"), wg_controller::policyfile::DEFAULT_APPROVERS).unwrap();
        Ws { root }
    }

    pub fn ops(&self) -> PathBuf {
        self.root.join("ops")
    }

    pub fn layout(&self) -> Result<Layout, String> {
        let ops = self.ops();
        Layout::resolve(Some(&ops), None, ops.to_str(), &ops).map_err(|b| b.detail)
    }

    pub fn put(&self, rel: &str, v: &Value) -> String {
        std::fs::write(self.ops().join(rel), serde_json::to_vec_pretty(v).unwrap()).unwrap();
        rel.to_string()
    }
}

impl Drop for Ws {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

pub fn api_config() -> ApiConfig {
    ApiConfig {
        d1_tokens: vec![D1Token { token_id: "agent-1".into(), token_sha256: sha256_hex(TOKEN.as_bytes()), binding: Binding::SourceIp(AGENT_IP.into()) }],
        routes: vec![fixtures::route()],
        ..ApiConfig::default()
    }
}

/// The controller as wg-api reaches it (no verifier connection on this host).
pub struct Direct<'a> {
    pub ctl: &'a mut Controller,
    pub sim: &'a mut SimEnvoy,
    pub now: u64,
}

impl Rpc for Direct<'_> {
    fn call(&mut self, req: RpcRequest) -> RpcResponse {
        self.ctl.handle(req, self.sim, None, self.now)
    }
}

/// wg-api and wg-controller in process, behind the Backend trait. Records every path called.
pub struct InProcess {
    pub api: Api,
    pub ctl: Controller,
    pub sim: SimEnvoy,
    pub now: u64,
    pub token: String,
    pub calls: Vec<String>,
}

impl InProcess {
    pub fn new() -> InProcess {
        let (ctl, sim) = fixtures::sandbox(ProfileName::Demo, AUDIENCE).unwrap();
        InProcess { api: Api::new(api_config()), ctl, sim, now: T0_MS, token: TOKEN.into(), calls: Vec::new() }
    }

    pub fn step(&mut self, ms: u64) {
        self.now += ms;
        self.sim.set_now(self.now);
        self.ctl.tick(&mut self.sim, self.now);
    }

    pub fn run(&mut self, total_ms: u64, step_ms: u64) {
        let end = self.now + total_ms;
        while self.now < end {
            self.step(step_ms.min(end - self.now));
        }
    }

    /// Feed tap records that make an incident on `/limit` (quoted integers answered with 422).
    pub fn incident(&mut self) {
        for i in 0..30u64 {
            let (status, body) = if i % 2 == 0 { (422, r#"{"name":"a","limit":"25"}"#) } else { (201, r#"{"name":"a","limit":5}"#) };
            let mut l = tap_line(&request(body), &format!("HTTP/1.1 {status} X\r\ncontent-length: 0\r\n\r\n"), "10.0.0.9");
            let now = self.now;
            self.ctl.ingest_tap(&mut l, now);
            self.step(100);
        }
        self.step(1_000);
    }
}

impl Backend for InProcess {
    fn post(&mut self, path: &str, body: &Value) -> Result<ApiReply, String> {
        self.calls.push(path.to_string());
        let mut req = HttpRequest::new("POST", path, AGENT_IP).with_json(body);
        if path.starts_with("/api/v1/d1/") {
            req = req.with_header("authorization", &format!("Bearer {}", self.token));
        }
        let now = self.now;
        let resp = self.api.handle(&req, &mut Direct { ctl: &mut self.ctl, sim: &mut self.sim, now }, now);
        Ok(ApiReply { status: resp.status, body: resp.body_json() })
    }
}

fn request(body: &str) -> String {
    format!("POST /api/v1/items HTTP/1.1\r\nhost: api\r\ncontent-type: application/json\r\ncontent-length: {}\r\n\r\n{body}", body.len())
}

fn tap_line(req: &str, resp: &str, ip: &str) -> Vec<u8> {
    serde_json::to_vec(&json!({"socket_buffered_trace": {
        "trace_id": "1",
        "connection": {"remote_address": {"socket_address": {"address": ip, "port_value": 4000}}},
        "events": [
            {"timestamp": "2026-12-03T00:00:00Z", "read": {"data": {"as_bytes": STANDARD.encode(req)}}},
            {"timestamp": "2026-12-03T00:00:00Z", "write": {"data": {"as_bytes": STANDARD.encode(resp)}}},
        ],
        "read_truncated": false, "write_truncated": false,
    }}))
    .unwrap()
}

/// Send one JSON-RPC request and return the response.
pub fn rpc<B: Backend>(s: &mut Server<B>, id: u64, method: &str, params: Value) -> Value {
    s.handle(&json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params})).expect("a response")
}

/// Call a tool; returns (isError, structuredContent).
pub fn tool<B: Backend>(s: &mut Server<B>, name: &str, args: Value) -> (bool, Value) {
    let r = rpc(s, 7, "tools/call", json!({"name": name, "arguments": args}));
    let res = &r["result"];
    assert!(res.is_object(), "not a tool result: {r}");
    // The text block carries the same JSON for clients without structuredContent.
    let text = res["content"][0]["text"].as_str().expect("text content");
    assert_eq!(serde_json::from_str::<Value>(text).expect("json text"), res["structuredContent"]);
    (res["isError"].as_bool().expect("isError"), res["structuredContent"].clone())
}
