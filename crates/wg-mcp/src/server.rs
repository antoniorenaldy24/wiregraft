//! MCP over stdio: newline-delimited JSON-RPC 2.0 (`initialize`, `ping`, `tools/list`, `tools/call`).

use serde_json::{json, Value};
use wg_gate::Layout;

use crate::backend::Backend;
use crate::tools::{self, Ctx};

/// Protocol revisions this server speaks; the first is preferred.
pub const PROTOCOL_VERSIONS: [&str; 3] = ["2025-06-18", "2025-03-26", "2024-11-05"];

/// One message (one line) may be at most this long.
pub const MAX_MESSAGE_BYTES: usize = 1 << 20;

pub const PARSE_ERROR: i64 = -32700;
pub const INVALID_REQUEST: i64 = -32600;
pub const METHOD_NOT_FOUND: i64 = -32601;
pub const INVALID_PARAMS: i64 = -32602;

pub const INSTRUCTIONS: &str = "WireGraft incident tools. Inputs are typed incident features; ir_suggest returns a candidate IR whose tier is computed by tier(), a pure function, never by a model. Report the tier verbatim. graft_activate_observe requests an observe-only dry run and is refused for REFUSE. There is no tool to enforce, approve, sign or revoke.";

pub struct Server<B: Backend> {
    backend: B,
    layout: Option<Layout>,
    layout_error: Option<String>,
    protocol: Option<&'static str>,
}

fn error(id: Value, code: i64, message: &str) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "error": {"code": code, "message": message}})
}

fn result(id: Value, r: Value) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "result": r})
}

impl<B: Backend> Server<B> {
    pub fn new(backend: B, layout: Result<Layout, String>) -> Server<B> {
        let (layout, layout_error) = match layout {
            Ok(l) => (Some(l), None),
            Err(e) => (None, Some(e)),
        };
        Server { backend, layout, layout_error, protocol: None }
    }

    pub fn backend(&self) -> &B {
        &self.backend
    }

    pub fn backend_mut(&mut self) -> &mut B {
        &mut self.backend
    }

    /// The negotiated protocol revision, after `initialize`.
    pub fn protocol(&self) -> Option<&'static str> {
        self.protocol
    }

    /// The answer to a message longer than `MAX_MESSAGE_BYTES` (it is never parsed).
    pub fn oversized() -> Value {
        error(Value::Null, INVALID_REQUEST, "message over 1 MiB")
    }

    /// Handle one line. Returns the response to write, or `None` for notifications and responses.
    pub fn handle_line(&mut self, line: &[u8]) -> Option<Value> {
        if line.len() > MAX_MESSAGE_BYTES {
            return Some(Self::oversized());
        }
        let msg: Value = match serde_json::from_slice(line) {
            Ok(v) => v,
            Err(_) => return Some(error(Value::Null, PARSE_ERROR, "parse error")),
        };
        self.handle(&msg)
    }

    pub fn handle(&mut self, msg: &Value) -> Option<Value> {
        let Some(obj) = msg.as_object() else {
            let why = if msg.is_array() { "batches are not supported" } else { "a message must be a JSON object" };
            return Some(error(Value::Null, INVALID_REQUEST, why));
        };
        if obj.get("jsonrpc").and_then(Value::as_str) != Some("2.0") {
            return Some(error(obj.get("id").cloned().filter(valid_id).unwrap_or(Value::Null), INVALID_REQUEST, "jsonrpc must be \"2.0\""));
        }
        let Some(method) = obj.get("method") else {
            // A response to something we never send (we make no requests): ignore it.
            return None;
        };
        let Some(method) = method.as_str() else {
            return Some(error(Value::Null, INVALID_REQUEST, "method must be a string"));
        };
        let params = obj.get("params").cloned().unwrap_or(Value::Null);
        let Some(id) = obj.get("id").cloned() else {
            // Notifications (`notifications/initialized`, `notifications/cancelled`, ...) get no answer.
            return None;
        };
        if !valid_id(&id) {
            return Some(error(Value::Null, INVALID_REQUEST, "id must be a string or an integer"));
        }
        if !params.is_null() && !params.is_object() {
            return Some(error(id, INVALID_PARAMS, "params must be an object"));
        }
        Some(match method {
            "initialize" => {
                let asked = params.get("protocolVersion").and_then(Value::as_str);
                let v = PROTOCOL_VERSIONS.iter().copied().find(|p| Some(*p) == asked).unwrap_or(PROTOCOL_VERSIONS[0]);
                self.protocol = Some(v);
                result(
                    id,
                    json!({
                        "protocolVersion": v,
                        "capabilities": {"tools": {"listChanged": false}},
                        "serverInfo": {"name": "wiregraft", "title": "WireGraft", "version": env!("CARGO_PKG_VERSION")},
                        "instructions": INSTRUCTIONS,
                    }),
                )
            }
            "ping" => result(id, json!({})),
            "tools/list" => result(id, json!({"tools": tools::definitions()})),
            "tools/call" => {
                let Some(name) = params.get("name").and_then(Value::as_str) else {
                    return Some(error(id, INVALID_PARAMS, "tools/call needs a tool name"));
                };
                let args = params.get("arguments").cloned().unwrap_or(Value::Null);
                let mut ctx = Ctx { backend: &mut self.backend, layout: self.layout.as_ref(), layout_error: self.layout_error.as_deref() };
                match tools::call(name, &args, &mut ctx) {
                    Ok(outcome) => result(id, outcome.to_result()),
                    Err(e) => error(id, INVALID_PARAMS, &e.0),
                }
            }
            _ => error(id, METHOD_NOT_FOUND, "method not found"),
        })
    }
}

fn valid_id(id: &Value) -> bool {
    id.is_string() || id.is_i64() || id.is_u64()
}
