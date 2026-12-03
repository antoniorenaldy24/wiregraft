//! The `ops/` workspace layout: where the ops root is, which directories the agent may write, where
//! the OpenAPI specs and the policy files are.

use std::path::{Path, PathBuf};

use crate::gate::Block;
use crate::paths::{link_below, normalize_abs, resolve, Norm};

/// A directory is the ops root if it contains this file (the always-included incident steering).
pub const MARKER: &str = ".kiro/steering/incident.md";

/// Directories under the ops root the agent may write (design §10.2, Appendix B.1).
pub const ALLOWED_DIRS: [&[&str]; 2] = [&[".kiro", "specs", "grafts"], &["grafts", "ir"]];

/// OpenAPI documents (JSON) that `tier()` may use as the schema oracle, keyed by their SHA-256.
pub const OPENAPI_DIR: &str = "openapi";

#[derive(Debug, Clone)]
pub struct Layout {
    /// The workspace directory relative tool paths are resolved against.
    pub base: Norm,
    pub ops_root: Norm,
    pub policy_dir: PathBuf,
}

fn has_marker(dir: &Path) -> bool {
    MARKER.split('/').fold(dir.to_path_buf(), |p, part| p.join(part)).is_file()
}

impl Layout {
    /// `ops_root`: `--ops-root`; otherwise the workspace directory if it has the marker, or its `ops/`
    /// subdirectory if that has it. `policy_dir`: `--policy-dir`, else `<ops_root>/../policy`.
    pub fn resolve(ops_root: Option<&Path>, policy_dir: Option<&Path>, hook_cwd: Option<&str>, process_cwd: &Path) -> Result<Layout, Block> {
        let bad = |what: &str, e: crate::paths::PathError| Block::new("BAD_LAYOUT", format!("{what}: {}", e.message()));
        let cwd = normalize_abs(process_cwd).map_err(|e| bad("process working directory", e))?;
        let base = match hook_cwd {
            Some(c) if !c.is_empty() => resolve(&cwd, c).map_err(|e| bad("hook cwd", e))?,
            _ => cwd.clone(),
        };
        let root = match ops_root {
            Some(r) => {
                let text = r.to_str().ok_or_else(|| Block::new("BAD_LAYOUT", "--ops-root is not UTF-8"))?;
                let n = resolve(&cwd, text).map_err(|e| bad("--ops-root", e))?;
                if !has_marker(n.path()) {
                    return Err(Block::new("NO_OPS_ROOT", format!("--ops-root has no {MARKER}")));
                }
                n
            }
            None => {
                let sub = base.join(&["ops"]).map_err(|e| bad("ops", e))?;
                if has_marker(base.path()) {
                    base.clone()
                } else if has_marker(sub.path()) {
                    sub
                } else {
                    return Err(Block::new("NO_OPS_ROOT", format!("neither the workspace nor its ops/ has {MARKER}; pass --ops-root")));
                }
            }
        };
        let policy_dir = match policy_dir {
            Some(p) if p.is_absolute() => p.to_path_buf(),
            Some(p) => process_cwd.join(p),
            None => root.parent().unwrap_or_else(|| root.clone()).path().join("policy"),
        };
        Ok(Layout { base, ops_root: root, policy_dir })
    }

    pub fn allowed_dirs(&self) -> Vec<Norm> {
        ALLOWED_DIRS.iter().filter_map(|d| self.ops_root.join(d).ok()).collect()
    }

    pub fn openapi_dir(&self) -> PathBuf {
        self.ops_root.path().join(OPENAPI_DIR)
    }

    /// Resolve a tool path and require it to lie strictly below an allowed directory with no symlink
    /// or junction on the way from the ops root.
    pub fn confine(&self, raw: &str) -> Result<Norm, Block> {
        let shown = crate::gate::sanitize_line(raw, 120);
        let n = resolve(&self.base, raw).map_err(|e| Block::new("PATH_REFUSED", format!("{shown}: {}", e.message())))?;
        if !self.allowed_dirs().iter().any(|d| n.strictly_under(d)) {
            return Err(Block::new(
                "PATH_OUTSIDE_ALLOWED",
                format!("{shown} is outside ops/.kiro/specs/grafts/** and ops/grafts/ir/** (§10.2)"),
            ));
        }
        if link_below(&self.ops_root, &n) {
            return Err(Block::new("PATH_REFUSED", format!("{shown}: a symlink or junction lies on the way from the ops root")));
        }
        Ok(n)
    }
}
