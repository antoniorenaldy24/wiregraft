//! `wg-demo-init`: writes the configuration of the local demo stack and exits (`crate::demo`). Local
//! `make demo` only; it is not part of the controller or API images.
//!
//! usage: wg-demo-init --out DIR --openapi FILE --catalog-ir FILE --modules DIR --policy-src DIR
//!        --policy-dir /etc/wiregraft/policy --envoy-image-digest sha256:<hex> --envoy-version 1.39.1
//!        --audience sandbox-room-1 (--ref-admin-socket PATH | --ref-config-dump FILE) [--wait-s 90]
//!
//! The verifier key is 32 bytes from the OS CSPRNG, held in this process only; only the public key is
//! written. Output files are public data (public key, certificates, configuration).

#![forbid(unsafe_code)]

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use serde_json::Value;
use zeroize::Zeroize;
use wg_controller::demo::{generate, DemoInputs, ModuleInput};

fn arg(args: &[String], name: &str) -> Option<String> {
    args.iter().position(|a| a == name).and_then(|i| args.get(i + 1)).cloned()
}

fn read(p: &Path) -> Result<Vec<u8>, String> {
    std::fs::read(p).map_err(|e| format!("{}: {e}", p.display()))
}

/// JSON from a file; a UTF-8 byte-order mark (PowerShell 5 `Set-Content -Encoding utf8`) is skipped.
fn read_json(p: &Path) -> Result<Value, String> {
    let b = read(p)?;
    let b = b.strip_prefix(b"\xef\xbb\xbf".as_slice()).unwrap_or(&b);
    serde_json::from_slice(b).map_err(|e| format!("{}: {e}", p.display()))
}

#[cfg(unix)]
fn admin_get(socket: &str, path: &str) -> Result<Vec<u8>, String> {
    let mut s = std::os::unix::net::UnixStream::connect(socket).map_err(|e| format!("connect {socket}: {e}"))?;
    let r = wg_controller::http::request(&mut s, "GET", "admin", path, &[], b"", wg_controller::live::MAX_ADMIN_RESPONSE)?;
    if r.status != 200 {
        return Err(format!("admin {path}: {}", r.status));
    }
    Ok(r.body)
}

#[cfg(unix)]
fn ref_config_dump(socket: &str, wait_s: u64) -> Result<Value, String> {
    let start = std::time::Instant::now();
    let mut last = String::new();
    while start.elapsed().as_secs() < wait_s {
        match admin_get(socket, "/ready") {
            Ok(b) if String::from_utf8_lossy(&b).contains("LIVE") => {
                let dump = admin_get(socket, "/config_dump")?;
                return serde_json::from_slice(&dump).map_err(|e| format!("config_dump: {e}"));
            }
            Ok(b) => last = format!("not ready: {}", String::from_utf8_lossy(&b).trim()),
            Err(e) => last = e,
        }
        std::thread::sleep(std::time::Duration::from_millis(500));
    }
    Err(format!("envoy-ref admin not ready after {wait_s} s: {last}"))
}

#[cfg(not(unix))]
fn ref_config_dump(_socket: &str, _wait_s: u64) -> Result<Value, String> {
    Err("--ref-admin-socket needs a Unix socket; use --ref-config-dump FILE on this host".into())
}

/// Write `bytes` to `dir/name` through a temporary file in the same directory.
fn write_file(dir: &Path, name: &str, bytes: &[u8]) -> Result<(), String> {
    let target = dir.join(name);
    let parent = target.parent().ok_or("bad output path")?;
    std::fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
    let tmp = parent.join(format!(".{}.tmp", target.file_name().and_then(|n| n.to_str()).unwrap_or("out")));
    std::fs::write(&tmp, bytes).map_err(|e| format!("{}: {e}", tmp.display()))?;
    std::fs::rename(&tmp, &target).map_err(|e| format!("{}: {e}", target.display()))
}

fn run(args: &[String]) -> Result<(), String> {
    let need = |n: &str| arg(args, n).ok_or_else(|| format!("missing {n}"));
    let out = PathBuf::from(need("--out")?);
    let modules_dir = PathBuf::from(need("--modules")?);
    // Envoy and wg-controller see the modules at the same path as this process (one read-only mount).
    let module_path = |name: &str| format!("{}/{name}.wasm", modules_dir.display().to_string().trim_end_matches('/'));
    let mut modules = Vec::new();
    for name in ["wg-normalize", "wg-passthrough"] {
        let prov = modules_dir.join(format!("{name}.provenance.json"));
        modules.push(ModuleInput {
            name: name.into(),
            path: module_path(name),
            bytes: read(&modules_dir.join(format!("{name}.wasm")))?,
            provenance: if prov.exists() { Some(read_json(&prov)?) } else { None },
        });
    }
    let wait_s = arg(args, "--wait-s").and_then(|s| s.parse().ok()).unwrap_or(90);
    let dump = match (arg(args, "--ref-admin-socket"), arg(args, "--ref-config-dump")) {
        (Some(sock), None) => ref_config_dump(&sock, wait_s)?,
        (None, Some(file)) => read_json(Path::new(&file))?,
        _ => return Err("exactly one of --ref-admin-socket or --ref-config-dump".into()),
    };
    let digest = need("--envoy-image-digest")?;
    if !wg_verifier::interp::is_image_digest(&digest) {
        return Err("--envoy-image-digest must be sha256:<64 lowercase hex>".into());
    }
    let mut seed = [0u8; 32];
    getrandom::getrandom(&mut seed).map_err(|e| format!("CSPRNG: {e}"))?;
    let now_s = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_err(|e| e.to_string())?.as_secs();
    let mut inputs = DemoInputs {
        openapi: read(Path::new(&need("--openapi")?))?,
        catalog_ir: read_json(Path::new(&need("--catalog-ir")?))?,
        modules,
        ref_config_dump: dump,
        approvers_toml: String::from_utf8(read(&PathBuf::from(need("--policy-src")?).join("approvers.toml"))?).map_err(|_| "approvers.toml is not UTF-8".to_string())?,
        envoy_image_digest: digest,
        envoy_build_version: need("--envoy-version")?,
        audience: need("--audience")?,
        policy_dir: need("--policy-dir")?,
        now_s,
        key_seed: seed,
        evidence_seed: None,
    };
    seed.zeroize();
    let started = std::time::Instant::now();
    let result = generate(&inputs);
    inputs.key_seed.zeroize();
    drop(inputs);
    let output = result?;
    for f in &output.files {
        write_file(&out, &f.name, &f.bytes)?;
    }
    println!("wg-demo-init: wrote {} files to {} in {:.1} s", output.files.len(), out.display(), started.elapsed().as_secs_f64());
    println!("  verifier key (ephemeral, demo only): {}", output.verifier_keyid);
    println!("  catalog graft {} certificate sha256 {}", output.graft_id, output.cert_sha256);
    if let Some(v) = output.summary.get("verification") {
        println!("  native-model evidence: n_iid {} + {} directed + {} corpus, 0 counterexamples", v["n_iid"], v["n_directed"], v["n_corpus"]);
    }
    println!("  stand-in certificates for the local demo; not GO-2 verification evidence (see demo-summary.json)");
    Ok(())
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|a| a == "--help") {
        eprintln!("see the header of src/bin/wg-demo-init.rs");
        return ExitCode::SUCCESS;
    }
    match run(&args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("wg-demo-init: {e}");
            ExitCode::from(1)
        }
    }
}
