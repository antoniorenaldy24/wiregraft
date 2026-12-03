//! Lexical path normalization and confinement.
//!
//! Paths from tool arguments are resolved without touching the filesystem: `.` is dropped, `..` pops
//! one component and may never climb above the filesystem root. Names Windows would rewrite (trailing
//! dot or space, `:` streams, reserved characters) are refused, and on other platforms a backslash is
//! refused, so the lexical answer is the answer the OS gives. Comparison keys are ASCII-lowercased on
//! Windows, where the file system is case-insensitive. A symlink (or junction) between the ops root
//! and the target makes the lexical answer untrustworthy, so it is reported and the caller blocks.

use std::io::ErrorKind;
use std::path::{Component, Path, PathBuf, Prefix};

/// Why a path was refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PathError {
    Empty,
    Nul,
    Backslash,
    NotUtf8,
    BadName,
    NotAbsolute,
    DriveOrRootRelative,
    UnsupportedPrefix,
    EscapesRoot,
}

impl PathError {
    pub fn message(self) -> &'static str {
        match self {
            PathError::Empty => "empty path",
            PathError::Nul => "NUL byte in path",
            PathError::Backslash => "backslash in a path on a platform where it is not a separator",
            PathError::NotUtf8 => "path is not UTF-8",
            PathError::BadName => "path component the OS would rewrite or reject (control character, reserved character, trailing dot or space)",
            PathError::NotAbsolute => "base directory is not absolute",
            PathError::DriveOrRootRelative => "drive-relative or root-relative path",
            PathError::UnsupportedPrefix => "unsupported path prefix (only drive letters)",
            PathError::EscapesRoot => "`..` climbs above the filesystem root",
        }
    }
}

/// A normalized absolute path: root keys, component keys (for comparison) and the path itself.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Norm {
    root: Vec<String>,
    keys: Vec<String>,
    names: Vec<String>,
    path: PathBuf,
}

impl Norm {
    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn depth(&self) -> usize {
        self.keys.len()
    }

    /// `self` is `dir` or lies below it.
    pub fn starts_with(&self, dir: &Norm) -> bool {
        self.root == dir.root && self.keys.len() >= dir.keys.len() && self.keys.iter().zip(dir.keys.iter()).all(|(a, b)| a == b)
    }

    /// `self` lies strictly below `dir`.
    pub fn strictly_under(&self, dir: &Norm) -> bool {
        self.keys.len() > dir.keys.len() && self.starts_with(dir)
    }

    /// `self` with plain relative components appended (each must be a valid name).
    pub fn join(&self, rel: &[&str]) -> Result<Norm, PathError> {
        let mut n = self.clone();
        for part in rel {
            check_name(part)?;
            n.keys.push(key_of(part));
            n.names.push((*part).to_string());
            n.path.push(part);
        }
        Ok(n)
    }

    /// The lexical parent, if any.
    pub fn parent(&self) -> Option<Norm> {
        let mut n = self.clone();
        n.keys.pop()?;
        n.names.pop();
        n.path.pop();
        Some(n)
    }

    /// Display form with `/` separators (for messages; never used for access).
    pub fn display(&self) -> String {
        let mut s: String = self.root.iter().filter(|r| r.as_str() != "/").cloned().collect();
        s.push('/');
        s.push_str(&self.names.join("/"));
        s
    }
}

fn key_of(name: &str) -> String {
    if cfg!(windows) {
        name.to_ascii_lowercase()
    } else {
        name.to_string()
    }
}

fn check_name(name: &str) -> Result<(), PathError> {
    if name.is_empty() || name == "." || name == ".." {
        return Err(PathError::BadName);
    }
    if name.chars().any(|c| c.is_control()) {
        return Err(PathError::BadName);
    }
    if name.contains('/') || name.contains('\0') {
        return Err(PathError::BadName);
    }
    if cfg!(windows) && (name.contains(['<', '>', ':', '"', '|', '?', '*', '\\']) || name.ends_with('.') || name.ends_with(' ')) {
        return Err(PathError::BadName);
    }
    Ok(())
}

