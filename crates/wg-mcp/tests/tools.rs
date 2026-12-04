//! The five tools against wg-api + wg-controller in process (REQ-K-02, design §10.6).

mod common;

use common::*;
use serde_json::{json, Value};
use wg_controller::fixtures::{self, CATALOG_GRAFT_ID};
use wg_mcp::backend::ALLOWED_PATHS;
use wg_mcp::{Server, TOOL_NAMES};

fn server(ws: &Ws) -> Server<InProcess> {
    Server::new(InProcess::new(), ws.layout())
}

#[test]
fn initialize_and_list_exactly_five_tools() {
    let ws = Ws::new(true);
    let mut s = server(&ws);
    let r = rpc(&mut s, 1, "initialize", json!({"protocolVersion": "2025-03-26", "capabilities": {}, "clientInfo": {"name": "kiro", "version": "x"}}));
    assert_eq!(r["result"]["protocolVersion"], "2025-03-26");
    assert_eq!(r["result"]["serverInfo"]["name"], "wiregraft");
    assert_eq!(r["result"]["capabilities"]["tools"]["listChanged"], false);
    let r = rpc(&mut s, 2, "initialize", json!({"protocolVersion": "1999-01-01"}));
    assert_eq!(r["result"]["protocolVersion"], "2025-06-18", "an unknown revision gets the latest we speak");
    assert!(s.handle(&json!({"jsonrpc": "2.0", "method": "notifications/initialized"})).is_none());
    let r = rpc(&mut s, 3, "tools/list", json!({}));
    let names: Vec<&str> = r["result"]["tools"].as_array().unwrap().iter().map(|t| t["name"].as_str().unwrap()).collect();
    assert_eq!(names, TOOL_NAMES.to_vec());
    assert_eq!(names, vec!["ir_suggest", "ir_validate", "graft_verify", "graft_activate_observe", "graft_status"]);
    assert_eq!(rpc(&mut s, 4, "ping", Value::Null)["result"], json!({}));
}

