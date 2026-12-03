//! Source-level gates (REQ-N-11-style: no global state, no panics, no unsafe, import allowlist) and the
//! model-level backend check for I-14(c) (task 6). The real GO-1 row A run needs the pinned backend and Envoy;
//! see `crates/wg-block/GO1-ROW-A.md`.
mod common;

use std::path::{Path, PathBuf};

use common::*;
use proptest::prelude::*;
use tokenizer::{plan, Config, SyntaxClass};
use wg_block::eval::{fires, Evidence};
use wg_block::Trigger;

fn manifest(rel: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join(rel)
}

fn rs_files(dir: &Path) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = std::fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().and_then(|e| e.to_str()) == Some("rs"))
        .collect();
    out.sort();
    out
}

fn code_lines(path: &Path) -> Vec<(usize, String)> {
    let text = std::fs::read_to_string(path).unwrap();
    let lib = text.split("#[cfg(test)]").next().unwrap().to_string();
    lib.lines().enumerate().filter(|(_, l)| !l.trim_start().starts_with("//")).map(|(i, l)| (i + 1, l.to_string())).collect()
}

#[test]
fn library_code_has_no_global_state_no_panics_and_no_unsafe() {
    let banned = [
        "static mut", "thread_local", "lazy_static", "OnceCell", "OnceLock", "AtomicU", "AtomicI", "Mutex", "RwLock", "unsafe ", "HashMap", "HashSet",
        "std::time", "SystemTime", "Instant::", "rand::", ".unwrap()", ".expect(", "panic!(", "unreachable!(", "todo!(", "unimplemented!(", "assert!(",
        "assert_eq!(", "std::fs", "std::env", "std::process", "std::thread",
    ];
    let mut files = 0;
    for path in rs_files(&manifest("src")) {
        for (n, line) in code_lines(&path) {
            for b in banned {
                assert!(!line.contains(b), "{b:?} at {}:{n}: {line}", path.display());
            }
            assert!(!line.trim_start().starts_with("static "), "global at {}:{n}", path.display());
        }
        files += 1;
    }
    assert!(files >= 9, "saw {files} files");
    assert!(std::fs::read_to_string(manifest("src/lib.rs")).unwrap().contains("#![forbid(unsafe_code)]"));
}

#[test]
fn block_cannot_write_bodies_or_edit_headers() {
    // The Host trait is the whole surface the logic can use: no set body, no header edit, no continue_stream.
    let host = std::fs::read_to_string(manifest("src/host.rs")).unwrap();
    for name in ["now_ns", "plugin_configuration", "request_headers", "response_header", "request_body", "send_local_response"] {
        assert!(host.contains(&format!("fn {name}(")), "{name}");
    }
    for forbidden in ["set_request_body", "replace_request_header", "add_response_header", "add_request_header", "continue_stream", "remove_"] {
        assert!(!host.contains(forbidden), "{forbidden}");
    }
    let wasm = std::fs::read_to_string(manifest("src/wasm.rs")).unwrap();
    for allowed in ["hostcalls::define_metric", "hostcalls::increment_metric", "hostcalls::log", "hostcalls::current_time_ns", "hostcalls::get_buffer", "hostcalls::header_pairs", "hostcalls::header_value", "local_reply::send_local_response"] {
        assert!(wasm.contains(allowed), "{allowed}");
    }
    for forbidden in ["hostcalls::set_buffer", "hostcalls::replace_header", "hostcalls::add_header"] {
        assert!(!wasm.contains(forbidden), "{forbidden}");
    }
}

#[test]
fn the_local_reply_import_is_isolated_in_wg_abi() {
    let abi = manifest("../wg-abi/src");
    let hostcalls = std::fs::read_to_string(abi.join("hostcalls.rs")).unwrap();
    assert!(!hostcalls.contains("send_local_response"), "wg-normalize and wg-passthrough allowlists must not change");
    let local = std::fs::read_to_string(abi.join("local_reply.rs")).unwrap();
    assert_eq!(local.matches("fn proxy_").count(), 1, "exactly one import in local_reply.rs");
    assert!(local.contains("fn proxy_send_local_response("));
    let lib = std::fs::read_to_string(abi.join("lib.rs")).unwrap();
    assert!(lib.contains("feature = \"local-reply\""));
    let cargo = std::fs::read_to_string(manifest("../wg-abi/Cargo.toml")).unwrap();
    assert!(cargo.contains("default = []"), "off by default");
    // only wg-block turns the feature on
    for other in ["wg-normalize", "wg-passthrough"] {
        let m = std::fs::read_to_string(manifest(&format!("../{other}/Cargo.toml"))).unwrap();
        assert!(!m.contains("local-reply"), "{other}");
    }
    assert!(std::fs::read_to_string(manifest("Cargo.toml")).unwrap().contains("features = [\"local-reply\"]"));
}

