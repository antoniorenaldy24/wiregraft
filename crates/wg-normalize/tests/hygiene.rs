//! Source-level gates (REQ-N-06.2, REQ-N-11.3, security rules): no global mutable state, no panics,
//! no `unsafe`, and the import allowlist as the `wg-abi` source declares it.
use std::path::{Path, PathBuf};

fn rs_files(dir: &Path) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = std::fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().and_then(|e| e.to_str()) == Some("rs"))
        .collect();
    out.sort();
    out
}

fn manifest(rel: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join(rel)
}

/// Lines of library code: no comments, and nothing from a `#[cfg(test)]` module onwards.
fn code_lines(path: &Path) -> Vec<(usize, String)> {
    let text = std::fs::read_to_string(path).unwrap();
    let lib = text.split("#[cfg(test)]").next().unwrap().to_string();
    lib.lines().enumerate().filter(|(_, l)| !l.trim_start().starts_with("//")).map(|(i, l)| (i + 1, l.to_string())).collect()
}

#[test]
fn logic_crates_have_no_global_state_no_panics_and_no_unsafe() {
    let banned = [
        "static mut", "thread_local", "lazy_static", "OnceCell", "OnceLock", "AtomicU", "AtomicI", "Mutex", "RwLock", "unsafe ", "HashMap", "HashSet",
        "std::time", "SystemTime", "Instant::", "rand::", ".unwrap()", ".expect(", "panic!(", "unreachable!(", "todo!(", "unimplemented!(", "assert!(", "assert_eq!(",
        "std::fs", "std::env", "std::process", "std::thread",
    ];
    let mut files = 0;
    for dir in ["src", "../wg-passthrough/src"] {
        for path in rs_files(&manifest(dir)) {
            for (n, line) in code_lines(&path) {
                for b in banned {
                    assert!(!line.contains(b), "{b:?} at {}:{n}: {line}", path.display());
                }
                assert!(!line.trim_start().starts_with("static "), "global at {}:{n}", path.display());
            }
            files += 1;
        }
    }
    assert!(files >= 9, "expected to inspect every module, saw {files}");
    for lib in ["src/lib.rs", "../wg-passthrough/src/lib.rs"] {
        assert!(std::fs::read_to_string(manifest(lib)).unwrap().contains("#![forbid(unsafe_code)]"), "{lib}");
    }
}

#[test]
fn unsafe_exists_only_in_wg_abi_and_only_in_its_wasm_modules() {
    let abi = manifest("../wg-abi/src");
    for path in rs_files(&abi) {
        let name = path.file_name().unwrap().to_str().unwrap().to_string();
        let text = std::fs::read_to_string(&path).unwrap();
        // local_reply.rs holds `proxy_send_local_response` for wg-block only (feature `local-reply`, wasm32 only).
        let allowed = name == "hostcalls.rs" || name == "dispatch.rs" || name == "local_reply.rs";
        assert_eq!(text.contains("#![allow(unsafe_code)]"), allowed, "{name}");
        if !allowed {
            assert!(!text.contains("unsafe {") && !text.contains("unsafe impl") && !text.contains("unsafe fn"), "{name}");
        }
    }
    assert!(std::fs::read_to_string(abi.join("lib.rs")).unwrap().contains("#![deny(unsafe_code)]"));
    // the audited crate stays small (D-13 = R: under 400 lines of code)
    let mut lines = 0;
    for path in rs_files(&abi) {
        let text = std::fs::read_to_string(&path).unwrap();
        let body = text.split("#[cfg(test)]").next().unwrap();
        lines += body.lines().filter(|l| !l.trim().is_empty() && !l.trim_start().starts_with("//")).count();
    }
    println!("wg-abi: {lines} lines of code");
    assert!(lines < 400, "wg-abi is {lines} lines");
}

/// The import allowlist (design Â§5.6): every `proxy_*` the raw ABI can import. `wg-normalize` uses all of
/// these, `wg-passthrough` only the metrics and log ones.
const ALLOWLIST: [&str; 10] = [
    "proxy_log",
    "proxy_get_current_time_nanoseconds",
    "proxy_get_buffer_bytes",
    "proxy_set_buffer_bytes",
    "proxy_get_header_map_value",
    "proxy_get_header_map_pairs",
    "proxy_replace_header_map_value",
    "proxy_add_header_map_value",
    "proxy_define_metric",
    "proxy_increment_metric",
];

#[test]
fn the_raw_abi_declares_exactly_the_allowlist_and_no_local_reply() {
    let text = std::fs::read_to_string(manifest("../wg-abi/src/hostcalls.rs")).unwrap();
    let mut declared: Vec<String> = text
        .lines()
        .filter_map(|l| l.trim().strip_prefix("fn proxy_"))
        .map(|rest| format!("proxy_{}", rest.split('(').next().unwrap()))
        .collect();
    declared.sort();
    let mut want: Vec<String> = ALLOWLIST.iter().map(|s| s.to_string()).collect();
    want.sort();
    assert_eq!(declared, want);
    for forbidden in ["proxy_send_local_response", "proxy_continue_stream", "proxy_http_call", "proxy_set_shared_data", "proxy_remove_header_map_value"] {
        assert!(!declared.iter().any(|d| d == forbidden), "{forbidden}");
    }
    // nothing outside wg-abi can add an import: no extern blocks anywhere else
    for dir in ["src", "../wg-passthrough/src"] {
        for path in rs_files(&manifest(dir)) {
            let t = std::fs::read_to_string(&path).unwrap();
            assert!(!t.contains("extern \"C\"") && !t.contains("wasm_import_module"), "{}", path.display());
        }
    }
}

#[test]
fn passthrough_uses_only_metrics_and_log() {
    let wasm = std::fs::read_to_string(manifest("../wg-passthrough/src/lib.rs")).unwrap();
    let wasm = wasm.split("#[cfg(test)]").next().unwrap();
    for used in ["hostcalls::define_metric", "hostcalls::increment_metric", "hostcalls::log"] {
        assert!(wasm.contains(used), "{used}");
    }
    for other in ["hostcalls::get_buffer", "hostcalls::set_buffer", "hostcalls::header_", "hostcalls::replace_header", "hostcalls::add_header", "hostcalls::current_time_ns"] {
        assert!(!wasm.contains(other), "{other}");
    }
}

#[test]
fn normalize_only_ever_edits_the_two_allowed_headers() {
    let stream = std::fs::read_to_string(manifest("src/stream.rs")).unwrap();
    let code: String = stream.lines().filter(|l| !l.trim_start().starts_with("//")).collect::<Vec<_>>().join("\n");
    let replaced: Vec<&str> = code.match_indices("replace_request_header(").map(|(i, _)| &code[i..i + 60]).collect();
    assert!(!replaced.is_empty() && replaced.iter().all(|s| s.contains("\"content-length\"")), "{replaced:?}");
    let added: Vec<&str> = code.match_indices("add_response_header(").map(|(i, _)| &code[i..i + 60]).collect();
    assert!(!added.is_empty() && added.iter().all(|s| s.contains("ACTION_HEADER")), "{added:?}");
    assert!(!code.contains("transfer-encoding"), "transfer-encoding is never named in the write path");
}