#[test]
fn json_rpc_errors() {
    let ws = Ws::new(true);
    let mut s = server(&ws);
    assert_eq!(s.handle_line(b"{not json").unwrap()["error"]["code"], -32700);
    assert_eq!(s.handle_line(b"[]").unwrap()["error"]["code"], -32600, "no batches");
    assert_eq!(s.handle_line(br#"{"jsonrpc":"1.0","id":1,"method":"ping"}"#).unwrap()["error"]["code"], -32600);
    assert_eq!(s.handle_line(br#"{"jsonrpc":"2.0","id":null,"method":"ping"}"#).unwrap()["error"]["code"], -32600);
    assert_eq!(s.handle_line(br#"{"jsonrpc":"2.0","id":1,"method":"resources/list"}"#).unwrap()["error"]["code"], -32601);
    assert!(s.handle_line(br#"{"jsonrpc":"2.0","id":1,"result":{}}"#).is_none(), "responses are ignored");
    for (name, args) in [
        ("graft_enforce", json!({})),
        ("approve", json!({})),
        ("graft_status", json!({})),
        ("graft_status", json!({"graft_id": "graft-1"})),
        ("graft_status", json!({"graft_id": "graft-20261203-001", "x": 1})),
        ("ir_validate", json!({})),
        ("ir_validate", json!({"ir_path": "a", "ir": {}})),
        ("ir_validate", json!({"ir": "text"})),
        ("graft_activate_observe", json!({"graft_id": CATALOG_GRAFT_ID})),
        ("graft_activate_observe", json!({"ir_path": "grafts/ir/x.json", "expected_tier": "REFUSE"})),
        ("ir_suggest", json!({"route_id": "a b"})),
    ] {
        let r = rpc(&mut s, 9, "tools/call", json!({"name": name, "arguments": args}));
        assert_eq!(r["error"]["code"], -32602, "{name} {args}: {r}");
    }
    assert!(s.backend().calls.is_empty(), "argument errors never reach wg-api");
    assert_eq!(s.handle_line(&vec![b' '; wg_mcp::MAX_MESSAGE_BYTES + 1]).unwrap()["error"]["code"], -32600);
}

#[test]
fn the_incident_flow_end_to_end() {
    let ws = Ws::new(true);
    let mut s = server(&ws);
    // No incident yet.
    let (err, v) = tool(&mut s, "ir_suggest", json!({}));
    assert!(err, "{v}");
    assert_eq!(v["http_status"], 404);
    s.backend_mut().incident();
    let (err, v) = tool(&mut s, "ir_suggest", json!({"route_id": "items_post"}));
    assert!(!err, "{v}");
    assert_eq!((v["tier"].as_str(), v["local_tier"].as_str()), (Some("NORMALIZE"), Some("NORMALIZE")));
    assert_eq!(v["ir"]["transforms"][0]["json_pointer"], "/limit");
    let path = v["suggested_ir_path"].as_str().unwrap().to_string();
    assert!(path.starts_with("grafts/ir/graft-") && path.ends_with(".json"));
    // The agent writes the IR unchanged (fs_write is allowed there).
    ws.put(&path, &v["ir"]);
    let (err, val) = tool(&mut s, "ir_validate", json!({"ir_path": path}));
    assert!(!err);
    assert_eq!((val["valid"].as_bool(), val["tier"].as_str()), (Some(true), Some("NORMALIZE")));
    assert_eq!(val["schema"]["source"], "openapi/sandbox-items.json");
    // Certification: the catalog IR is served from the cache (Recorded); anything else needs the
    // verifier, which this host does not have.
    let suggested_sha = val["semantic_ir_sha256"].as_str().unwrap().to_string();
    let catalog = ws.put("grafts/ir/catalog.json", &fixtures::normalize_ir(CATALOG_GRAFT_ID, &["/limit"]));
    let (_, cat) = tool(&mut s, "ir_validate", json!({"ir_path": catalog}));
    let catalog_sha = cat["semantic_ir_sha256"].as_str().unwrap().to_string();
    let (err, v) = tool(&mut s, "graft_verify", json!({"ir_path": path}));
    if suggested_sha == catalog_sha {
        assert!(!err && v["label"] == "Recorded", "{v}");
    } else {
        assert!(err && v["error"] == "VERIFIER_UNAVAILABLE" && v["http_status"] == 503, "{v}");
    }
    let (err, v) = tool(&mut s, "graft_verify", json!({"ir_path": catalog}));
    assert!(!err, "{v}");
    assert_eq!((v["graft_id"].as_str(), v["label"].as_str(), v["tier"].as_str()), (Some(CATALOG_GRAFT_ID), Some("Recorded"), Some("NORMALIZE")));
    // Binding: an IR file that is not the certified one cannot activate that graft.
    if suggested_sha != catalog_sha {
        let (err, v) = tool(&mut s, "graft_activate_observe", json!({"ir_path": path, "graft_id": CATALOG_GRAFT_ID}));
        assert!(err && v["error"] == "IR_MISMATCH", "{v}");
    }
    let (err, v) = tool(&mut s, "graft_activate_observe", json!({"ir_path": catalog, "expected_tier": "BLOCK"}));
    assert!(err && v["error"] == "TIER_MISMATCH", "{v}");
    let before = s.backend().calls.len();
    let (err, v) = tool(&mut s, "graft_activate_observe", json!({"ir_path": catalog, "expected_tier": "NORMALIZE"}));
    assert!(!err, "{v}");
    assert_eq!((v["requested"].as_str(), v["wg_api"]["mode"].as_str()), (Some("OBSERVE"), Some("OBSERVE")), "{v}");
    assert_eq!(&s.backend().calls[before..], ["/api/v1/d1/status", "/api/v1/d1/activate_observe"]);
    s.backend_mut().run(200, 10);
    let (err, st) = tool(&mut s, "graft_status", json!({"graft_id": CATALOG_GRAFT_ID}));
    assert!(!err, "{st}");
    assert_eq!((st["state"].as_str(), st["mode"].as_str()), (Some("observing"), Some("OBSERVE")));
    assert_eq!(st["semantic_ir_sha256"].as_str(), Some(catalog_sha.as_str()));
    assert!(st["ledger_tail"].as_array().is_some_and(|t| !t.is_empty()));
    // Nothing outside the five wg-api paths was ever called.
    assert!(s.backend().calls.iter().all(|p| ALLOWED_PATHS.contains(&p.as_str())));
    assert!(!s.backend().calls.iter().any(|p| p.contains("approv") || p.contains("enforce")));
}

#[test]
fn refuse_is_never_sent_to_wg_api() {
    let ws = Ws::new(true);
    let mut s = server(&ws);
    let p = ws.put("grafts/ir/refuse.json", &fixtures::normalize_ir("graft-20261203-009", &["/name"]));
    let (err, v) = tool(&mut s, "ir_validate", json!({"ir_path": p}));
    assert!(!err);
    assert_eq!(v["tier"], "REFUSE");
    assert!(v["reason"].is_string());
    let (err, v) = tool(&mut s, "graft_activate_observe", json!({"ir_path": p}));
    assert!(err && v["error"] == "TIER_C_NOT_ACTIVATABLE", "{v}");
    let clamp: Value = serde_json::from_slice(&std::fs::read(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../ops/.kiro/specs/grafts/refuse-clamp.json")).unwrap()).unwrap();
    let c = ws.put(".kiro/specs/grafts/refuse-clamp.json", &clamp);
    let (err, v) = tool(&mut s, "graft_activate_observe", json!({"ir_path": c}));
    assert!(err && v["error"] == "TIER_C_NOT_ACTIVATABLE", "{v}");
    let (err, v) = tool(&mut s, "graft_verify", json!({"ir_path": c}));
    assert!(err && v["error"] == "IR_SCHEMA", "{v}");
    assert!(s.backend().calls.is_empty(), "{:?}", s.backend().calls);
}

#[test]
fn the_shipped_demo_ir_is_normalize_against_the_shipped_spec() {
    let ws = Ws::new(true);
    let mut s = server(&ws);
    let repo = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    // The shipped spec file and the bytes the workspace helper writes are the same document.
    assert_eq!(std::fs::read(repo.join("ops/openapi/sandbox-items.json")).unwrap(), wg_verifier::fixtures::openapi_bytes());
    let demo: Value = serde_json::from_slice(&std::fs::read(repo.join("ops/.kiro/specs/grafts/demo-normalize.json")).unwrap()).unwrap();
    let p = ws.put(".kiro/specs/grafts/demo-normalize.json", &demo);
    let (err, v) = tool(&mut s, "ir_validate", json!({"ir_path": p}));
    assert!(!err, "{v}");
    assert_eq!(v["tier"], "NORMALIZE", "{v}");
}

#[test]
fn ir_paths_are_confined_like_the_hook_gate() {
    let ws = Ws::new(true);
    let mut s = server(&ws);
    std::fs::write(ws.root.join("policy/secret.json"), b"{}").unwrap();
    for p in ["../policy/secret.json", "openapi/sandbox-items.json", ".kiro/steering/incident.md", "grafts/ir/../../../policy/secret.json"] {
        let (err, v) = tool(&mut s, "ir_validate", json!({"ir_path": p}));
        assert!(err && v["error"] == "PATH_OUTSIDE_ALLOWED", "{p}: {v}");
        let (err, _) = tool(&mut s, "graft_activate_observe", json!({"ir_path": p}));
        assert!(err);
    }
    assert!(s.backend().calls.is_empty());
}

#[test]
fn without_a_local_spec_the_gate_tier_is_refuse_and_wg_api_tier_is_shown() {
    let ws = Ws::new(false);
    let mut s = server(&ws);
    let p = ws.put("grafts/ir/n.json", &fixtures::normalize_ir(CATALOG_GRAFT_ID, &["/limit"]));
    let (err, v) = tool(&mut s, "ir_validate", json!({"ir_path": p}));
    assert!(!err);
    assert_eq!(v["tier"], "REFUSE", "the local (gate) answer fails closed");
    assert_eq!(v["wg_api_tier"]["tier"], "NORMALIZE", "{v}");
    assert_eq!(s.backend().calls, vec!["/api/v1/tier"]);
    let (err, v) = tool(&mut s, "graft_activate_observe", json!({"ir_path": p}));
    assert!(err && v["error"] == "TIER_C_NOT_ACTIVATABLE");
}

#[test]
fn a_wrong_token_is_refused_by_wg_api() {
    let ws = Ws::new(true);
    let mut s = server(&ws);
    s.backend_mut().token = "guess".into();
    let (err, v) = tool(&mut s, "graft_status", json!({"graft_id": CATALOG_GRAFT_ID}));
    assert!(err && v["http_status"] == 401, "{v}");
    // Inline IR validation works without wg-api.
    let (err, v) = tool(&mut s, "ir_validate", json!({"ir": fixtures::block_a1_ir("graft-20261203-002", "invalid_utf8")}));
    assert!(!err && v["tier"] == "BLOCK", "{v}");
}

#[test]
fn the_steering_and_the_skill_name_exactly_these_tools() {
    let repo = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    for f in ["ops/.kiro/steering/incident.md", "powers/wiregraft/skills/graft-incident/SKILL.md"] {
        let text = std::fs::read_to_string(repo.join(f)).unwrap();
        for t in TOOL_NAMES {
            assert!(text.contains(t), "{f} does not mention {t}");
        }
    }
}
