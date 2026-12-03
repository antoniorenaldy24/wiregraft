//! The real HTTP backend (ureq) against wg-api's HTTP code on a loopback listener.

mod common;

use std::io::Write;
use std::net::{TcpListener, TcpStream};
use std::thread;
use std::time::Duration;

use common::*;
use serde_json::json;
use wg_controller::api::{Api, MAX_BODY};
use wg_controller::fixtures::{self, AUDIENCE, CATALOG_GRAFT_ID, T0_MS};
use wg_controller::http::{read_request, write_response};
use wg_controller::profile::ProfileName;
use wg_mcp::{HttpBackend, Server};

/// Serve wg-api on 127.0.0.1 until a `GET /healthz` arrives. Returns the port.
fn serve() -> (u16, thread::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let h = thread::spawn(move || {
        let (mut ctl, mut sim) = fixtures::sandbox(ProfileName::Demo, AUDIENCE).unwrap();
        let mut api = Api::new(api_config());
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { continue };
            let peer = stream.peer_addr().map(|a| a.ip().to_string()).unwrap_or_default();
            let req = match read_request(&mut stream, &peer, MAX_BODY) {
                Ok(r) => r,
                Err(_) => continue,
            };
            let stop = req.path == "/healthz";
            let resp = api.handle(&req, &mut Direct { ctl: &mut ctl, sim: &mut sim, now: T0_MS }, T0_MS);
            let _ = write_response(&mut stream, &resp);
            if stop {
                break;
            }
        }
    });
    (port, h)
}

#[test]
fn the_tools_over_real_http() {
    let (port, h) = serve();
    let ws = Ws::new(true);
    let url = format!("http://127.0.0.1:{port}");
    let backend = HttpBackend::new(&url, Some(TOKEN.into()), Duration::from_secs(10)).unwrap();
    let mut s = Server::new(backend, ws.layout());
    let (err, v) = tool(&mut s, "graft_status", json!({"graft_id": CATALOG_GRAFT_ID}));
    assert!(err && v["http_status"] == 404, "authenticated, not registered yet: {v}");
    let catalog = ws.put("grafts/ir/catalog.json", &fixtures::normalize_ir(CATALOG_GRAFT_ID, &["/limit"]));
    let (err, v) = tool(&mut s, "graft_verify", json!({"ir_path": catalog}));
    assert!(!err && v["label"] == "Recorded", "{v}");
    let (err, v) = tool(&mut s, "graft_activate_observe", json!({"ir_path": catalog}));
    assert!(!err, "{v}");
    let (err, v) = tool(&mut s, "graft_status", json!({"graft_id": CATALOG_GRAFT_ID}));
    assert!(!err && v["semantic_ir_sha256"].is_string(), "{v}");
    // A wrong token: 401 from wg-api.
    let mut bad = Server::new(HttpBackend::new(&url, Some("guess".into()), Duration::from_secs(10)).unwrap(), ws.layout());
    let (err, v) = tool(&mut bad, "graft_status", json!({"graft_id": CATALOG_GRAFT_ID}));
    assert!(err && v["http_status"] == 401, "{v}");
    // Stop the server.
    let mut c = TcpStream::connect(("127.0.0.1", port)).unwrap();
    c.write_all(b"GET /healthz HTTP/1.1\r\nhost: x\r\ncontent-length: 0\r\n\r\n").unwrap();
    drop(c);
    h.join().unwrap();
}

#[test]
fn an_unreachable_wg_api_is_a_tool_error() {
    // Bind and drop to get a port nothing listens on.
    let port = TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    let ws = Ws::new(true);
    let backend = HttpBackend::new(&format!("http://127.0.0.1:{port}"), Some(TOKEN.into()), Duration::from_millis(500)).unwrap();
    let mut s = Server::new(backend, ws.layout());
    let (err, v) = tool(&mut s, "graft_status", json!({"graft_id": CATALOG_GRAFT_ID}));
    assert!(err && v["error"] == "WG_API_UNREACHABLE", "{v}");
    assert!(!v.to_string().contains(TOKEN), "the token never appears in output");
}