// ---------------------------------------------------------------- I-14(c), model level

fn serde_accepts(body: &[u8]) -> bool {
    serde_json::from_slice::<serde_json::Value>(body).is_ok()
}

fn verdict(body: &[u8]) -> Result<(), SyntaxClass> {
    plan(&Config::default(), body).syntax
}

fn fires_syntax(trigger: &Trigger, body: &[u8]) -> bool {
    let ev = Evidence { syntax: verdict(body), max_depth: 0, total: body.len(), body: None, encoded: false, requires_body: true };
    fires(trigger, &ev)
}

/// A standard decoder is the stand-in for "the active pinned backend also rejects or crashes on it".
#[test]
fn json_syntax_error_only_fires_where_a_standard_parser_also_rejects() {
    let poison: &[&[u8]] = &[b"", b"{", b"{\"a\":", b"{\"a\":1,}", b"[1,]", b"{'a':1}", b"{\"a\" 1}", b"nul", b"{\"a\":01}", b"{\"a\":1}}", b"\xef\xbb\xbf{}", b"{\"a\":\"\xff\"}", b"{\"a\":NaN}", b"{} {}"];
    for body in poison {
        assert!(fires_syntax(&Trigger::JsonSyntaxError, body), "{}", String::from_utf8_lossy(body));
        assert!(!serde_accepts(body), "{}: the stand-in backend rejects it", String::from_utf8_lossy(body));
    }
    let clean: &[&[u8]] = &[b"{}", b"[]", b"1", b"\"x\"", b"null", b"{\"a\":[1,2,{\"b\":null}],\"c\":\"\\u00e9\"}", b"  {\"a\" : 1 }\n", b"{\"a\":1e2}"];
    for body in clean {
        assert!(!fires_syntax(&Trigger::JsonSyntaxError, body), "{}", String::from_utf8_lossy(body));
        assert!(serde_accepts(body));
    }
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(800))]

    /// I-14(c), model level: whenever an A1 trigger fires, a standard parser rejects the body too (no false
    /// positives on documents the backend would accept), and any document the standard parser accepts does not fire.
    #[test]
    fn a1_triggers_never_fire_on_documents_a_standard_parser_accepts(body in prop::collection::vec(any::<u8>(), 0..64)) {
        for trigger in [Trigger::JsonSyntaxError, Trigger::InvalidUtf8] {
            if fires_syntax(&trigger, &body) {
                prop_assert!(!serde_accepts(&body), "{:?} fired on a document serde accepts: {:?}", trigger, String::from_utf8_lossy(&body));
            }
        }
        // invalid UTF-8 implies the document is not valid JSON for a standard parser either
        if std::str::from_utf8(&body).is_err() {
            prop_assert!(fires_syntax(&Trigger::InvalidUtf8, &body) || verdict(&body) != Err(SyntaxClass::InvalidUtf8) && !serde_accepts(&body));
            prop_assert!(!serde_accepts(&body));
        }
    }

    /// Valid documents of several shapes never fire the A1 triggers, however they are written.
    #[test]
    fn well_formed_documents_never_fire(
        members in prop::collection::vec(("[a-z]{1,6}", prop::sample::select(vec!["1", "\"x\"", "null", "[1,2]", "{\"k\":true}", "\"\\u00e9\\n\""])), 0..5),
        pad in prop::sample::select(vec!["", " ", "\n", "\t "]),
    ) {
        let body = format!("{pad}{{{}}}{pad}", members.iter().map(|(k, v)| format!("\"{k}\":{v}")).collect::<Vec<_>>().join(","));
        prop_assert!(serde_accepts(body.as_bytes()));
        prop_assert!(!fires_syntax(&Trigger::JsonSyntaxError, body.as_bytes()));
        prop_assert!(!fires_syntax(&Trigger::InvalidUtf8, body.as_bytes()));
    }
}
