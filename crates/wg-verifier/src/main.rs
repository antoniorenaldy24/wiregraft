//! `wg-verifier` command line.
//!
//! - `canary-marker`                               print a fresh canary marker
//! - `canary-scan --marker M --scratch DIR ROOT..` GO-2 disk scan with positive controls; exit 1 on any match
//! - `mutation-test [--log FILE] [--commit SHA]`   run the sandbox mutation suite (REQ-V-11)
//! - `serve --socket PATH --key FILE --keyid ID`   key custody + Unix socket (unix only). Certification
//!   ops need the GO-2 harness and answer NOT_IMPLEMENTED.
//!
//! No arguments carry key material; the key is read from a secret file only.

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use wg_verifier::canary;
use wg_verifier::fixtures::Sandbox;
use wg_verifier::mutants;

fn arg_value(args: &[String], name: &str) -> Option<String> {
    args.iter().position(|a| a == name).and_then(|i| args.get(i + 1)).cloned()
}

fn canary_scan(args: &[String]) -> ExitCode {
    let (Some(marker), Some(scratch)) = (arg_value(args, "--marker"), arg_value(args, "--scratch")) else {
        eprintln!("usage: canary-scan --marker M --scratch DIR ROOT...");
        return ExitCode::from(2);
    };
    let mut roots: Vec<PathBuf> = Vec::new();
    let mut i = 0;
    while i < args.len() {
        match args.get(i).map(String::as_str) {
            Some("--marker") | Some("--scratch") => i += 2,
            Some(a) => {
                roots.push(PathBuf::from(a));
                i += 1;
            }
            None => break,
        }
    }
    if roots.is_empty() || !marker.starts_with(canary::MARKER_PREFIX) {
        eprintln!("canary-scan needs at least one ROOT and a marker from `canary-marker`");
        return ExitCode::from(2);
    }
    let refs: Vec<&Path> = roots.iter().map(PathBuf::as_path).collect();
    match canary::scan_with_controls(&refs, Path::new(&scratch), &marker) {
        Ok(rep) => {
            println!("files scanned: {}, bytes scanned: {}", rep.files_scanned, rep.bytes_scanned);
            for m in &rep.matches {
                println!("MATCH {} ({})", m.path.display(), m.encoding);
            }
            for u in &rep.unreadable {
                println!("UNREADABLE {}", u.display());
            }
            if rep.passed() {
                println!("canary scan: zero matches, nothing unreadable");
                ExitCode::SUCCESS
            } else {
                ExitCode::from(1)
            }
        }
        Err(e) => {
            eprintln!("{e}");
            ExitCode::from(1)
        }
    }
}

fn mutation_test(args: &[String]) -> ExitCode {
    let commit = arg_value(args, "--commit").unwrap_or_else(|| "unknown".into());
    let sb = match Sandbox::new() {
        Ok(s) => s,
        Err(e) => {
            eprintln!("{e}");
            return ExitCode::from(1);
        }
    };
    match mutants::run_mutation_suite(&sb, 400, 20_261_203) {
        Ok((m, controls)) => {
            print!("{}", mutants::report_markdown(&m));
            for c in &controls {
                println!("control {}: {}", c.target, if c.survived() { "passes" } else { "REJECTED (the checks are too strict)" });
            }
            if let Some(log) = arg_value(args, "--log") {
                match mutants::log_survivors(Path::new(&log), &m, 6, &commit) {
                    Ok(n) => println!("{n} surviving mutant(s) logged to {log}"),
                    Err(e) => eprintln!("cannot write {log}: {e}"),
                }
            }
            if m.iter().any(mutants::MutantOutcome::survived) || controls.iter().any(|c| !c.survived()) {
                ExitCode::from(1)
            } else {
                ExitCode::SUCCESS
            }
        }
        Err(e) => {
            eprintln!("{e}");
            ExitCode::from(1)
        }
    }
}

#[cfg(unix)]
fn serve(args: &[String]) -> ExitCode {
    use std::io::{BufRead, BufReader, Write};
    use std::os::unix::net::UnixListener;

    use base64::Engine;
    use wg_verifier::custody::{env_leaks_a_key, Custody};

    let (Some(socket), Some(key), Some(keyid)) = (arg_value(args, "--socket"), arg_value(args, "--key"), arg_value(args, "--keyid")) else {
        eprintln!("usage: serve --socket PATH --key FILE --keyid ID");
        return ExitCode::from(2);
    };
    let vars: Vec<(String, String)> = std::env::vars().collect();
    let leaks = env_leaks_a_key(&vars);
    if !leaks.is_empty() {
        eprintln!("KEY_CUSTODY: refusing to start, environment variables look like key material: {}", leaks.join(", "));
        return ExitCode::from(1);
    }
    let custody = match Custody::from_secret_file(Path::new(&key), &keyid, true) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("{e}");
            return ExitCode::from(1);
        }
    };
    let _ = std::fs::remove_file(&socket);
    let listener = match UnixListener::bind(&socket) {
        Ok(l) => l,
        Err(e) => {
            eprintln!("cannot bind {socket}: {e}");
            return ExitCode::from(1);
        }
    };
    let public = base64::engine::general_purpose::STANDARD.encode(custody.verifying_key().to_bytes());
    for stream in listener.incoming().flatten() {
        let mut out = match stream.try_clone() {
            Ok(o) => o,
            Err(_) => continue,
        };
        let mut line = String::new();
        if BufReader::new(stream).take_line(&mut line) {
            let op = serde_json::from_str::<serde_json::Value>(&line).ok().and_then(|v| v.get("op").and_then(|o| o.as_str().map(str::to_string)));
            let reply = match op.as_deref() {
                Some("ping") => serde_json::json!({"ok": true, "keyid": custody.keyid(), "public_key_b64": public}),
                _ => serde_json::json!({"ok": false, "error": "NOT_IMPLEMENTED", "detail": "certification needs the GO-2 Envoy and backend harness [VERIFY-BUILD]"}),
            };
            let _ = writeln!(out, "{reply}");
        }
    }
    ExitCode::SUCCESS
}

#[cfg(unix)]
trait TakeLine {
    fn take_line(&mut self, into: &mut String) -> bool;
}

#[cfg(unix)]
impl<R: std::io::BufRead> TakeLine for R {
    fn take_line(&mut self, into: &mut String) -> bool {
        // One request per connection, at most 64 KiB: the verifier never buffers an unbounded line.
        let mut limited = std::io::Read::take(&mut *self, 64 * 1024);
        std::io::BufRead::read_line(&mut limited, into).is_ok()
    }
}

#[cfg(not(unix))]
fn serve(_args: &[String]) -> ExitCode {
    eprintln!("serve needs a Unix domain socket and runs in the Linux container only");
    ExitCode::from(2)
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("canary-marker") => match canary::new_marker() {
            Ok(m) => {
                println!("{m}");
                ExitCode::SUCCESS
            }
            Err(e) => {
                eprintln!("{e}");
                ExitCode::from(1)
            }
        },
        Some("canary-scan") => canary_scan(args.get(1..).unwrap_or(&[])),
        Some("mutation-test") => mutation_test(args.get(1..).unwrap_or(&[])),
        Some("serve") => serve(args.get(1..).unwrap_or(&[])),
        _ => {
            eprintln!("usage: wg-verifier canary-marker | canary-scan | mutation-test | serve");
            ExitCode::from(2)
        }
    }
}
