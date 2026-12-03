//! REQ-TK-06 and REQ-TK-01.1: no allocation, no panics, no global state, bounded carried state.
mod common;

use common::*;
use tokenizer::{Outcome, Tokenizer};

#[test]
fn library_sources_obey_the_panic_gate_and_stay_deterministic() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut checked = 0;
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().and_then(|e| e.to_str()) != Some("rs") {
            continue;
        }
        let text = std::fs::read_to_string(&path).unwrap();
        for (n, line) in text.lines().enumerate() {
            if line.trim_start().starts_with("//") {
                continue;
            }
            for banned in [
                "std::time", "SystemTime", "Instant::", "HashMap", "HashSet", "thread_local", "static mut", "unsafe ", "rand::", "std::fs", "std::env",
                ".unwrap()", ".expect(", "panic!(", "unreachable!(", "todo!(", "unimplemented!(", "assert!(", "assert_eq!(", "Vec<", "vec!", "Box<", "String::",
                "format!(", ".to_string()", "Rc<", "Arc<", "RefCell", "Mutex", "AtomicU",
            ] {
                assert!(!line.contains(banned), "{banned:?} at {}:{}: {line}", path.display(), n + 1);
            }
            assert!(!line.trim_start().starts_with("static "), "global at {}:{}", path.display(), n + 1);
        }
        checked += 1;
    }
    assert!(checked >= 6, "expected every module to be checked");
}

#[test]
fn crate_forbids_unsafe_and_has_no_dependencies() {
    let lib = include_str!("../src/lib.rs");
    assert!(lib.contains("#![forbid(unsafe_code)]"));
    let manifest = include_str!("../Cargo.toml");
    let deps = manifest.split("[dependencies]").nth(1).unwrap().split("[dev-dependencies]").next().unwrap();
    assert!(deps.lines().all(|l| l.trim().is_empty() || l.trim_start().starts_with('#')), "the logic crate takes no dependencies: {deps}");
}

#[test]
fn carried_state_is_a_small_constant() {
    let size = std::mem::size_of::<Tokenizer<'static>>();
    println!("size_of::<Tokenizer>() = {size} bytes");
    assert!(size <= 2048, "carried state grew to {size} bytes");
}

#[test]
fn state_does_not_grow_with_the_body() {
    let c = cfg(&["/limit"]);
    // 8 MiB of leading whitespace, then a document, in 64 KiB chunks: the same tokenizer value throughout
    let pad = 8 * 1024 * 1024;
    let mut t = Tokenizer::new(&c);
    let chunk = vec![b' '; 64 * 1024];
    for _ in 0..(pad / chunk.len()) {
        t.feed(&chunk);
    }
    assert_eq!(t.position(), pad);
    t.feed(br#"{"limit":"25"}"#);
    let d = t.finish();
    assert_eq!(d.outcome, Outcome::Splice);
    assert_eq!(d.splice_spans(), &[(pad + 9, pad + 12)]);
}

#[test]
fn long_values_and_keys_do_not_overflow_anything() {
    let c = cfg(&["/limit"]);
    let long = "x".repeat(2 * 1024 * 1024);
    let body = format!("{{\"{long}\":\"{long}\",\"limit\":\"5\"}}");
    let d = decide(&c, body.as_bytes());
    assert_eq!(d.outcome, Outcome::Splice);
    let bytewise = {
        let mut t = Tokenizer::new(&c);
        for ch in body.as_bytes().chunks(4093) {
            t.feed(ch);
        }
        t.finish()
    };
    assert_eq!(bytewise, d);
}
