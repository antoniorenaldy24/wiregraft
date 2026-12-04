//! `wg-api` (D3b). HTTP behind the reverse proxy; no keys; every stateful call goes to wg-controller over
//! the fixed-schema RPC on a Unix socket.
//!
//! usage: wg-api --config wg-api.json --listen 0.0.0.0:8080 --rpc-socket /run/wg-rpc/controller.sock

#![forbid(unsafe_code)]

use std::process::ExitCode;

#[cfg_attr(not(unix), allow(dead_code))]
fn arg(args: &[String], name: &str) -> Option<String> {
    args.iter().position(|a| a == name).and_then(|i| args.get(i + 1)).cloned()
}

#[cfg(unix)]
fn now_ms() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)
}

#[cfg(unix)]
fn run(args: &[String]) -> Result<(), String> {
    use std::net::TcpListener;
    use std::os::unix::net::UnixStream;
    use std::path::Path;
    use std::sync::{Arc, Mutex};

    use wg_controller::api::{Api, HttpResponse, MAX_BODY};
    use wg_controller::http::{read_request, write_response};
    use wg_controller::rpc::StreamClient;

    let need = |n: &str| arg(args, n).ok_or_else(|| format!("missing {n}"));
    let (cfg, trusted) = wg_controller::live::load_api_config(Path::new(&need("--config")?))?;
    let api = Arc::new(Mutex::new(Api::new(cfg)));
    let sock = need("--rpc-socket")?;
    let listener = TcpListener::bind(need("--listen")?).map_err(|e| e.to_string())?;
    for stream in listener.incoming().flatten() {
        let (api, sock, trusted) = (Arc::clone(&api), sock.clone(), trusted.clone());
        std::thread::spawn(move || {
            let peer = stream.peer_addr().map(|a| a.ip().to_string()).unwrap_or_default();
            let Ok(mut out) = stream.try_clone() else { return };
            let mut rpc = StreamClient { connect: || UnixStream::connect(&sock) };
            let mut req = match read_request(&stream, &peer, MAX_BODY) {
                Ok(r) => r,
                Err(r) => {
                    let _ = write_response(&mut out, &HttpResponse::reject(&r));
                    return;
                }
            };
            // Only the reverse proxy may vouch for the client certificate and the client address.
            if trusted.contains(&peer) {
                req.client_cert_sha256 = req.header("x-client-cert-sha256").map(str::to_string);
                if let Some(ip) = req.header("x-forwarded-for").and_then(|v| v.split(',').next()).map(|s| s.trim().to_string()) {
                    req.peer_ip = ip;
                }
            }
            let resp = match api.lock() {
                Ok(mut a) => a.handle(&req, &mut rpc, now_ms()),
                Err(_) => return,
            };
            if write_response(&mut out, &resp).is_err() {
                return;
            }
            // SSE: keep the stream open and send new events every 500 ms, for at most 10 minutes.
            let Some((mut last, _)) = resp.sse.clone() else { return };
            let started = now_ms();
            while now_ms().saturating_sub(started) < 600_000 {
                std::thread::sleep(std::time::Duration::from_millis(500));
                let mut next = req.clone();
                next.headers.retain(|(k, _)| k != "last-event-id");
                if let Some(l) = last {
                    next.headers.push(("last-event-id".into(), l.to_string()));
                }
                let r = match api.lock() {
                    Ok(mut a) => a.handle(&next, &mut rpc, now_ms()),
                    Err(_) => return,
                };
                // A failed poll (e.g. CONTROLLER_UNAVAILABLE) returns a JSON error body, not SSE frames. Never
                // write it into the event stream: close the connection, and the client reconnects with Last-Event-ID.
                if r.status != 200 || r.sse.is_none() {
                    return;
                }
                if std::io::Write::write_all(&mut out, &r.body).is_err() {
                    return;
                }
                last = r.sse.and_then(|(l, _)| l).or(last);
            }
        });
    }
    Ok(())
}

#[cfg(not(unix))]
fn run(_args: &[String]) -> Result<(), String> {
    Err("wg-api reaches wg-controller over a Unix socket and runs in the Linux container".into())
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match run(&args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("{e}");
            ExitCode::from(1)
        }
    }
}