/// Normalize an absolute path.
pub fn normalize_abs(p: &Path) -> Result<Norm, PathError> {
    let mut root = Vec::new();
    let mut path = PathBuf::new();
    let mut keys: Vec<String> = Vec::new();
    let mut names: Vec<String> = Vec::new();
    let mut seen_root = false;
    let mut seen_prefix = false;
    for c in p.components() {
        match c {
            Component::Prefix(pre) => {
                match pre.kind() {
                    Prefix::Disk(letter) => root.push(format!("{}:", char::from(letter).to_ascii_lowercase())),
                    _ => return Err(PathError::UnsupportedPrefix),
                }
                seen_prefix = true;
                path.push(pre.as_os_str());
            }
            Component::RootDir => {
                seen_root = true;
                root.push("/".to_string());
                path.push(c.as_os_str());
            }
            Component::CurDir => {}
            Component::ParentDir => {
                if keys.pop().is_none() {
                    return Err(PathError::EscapesRoot);
                }
                names.pop();
            }
            Component::Normal(s) => {
                let s = s.to_str().ok_or(PathError::NotUtf8)?;
                check_name(s)?;
                keys.push(key_of(s));
                names.push(s.to_string());
            }
        }
    }
    if !seen_root || (cfg!(windows) && !seen_prefix) {
        return Err(PathError::NotAbsolute);
    }
    for n in &names {
        path.push(n);
    }
    Ok(Norm { root, keys, names, path })
}

/// Resolve `raw` (absolute, or relative to `base`) lexically.
pub fn resolve(base: &Norm, raw: &str) -> Result<Norm, PathError> {
    if raw.is_empty() {
        return Err(PathError::Empty);
    }
    if raw.contains('\0') {
        return Err(PathError::Nul);
    }
    if !cfg!(windows) && raw.contains('\\') {
        return Err(PathError::Backslash);
    }
    let p = Path::new(raw);
    if p.is_absolute() {
        return normalize_abs(p);
    }
    let has_prefix = p.components().any(|c| matches!(c, Component::Prefix(_)));
    if p.has_root() || has_prefix {
        return Err(PathError::DriveOrRootRelative);
    }
    normalize_abs(&base.path.join(p))
}

/// Is any existing component strictly below `top`, on the way to `target`, a symlink or junction?
/// Errors other than "not found" count as yes (fail closed).
pub fn link_below(top: &Norm, target: &Norm) -> bool {
    if !target.starts_with(top) {
        return true;
    }
    let mut p = top.path.clone();
    for name in target.names.iter().skip(top.names.len()) {
        p.push(name);
        match std::fs::symlink_metadata(&p) {
            Ok(m) => {
                if m.file_type().is_symlink() {
                    return true;
                }
            }
            Err(e) if e.kind() == ErrorKind::NotFound => return false,
            Err(_) => return true,
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    fn base() -> Norm {
        let b = if cfg!(windows) { r"C:\ws\ops" } else { "/ws/ops" };
        normalize_abs(Path::new(b)).unwrap()
    }

    #[test]
    fn dot_and_dotdot_resolve_lexically() {
        let b = base();
        let n = resolve(&b, "grafts/./ir/../ir/x.json").unwrap();
        assert_eq!(n, b.join(&["grafts", "ir", "x.json"]).unwrap());
        assert!(n.strictly_under(&b.join(&["grafts", "ir"]).unwrap()));
        let up = resolve(&b, "../x").unwrap();
        assert!(!up.starts_with(&b));
        assert_eq!(resolve(&b, "../../../../../../x").unwrap_err(), PathError::EscapesRoot);
    }

    #[test]
    fn odd_inputs_are_refused() {
        let b = base();
        assert_eq!(resolve(&b, "").unwrap_err(), PathError::Empty);
        assert_eq!(resolve(&b, "a\0b").unwrap_err(), PathError::Nul);
        assert_eq!(resolve(&b, "grafts/ir/\u{7}x").unwrap_err(), PathError::BadName);
        if cfg!(windows) {
            assert_eq!(resolve(&b, r"\x").unwrap_err(), PathError::DriveOrRootRelative);
            assert_eq!(resolve(&b, "C:x").unwrap_err(), PathError::DriveOrRootRelative);
            assert_eq!(resolve(&b, "grafts/ir/.. ./x").unwrap_err(), PathError::BadName);
            assert_eq!(resolve(&b, "grafts/ir/x.json:stream").unwrap_err(), PathError::BadName);
            assert_eq!(resolve(&b, r"\\?\C:\ws\ops\grafts\ir\x").unwrap_err(), PathError::UnsupportedPrefix);
            // Case-insensitive keys: the same directory.
            assert!(resolve(&b, r"C:\WS\OPS\GRAFTS\IR\x").unwrap().strictly_under(&b.join(&["grafts", "ir"]).unwrap()));
        } else {
            assert_eq!(resolve(&b, r"grafts\ir\x").unwrap_err(), PathError::Backslash);
            assert!(!resolve(&b, "/WS/OPS/grafts/ir/x").unwrap().starts_with(&b));
        }
    }

    #[test]
    fn strictly_under_excludes_the_directory_itself_and_siblings() {
        let b = base();
        let dir = b.join(&["grafts", "ir"]).unwrap();
        assert!(!dir.strictly_under(&dir));
        assert!(!b.join(&["grafts", "irx", "a"]).unwrap().starts_with(&dir));
        assert!(!b.join(&["grafts"]).unwrap().starts_with(&dir));
    }
}
