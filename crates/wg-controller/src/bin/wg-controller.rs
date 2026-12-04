//! `wg-controller` (D3a). Listens on Unix sockets only (RPC from wg-api, tap from Envoy); talks to Envoy
//! admin over a Unix socket; no internet listener (REQ-CT-13). The ledger key is a Docker secret file.
//!
//! usage: wg-controller --config wg-controller.json --ledger-key /run/secrets/wg_ledger_key --ledger-keyid ID
//!        --ledger /var/lib/wiregraft/ledger.jsonl --rpc-socket /run/wg/controller.sock
//!        --tap-socket /run/wg/tap.sock --admin-socket /run/envoy/admin.sock --ecds-dir /etc/envoy/ecds
//!        --listener HOST:PORT --reference HOST:PORT --fixed-backend HOST:PORT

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
    use std::net::TcpStream;
    use std::os::unix::net::{UnixListener, UnixStream};
    use std::path::{Path, PathBuf};
    use std::sync::{Arc, Mutex};

    use wg_controller::controller::Controller;
    use wg_controller::ecds::FileEcds;
    use wg_controller::ledger::{Ledger, LedgerKey};
    use wg_controller::live::{load_controller_config, Connector, Duplex, LivePlane};

    let need = |n: &str| arg(args, n).ok_or_else(|| format!("missing {n}"));
    let cfg_path = PathBuf::from(need("--config")?);
    let cfg = load_controller_config(&cfg_path)?;
    let revocations_path = {
        let v: serde_json::Value = serde_json::from_slice(&std::fs::read(&cfg_path).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
        let p = PathBuf::from(v.get("revocations").and_then(|x| x.as_str()).unwrap_or("policy/revocations.toml"));
        if p.is_absolute() { p } else { cfg_path.parent().unwrap_or(Path::new(".")).join(p) }
    };
    let key = LedgerKey::from_secret_file(Path::new(&need("--ledger-key")?), &need("--ledger-keyid")?, true)?;
    let ledger = Ledger::with_file(key, Path::new(&need("--ledger")?))?;
    let routes = cfg.routes.clone();
    let slot = routes.first().map(|r| r.slot_id.clone()).unwrap_or_else(|| "slot1".into());
    let ctl = Controller::new(cfg, ledger)?;

    let admin = need("--admin-socket")?;
    let tcp = |addr: String| -> Connector { Box::new(move || TcpStream::connect(&addr).map(|s| Box::new(s) as Box<dyn Duplex>)) };
    let plane = LivePlane {
        admin: Box::new(move || UnixStream::connect(&admin).map(|s| Box::new(s) as Box<dyn Duplex>)),
        ecds: FileEcds::new(Path::new(&need("--ecds-dir")?), &slot),
        graft: tcp(need("--listener")?),
        reference: tcp(need("--reference")?),
        fixed_backend: tcp(need("--fixed-backend")?),
        host: "api.local".into(),
        response_policy: wg_verifier::policy::ResponsePolicy::parse(wg_verifier::policy::DEFAULT_RESPONSE_NORMALIZATION).map_err(|e| e.to_string())?,
        routes,
    };
    let state = Arc::new(Mutex::new((ctl, plane)));

    let rpc_path = need("--rpc-socket")?;
    let _ = std::fs::remove_file(&rpc_path);
    let rpc = UnixListener::bind(&rpc_path).map_err(|e| format!("bind {rpc_path}: {e}"))?;
    let st = Arc::clone(&state);
    std::thread::spawn(move || {
        for stream in rpc.incoming().flatten() {
            let st = Arc::clone(&st);
            std::thread::spawn(move || {
                let _ = wg_controller::rpc::serve_stream(stream, &mut |req| match st.lock() {
                    Ok(mut g) => {
                        let (ctl, plane) = &mut *g;
                        ctl.handle(req, plane, None, now_ms())
                    }
                    Err(_) => wg_controller::rpc::RpcResponse::reject(&wg_controller::error::other::internal("state lock poisoned")),
                });
            });
        }
    });

    let tap_path = need("--tap-socket")?;
    let _ = std::fs::remove_file(&tap_path);
    let tap = UnixListener::bind(&tap_path).map_err(|e| format!("bind {tap_path}: {e}"))?;
    let st = Arc::clone(&state);
    std::thread::spawn(move || {
        for stream in tap.incoming().flatten() {
            let st = Arc::clone(&st);
            std::thread::spawn(move || {
                use wg_controller::rpc::{read_line_capped, Line};
                // A tap trace carries a body of up to MAX_BODY as base64 (~350 KiB at 256 KiB), so tap lines get
                // their own 1 MiB cap, not the 64 KiB RPC request cap. An over-long line is drained and counted.
                let mut r = std::io::BufReader::new(stream);
                while let Ok(Some(line)) = read_line_capped(&mut r, wg_controller::tap::MAX_TAP_LINE) {
                    if let Ok(mut g) = st.lock() {
                        match line {
                            Line::Data(mut bytes) => g.0.ingest_tap(&mut bytes, now_ms()),
                            Line::TooLong => g.0.tap_line_too_long(),
                        }
                    }
                }
            });
        }
    });

    let mut last_rev = 0u64;
    loop {
        std::thread::sleep(std::time::Duration::from_millis(10));
        let now = now_ms();
        if let Ok(mut g) = state.lock() {
            let (ctl, plane) = &mut *g;
            if now.saturating_sub(last_rev) >= 1000 {
                last_rev = now;
                if let Ok(text) = std::fs::read_to_string(&revocations_path) {
                    let _ = ctl.watch_revocations(&text, plane, now);
                }
            }
            ctl.tick(plane, now);
        }
    }
}

#[cfg(not(unix))]
fn run(_args: &[String]) -> Result<(), String> {
    Err("wg-controller listens on Unix sockets only and runs in the Linux container".into())
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|a| a == "--help") {
        eprintln!("see the header of src/bin/wg-controller.rs");
        return ExitCode::SUCCESS;
    }
    // Refuse to start with key material in the environment (visible to `docker inspect`).
    let vars: Vec<(String, String)> = std::env::vars().collect();
    let leaks = wg_verifier::custody::env_leaks_a_key(&vars);
    if !leaks.is_empty() {
        eprintln!("KEY_CUSTODY: environment variables look like key material: {}", leaks.join(", "));
        return ExitCode::from(1);
    }
    match run(&args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("{e}");
            ExitCode::from(1)
        }
    }
}
