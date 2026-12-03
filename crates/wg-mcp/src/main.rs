//! `wg-mcp [--api-url URL] [--token-file PATH] [--ops-root DIR] [--workspace DIR] [--policy-dir DIR] [--timeout-ms N]`
//!
//! MCP server over stdio (one JSON-RPC message per line). Logs go to stderr; the token never does.
#![forbid(unsafe_code)]
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::io::{BufRead, Read, Write};
use std::path::PathBuf;
use std::time::Duration;

use serde_json::Value;
use wg_gate::Layout;
use wg_mcp::backend::{ApiReply, Backend, HttpBackend, NoBackend};
use wg_mcp::{Server, MAX_MESSAGE_BYTES};

const USAGE: &str = "usage: wg-mcp [--api-url https://wg-api.host] [--token-file PATH] [--ops-root DIR] [--workspace DIR] [--policy-dir DIR] [--timeout-ms N]";

#[derive(Default)]
struct Args {
    api_url: Option<String>,
    token_file: Option<PathBuf>,
    ops_root: Option<PathBuf>,
    workspace: Option<PathBuf>,
    policy_dir: Option<PathBuf>,
    timeout_ms: Option<u64>,
}

fn parse_args() -> Result<Args, String> {
    let mut a = Args::default();
    let mut it = std::env::args().skip(1);
    while let Some(arg) = it.next() {
        let (key, inline) = match arg.split_once('=') {
            Some((k, v)) if k.starts_with("--") => (k.to_string(), Some(v.to_string())),
            _ => (arg.clone(), None),
        };
        let mut value = || inline.clone().or_else(|| it.next()).ok_or_else(|| format!("{key} needs a value; {USAGE}"));
        match key.as_str() {
            "--api-url" => a.api_url = Some(value()?),
            "--token-file" => a.token_file = Some(PathBuf::from(value()?)),
            "--ops-root" => a.ops_root = Some(PathBuf::from(value()?)),
            "--workspace" => a.workspace = Some(PathBuf::from(value()?)),
            "--policy-dir" => a.policy_dir = Some(PathBuf::from(value()?)),
            "--timeout-ms" => a.timeout_ms = Some(value()?.parse().map_err(|_| "--timeout-ms needs a number".to_string())?),
            _ => return Err(format!("unknown argument {key}; {USAGE}")),
        }
    }
    Ok(a)
}

/// Either backend behind one type, so the server is built once.
enum Either {
    Http(HttpBackend),
    None(NoBackend),
}

impl Backend for Either {
    fn post(&mut self, path: &str, body: &Value) -> Result<ApiReply, String> {
        match self {
            Either::Http(h) => h.post(path, body),
            Either::None(n) => n.post(path, body),
        }
    }
}

fn read_token(path: &PathBuf) -> Result<String, String> {
    let mut s = String::new();
    std::fs::File::open(path)
        .and_then(|f| f.take(4096).read_to_string(&mut s))
        .map_err(|e| format!("cannot read the D1 token file: {}", e.kind()))?;
    Ok(s.trim().to_string())
}

fn layout(a: &Args) -> Result<Layout, String> {
    let cwd = std::env::current_dir().map_err(|e| format!("no working directory: {}", e.kind()))?;
    let ws = a.workspace.as_ref().or(a.ops_root.as_ref()).and_then(|p| p.to_str().map(str::to_string));
    Layout::resolve(a.ops_root.as_deref(), a.policy_dir.as_deref(), ws.as_deref(), &cwd).map_err(|b| format!("{}: {}", b.code, b.detail))
}

/// Read one line of at most `MAX_MESSAGE_BYTES`; longer lines are consumed and reported as `Err`.
fn read_message<R: BufRead>(r: &mut R, buf: &mut Vec<u8>) -> std::io::Result<Option<Result<(), ()>>> {
    buf.clear();
    let cap = u64::try_from(MAX_MESSAGE_BYTES).unwrap_or(u64::MAX).saturating_add(1);
    let n = r.by_ref().take(cap).read_until(b'\n', buf)?;
    if n == 0 {
        return Ok(None);
    }
    if buf.last() == Some(&b'\n') || buf.len() <= MAX_MESSAGE_BYTES {
        while matches!(buf.last(), Some(b'\n' | b'\r')) {
            buf.pop();
        }
        return Ok(Some(Ok(())));
    }
    // Too long: skip to the end of the line.
    let mut sink = Vec::new();
    loop {
        sink.clear();
        let m = r.by_ref().take(64 * 1024).read_until(b'\n', &mut sink)?;
        if m == 0 || sink.last() == Some(&b'\n') {
            break;
        }
    }
    Ok(Some(Err(())))
}

fn run() -> Result<(), String> {
    let a = parse_args()?;
    let timeout = Duration::from_millis(a.timeout_ms.unwrap_or(15_000));
    let token = match &a.token_file {
        Some(p) => Some(read_token(p)?),
        None => None,
    };
    let backend = match &a.api_url {
        Some(url) => {
            let h = HttpBackend::new(url, token, timeout)?;
            eprintln!("wg-mcp: wg-api {} (D1 token {})", h.base(), if h.has_token() { "loaded" } else { "missing" });
            Either::Http(h)
        }
        None => {
            eprintln!("wg-mcp: no --api-url; only ir_validate works");
            Either::None(NoBackend)
        }
    };
    let layout = layout(&a);
    if let Err(e) = &layout {
        eprintln!("wg-mcp: {e}");
    }
    let mut server = Server::new(backend, layout);
    let stdin = std::io::stdin();
    let mut input = stdin.lock();
    let stdout = std::io::stdout();
    let mut buf = Vec::new();
    while let Some(msg) = read_message(&mut input, &mut buf).map_err(|e| format!("stdin: {}", e.kind()))? {
        let reply = match msg {
            Ok(()) if buf.iter().all(u8::is_ascii_whitespace) => None,
            Ok(()) => server.handle_line(&buf),
            Err(()) => Some(Server::<Either>::oversized()),
        };
        if let Some(r) = reply {
            let mut out = stdout.lock();
            let line = serde_json::to_vec(&r).map_err(|e| e.to_string())?;
            out.write_all(&line).and_then(|_| out.write_all(b"\n")).and_then(|_| out.flush()).map_err(|e| format!("stdout: {}", e.kind()))?;
        }
    }
    Ok(())
}

fn main() {
    if let Err(e) = run() {
        eprintln!("wg-mcp: {e}");
        std::process::exit(1);
    }
}
