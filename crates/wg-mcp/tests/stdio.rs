//! The `wg-mcp` binary over stdio, as Kiro starts it: one JSON-RPC message per line.

mod common;

use std::io::{BufRead, BufReader, Write};
use std::process::{Command, Stdio};

use common::*;
use serde_json::{json, Value};
use wg_controller::fixtures;

#[test]
fn the_binary_speaks_newline_delimited_json_rpc() {
    let ws = Ws::new(true);
    let p = ws.put("grafts/ir/b.json", &fixtures::block_a1_ir("graft-20261203-002", "json_syntax_error"));
    let mut child = Command::new(env!("CARGO_BIN_EXE_wg-mcp"))
        .args(["--ops-root", ws.ops().to_str().unwrap()])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    let msgs = [
        json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "t", "version": "0"}}}).to_string(),
        json!({"jsonrpc": "2.0", "method": "notifications/initialized"}).to_string(),
        json!({"jsonrpc": "2.0", "id": 2, "method": "tools/list"}).to_string(),
        json!({"jsonrpc": "2.0", "id": 3, "method": "tools/call", "params": {"name": "ir_validate", "arguments": {"ir_path": p}}}).to_string(),
        json!({"jsonrpc": "2.0", "id": "s-4", "method": "tools/call", "params": {"name": "graft_status", "arguments": {"graft_id": "graft-20261203-001"}}}).to_string(),
        "{broken".to_string(),
        String::new(),
        json!({"jsonrpc": "2.0", "id": 5, "method": "nope"}).to_string(),
    ];
    for m in &msgs {
        stdin.write_all(m.as_bytes()).unwrap();
        stdin.write_all(b"\n").unwrap();
    }
    drop(stdin);
    let out = BufReader::new(child.stdout.take().unwrap());
    let replies: Vec<Value> = out.lines().map(|l| serde_json::from_str(&l.unwrap()).unwrap()).collect();
    let status = child.wait().unwrap();
    assert!(status.success());
    // One reply per request; none for the notification and the blank line.
    assert_eq!(replies.len(), 6, "{replies:?}");
    assert_eq!(replies[0]["id"], 1);
    assert_eq!(replies[0]["result"]["protocolVersion"], "2025-06-18");
    assert_eq!(replies[1]["result"]["tools"].as_array().unwrap().len(), 5);
    assert_eq!(replies[2]["result"]["structuredContent"]["tier"], "BLOCK");
    assert_eq!(replies[2]["result"]["isError"], false);
    // No --api-url: D1 tools report it as a tool error.
    assert_eq!(replies[3]["id"], "s-4");
    assert_eq!(replies[3]["result"]["isError"], true);
    assert_eq!(replies[3]["result"]["structuredContent"]["error"], "WG_API_UNREACHABLE");
    assert_eq!(replies[4]["error"]["code"], -32700);
    assert_eq!(replies[5]["error"]["code"], -32601);
}

#[test]
fn plain_http_to_a_remote_host_is_refused_at_start() {
    let o = Command::new(env!("CARGO_BIN_EXE_wg-mcp")).args(["--api-url", "http://wg-api.example"]).stdin(Stdio::null()).output().unwrap();
    assert!(!o.status.success());
    assert!(String::from_utf8_lossy(&o.stderr).contains("https"));
}
