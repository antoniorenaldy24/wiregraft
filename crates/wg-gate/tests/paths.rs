//! Path confinement against an independent string model: a write is allowed exactly when the
//! lexically resolved path lies strictly below `<ops>/.kiro/specs/grafts` or `<ops>/grafts/ir`.

use std::path::{Component, PathBuf};

use proptest::prelude::*;
use wg_gate::Layout;

fn ops_dir() -> PathBuf {
    let d = std::env::temp_dir().join(format!("wg-gate-paths-{}", std::process::id())).join("ops");
    std::fs::create_dir_all(d.join(".kiro/steering")).unwrap();
    std::fs::write(d.join(".kiro/steering/incident.md"), "x").unwrap();
    d
}

fn key(s: &str) -> String {
    if cfg!(windows) {
        s.to_ascii_lowercase()
    } else {
        s.to_string()
    }
}

/// The model: a stack of component keys starting at the ops root's own components.
fn model_allows(root: &[String], parts: &[&str]) -> bool {
    let mut stack: Vec<String> = root.to_vec();
    for p in parts {
        match *p {
            "." => {}
            ".." => {
                if stack.pop().is_none() {
                    return false;
                }
            }
            name => stack.push(key(name)),
        }
    }
    let allowed: [&[&str]; 2] = [&[".kiro", "specs", "grafts"], &["grafts", "ir"]];
    allowed.iter().any(|dir| {
        let mut prefix = root.to_vec();
        prefix.extend(dir.iter().map(|d| d.to_string()));
        stack.len() > prefix.len() && stack.starts_with(&prefix)
    })
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(2000))]

    #[test]
    fn confine_agrees_with_the_model(parts in proptest::collection::vec(
        proptest::sample::select(vec!["..", ".", "grafts", "ir", ".kiro", "specs", "x.json", "ops", "bin", "GRAFTS", "Ir", "settings"]), 1..9)) {
        let ops = ops_dir();
        let layout = Layout::resolve(None, None, ops.to_str(), &ops).unwrap();
        let root: Vec<String> = ops.components().filter_map(|c| match c {
            Component::Normal(s) => s.to_str().map(key),
            _ => None,
        }).collect();
        let raw = parts.join("/");
        let got = layout.confine(&raw).is_ok();
        prop_assert_eq!(got, model_allows(&root, &parts), "{}", raw);
        // Absolute spelling of the same path gives the same answer.
        let abs = ops.join(&raw);
        prop_assert_eq!(layout.confine(abs.to_str().unwrap()).is_ok(), got, "{}", abs.display());
    }
}
