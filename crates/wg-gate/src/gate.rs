//! The three hook modes (Appendix B.1). Every path through `decide` ends in allow or a `Block`.

use graft_ir::Tier;
use serde_json::Value;

use crate::hook::HookInput;
use crate::layout::Layout;
use crate::local::{classify, read_ir_file};

/// The one-line reason on stderr is at most this many characters.
pub const MAX_REASON_CHARS: usize = 300;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    /// `graft_activate_observe`: the IR at `ir_path` must load and its tier must not be REFUSE.
    Activate,
    /// Writes only below `ops/.kiro/specs/grafts/**` and `ops/grafts/ir/**`.
    ProtectWrite,
    /// Every shell call is blocked.
    ProtectShell,
}

impl Mode {
    pub fn parse(s: &str) -> Option<Mode> {
        match s {
            "activate" => Some(Mode::Activate),
            "protect-write" => Some(Mode::ProtectWrite),
            "protect-shell" => Some(Mode::ProtectShell),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Block {
    pub code: &'static str,
    pub detail: String,
}

impl Block {
    pub fn new(code: &'static str, detail: impl Into<String>) -> Block {
        Block { code, detail: detail.into() }
    }

    /// The single stderr line: printable ASCII only, at most `MAX_REASON_CHARS` characters.
    pub fn line(&self) -> String {
        sanitize_line(&format!("wg-gate: blocked ({}): {}", self.code, self.detail), MAX_REASON_CHARS)
    }
}

/// Replace anything but printable ASCII with `?` and cut to `max` characters.
pub fn sanitize_line(s: &str, max: usize) -> String {
    let mut out: String = s.chars().map(|c| if c == ' ' || c.is_ascii_graphic() { c } else { '?' }).take(max.saturating_add(1)).collect();
    if out.chars().count() > max {
        out = out.chars().take(max.saturating_sub(3)).collect();
        out.push_str("...");
    }
    out
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Allowed {
    Activate { tier: Tier, semantic_ir_sha256: Option<String> },
    Write { paths: usize },
}

/// Argument keys that name a file a write tool touches (any depth of `tool_input`).
pub const PATH_KEYS: [&str; 20] = [
    "path",
    "file_path",
    "filePath",
    "filepath",
    "targetFile",
    "target_file",
    "targetPath",
    "target",
    "sourcePath",
    "source_path",
    "source",
    "destinationPath",
    "destination_path",
    "destination",
    "dest",
    "newPath",
    "oldPath",
    "filename",
    "file",
    "directory",
];

/// Argument keys that hold a list of paths.
pub const PATH_LIST_KEYS: [&str; 2] = ["paths", "files"];

/// Write tools that change files the arguments do not name (codebase-wide renames).
pub const ALWAYS_BLOCKED_WRITE_TOOLS: [&str; 1] = ["semantic_rename"];

const MAX_INPUT_DEPTH: u8 = 8;

fn collect_paths(v: &Value, depth: u8, out: &mut Vec<String>) -> Result<(), Block> {
    if depth > MAX_INPUT_DEPTH {
        return Err(Block::new("BAD_INPUT", "tool arguments nest too deeply to check"));
    }
    let not_path = |k: &str| Block::new("BAD_INPUT", format!("argument {k} is not a path string"));
    match v {
        Value::Object(m) => {
            for (k, x) in m {
                if PATH_KEYS.contains(&k.as_str()) {
                    match x {
                        Value::String(s) => out.push(s.clone()),
                        Value::Null => {}
                        Value::Array(a) => {
                            for y in a {
                                out.push(y.as_str().ok_or_else(|| not_path(k))?.to_string());
                            }
                        }
                        _ => return Err(not_path(k)),
                    }
                } else if PATH_LIST_KEYS.contains(&k.as_str()) {
                    match x {
                        Value::Array(a) => {
                            for y in a {
                                match y {
                                    Value::String(s) => out.push(s.clone()),
                                    other => collect_paths(other, depth.saturating_add(1), out)?,
                                }
                            }
                        }
                        Value::Null => {}
                        _ => return Err(not_path(k)),
                    }
                } else {
                    collect_paths(x, depth.saturating_add(1), out)?;
                }
            }
            Ok(())
        }
        Value::Array(a) => a.iter().try_for_each(|x| collect_paths(x, depth.saturating_add(1), out)),
        _ => Ok(()),
    }
}

fn protect_write(input: &HookInput, layout: &Layout) -> Result<Allowed, Block> {
    let tool = input.tool_name.as_deref().unwrap_or("");
    if ALWAYS_BLOCKED_WRITE_TOOLS.contains(&tool) {
        return Err(Block::new("WRITE_DENIED", format!("{tool} edits files it does not name; denied in the ops workspace (§10.2)")));
    }
    let mut paths = Vec::new();
    collect_paths(&input.tool_input, 0, &mut paths)?;
    if paths.is_empty() {
        return Err(Block::new("NO_PATH", format!("no path argument found for write tool {}", sanitize_line(tool, 60))));
    }
    for p in &paths {
        layout.confine(p)?;
    }
    Ok(Allowed::Write { paths: paths.len() })
}

fn activate(input: &HookInput, layout: &Layout) -> Result<Allowed, Block> {
    let tool = input.tool_name.as_deref().unwrap_or("");
    if !tool.ends_with("graft_activate_observe") {
        return Err(Block::new("WRONG_TOOL", format!("--mode activate guards graft_activate_observe, not {}", sanitize_line(tool, 60))));
    }
    let args = &input.tool_input;
    let ir_path = match args.get("ir_path") {
        Some(Value::String(s)) => s.as_str(),
        Some(_) => return Err(Block::new("BAD_INPUT", "ir_path is not a string")),
        None => return Err(Block::new("NO_IR_PATH", "graft_activate_observe needs ir_path so the gate can run tier() on the IR")),
    };
    let expected = match args.get("expected_tier") {
        None | Some(Value::Null) => None,
        Some(Value::String(s)) => Some(s.as_str()),
        Some(_) => return Err(Block::new("BAD_INPUT", "expected_tier is not a string")),
    };
    let file = layout.confine(ir_path)?;
    let bytes = read_ir_file(file.path())?;
    let c = classify(&bytes, layout);
    if c.tier == Tier::Refuse {
        return Err(Block::new("TIER_C_NOT_ACTIVATABLE", format!("tier() = REFUSE: {}", c.reason.unwrap_or_default())));
    }
    if let Some(e) = expected {
        if e != c.tier.as_str() {
            return Err(Block::new("TIER_MISMATCH", format!("expected_tier {} but tier() = {}", sanitize_line(e, 20), c.tier.as_str())));
        }
    }
    Ok(Allowed::Activate { tier: c.tier, semantic_ir_sha256: c.semantic_ir_sha256 })
}

/// Decide one hook call.
pub fn decide(mode: Mode, input: &HookInput, layout: &Layout) -> Result<Allowed, Block> {
    match mode {
        Mode::ProtectShell => Err(shell_denied()),
        Mode::ProtectWrite => protect_write(input, layout),
        Mode::Activate => activate(input, layout),
    }
}

pub fn shell_denied() -> Block {
    Block::new("SHELL_DENIED", "shell commands are denied in the ops workspace (§10.2, hook 03-protect-shell)")
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn the_reason_is_one_printable_line_of_bounded_length() {
        let b = Block::new("X", format!("a\nb\r\u{2028}c{}", "z".repeat(1000)));
        let l = b.line();
        assert!(l.len() <= MAX_REASON_CHARS && l.is_ascii() && !l.contains('\n') && !l.contains('\r'));
        assert!(l.starts_with("wg-gate: blocked (X): a?b??c"));
        assert_eq!(sanitize_line("short", 10), "short");
    }

    #[test]
    fn paths_are_found_at_any_depth_and_bad_shapes_block() {
        let mut out = Vec::new();
        collect_paths(&json!({"path": "a", "edits": [{"file_path": "b"}], "paths": ["c", {"target": "d"}], "text": "not/a/path"}), 0, &mut out).unwrap();
        out.sort();
        assert_eq!(out, vec!["a", "b", "c", "d"]);
        assert!(collect_paths(&json!({"path": 3}), 0, &mut Vec::new()).is_err());
        assert!(collect_paths(&json!({"paths": "a"}), 0, &mut Vec::new()).is_err());
        let mut deep = json!("x");
        for _ in 0..20 {
            deep = json!({"n": deep});
        }
        assert!(collect_paths(&deep, 0, &mut Vec::new()).is_err());
    }

    #[test]
    fn modes_parse() {
        assert_eq!(Mode::parse("activate"), Some(Mode::Activate));
        assert_eq!(Mode::parse("protect-write"), Some(Mode::ProtectWrite));
        assert_eq!(Mode::parse("protect-shell"), Some(Mode::ProtectShell));
        assert_eq!(Mode::parse("allow"), None);
    }
}
