//! Task 8: one `graft-ir` in Cargo.lock, shared by every consumer through the workspace.

const LOCK: &str = include_str!("../../../Cargo.lock");
const ROOT: &str = include_str!("../../../Cargo.toml");

#[test]
fn exactly_one_graft_ir_version_in_cargo_lock() {
    let count = LOCK.lines().filter(|l| l.trim() == "name = \"graft-ir\"").count();
    assert_eq!(count, 1, "Cargo.lock must contain exactly one graft-ir package");
}

#[test]
fn workspace_exports_the_crate_to_consumers() {
    assert!(ROOT.contains("graft-ir = { path = \"crates/graft-ir\" }"), "consumers use graft-ir.workspace = true");
    let exclude = ROOT.lines().find(|l| l.trim_start().starts_with("exclude")).unwrap_or("");
    assert!(exclude.contains("\"spike/go14/wasm\""), "the Wasm spike stays a separate workspace: {exclude}");
}

#[test]
fn library_sources_stay_deterministic_and_panic_free() {
    // Guard against drift: no clock, randomness, hashing with random seeds, or panics in src/.
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().and_then(|e| e.to_str()) != Some("rs") {
            continue;
        }
        let text = std::fs::read_to_string(&path).unwrap();
        // only look at library code, not the #[cfg(test)] module at the end
        let lib_part = text.split("#[cfg(test)]").next().unwrap();
        for banned in ["std::time", "SystemTime", "Instant::", "HashMap", "HashSet", "thread_local", "static mut", "unsafe ", "rand::", "std::fs", "std::env", ".unwrap()", ".expect(", "panic!("] {
            let hits = lib_part
                .lines()
                .filter(|l| !l.trim_start().starts_with("//") && l.contains(banned))
                .count();
            assert_eq!(hits, 0, "{banned:?} found in {}", path.display());
        }
    }
}
