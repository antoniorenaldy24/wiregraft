//! `wg-gate --mode <activate|protect-write|protect-shell> [--ops-root DIR] [--policy-dir DIR]`
//!
//! Exit 0: allow (nothing on stdout, so Kiro applies its normal permissions, including `ask`).
//! Exit 2: block, with one line on stderr. No other exit code: argument errors, unreadable input and
//! panics all exit 2 (fail closed; the release profile aborts on panic, so the hook exits first).
#![forbid(unsafe_code)]
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::io::{Read, Write};
use std::path::PathBuf;

use wg_gate::{decide, gate::shell_denied, parse_hook, Block, Layout, Mode, MAX_STDIN_BYTES};

const USAGE: &str = "usage: wg-gate --mode <activate|protect-write|protect-shell> [--ops-root DIR] [--policy-dir DIR]";

struct Args {
    mode: Mode,
    ops_root: Option<PathBuf>,
    policy_dir: Option<PathBuf>,
}

fn parse_args(argv: Vec<String>) -> Result<Args, Block> {
    let mut mode = None;
    let mut ops_root = None;
    let mut policy_dir = None;
    let mut it = argv.into_iter();
    while let Some(a) = it.next() {
        let (key, inline) = match a.split_once('=') {
            Some((k, v)) if k.starts_with("--") => (k.to_string(), Some(v.to_string())),
            _ => (a.clone(), None),
        };
        let mut value = || inline.clone().or_else(|| it.next()).ok_or_else(|| Block::new("BAD_ARGS", format!("{key} needs a value; {USAGE}")));
        match key.as_str() {
            "--mode" => {
                let v = value()?;
                mode = Some(Mode::parse(&v).ok_or_else(|| Block::new("BAD_ARGS", format!("unknown mode; {USAGE}")))?);
            }
            "--ops-root" => ops_root = Some(PathBuf::from(value()?)),
            "--policy-dir" => policy_dir = Some(PathBuf::from(value()?)),
            _ => return Err(Block::new("BAD_ARGS", format!("unknown argument; {USAGE}"))),
        }
    }
    let mode = mode.ok_or_else(|| Block::new("BAD_ARGS", USAGE))?;
    Ok(Args { mode, ops_root, policy_dir })
}

fn read_stdin() -> Result<Vec<u8>, Block> {
    let mut buf = Vec::new();
    let cap = u64::try_from(MAX_STDIN_BYTES).unwrap_or(u64::MAX).saturating_add(1);
    std::io::stdin().lock().take(cap).read_to_end(&mut buf).map_err(|e| Block::new("BAD_INPUT", format!("cannot read stdin: {}", e.kind())))?;
    Ok(buf)
}

fn run() -> Result<(), Block> {
    let args = parse_args(std::env::args().skip(1).collect())?;
    let input = read_stdin();
    if args.mode == Mode::ProtectShell {
        return Err(shell_denied());
    }
    let hook = parse_hook(&input?)?;
    let cwd = std::env::current_dir().map_err(|e| Block::new("BAD_LAYOUT", format!("no working directory: {}", e.kind())))?;
    let layout = Layout::resolve(args.ops_root.as_deref(), args.policy_dir.as_deref(), hook.cwd.as_deref(), &cwd)?;
    decide(args.mode, &hook, &layout).map(|_| ())
}

fn main() {
    std::panic::set_hook(Box::new(|_| {
        let _ = writeln!(std::io::stderr(), "wg-gate: blocked (INTERNAL): internal error; failing closed");
        std::process::exit(2);
    }));
    let code = match run() {
        Ok(()) => 0,
        Err(b) => {
            let _ = writeln!(std::io::stderr(), "{}", b.line());
            2
        }
    };
    std::process::exit(code);
}
