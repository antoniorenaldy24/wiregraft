//! The hook JSON Kiro writes on stdin: `{hook_event_name, cwd, session_id, tool_name, tool_input}`.

use serde_json::{Map, Value};

use crate::gate::Block;

/// stdin is read up to this many bytes; more is a block.
pub const MAX_STDIN_BYTES: usize = 1 << 20;

#[derive(Debug, Clone, PartialEq)]
pub struct HookInput {
    pub event: Option<String>,
    pub tool_name: Option<String>,
    /// The tool arguments (an object, or `{}` when absent). A JSON string is decoded once.
    pub tool_input: Value,
    pub cwd: Option<String>,
}

fn opt_string(obj: &Map<String, Value>, key: &str) -> Result<Option<String>, Block> {
    match obj.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s)) => Ok(Some(s.clone())),
        Some(_) => Err(Block::new("BAD_INPUT", format!("hook field {key} is not a string"))),
    }
}

pub fn parse_hook(bytes: &[u8]) -> Result<HookInput, Block> {
    if bytes.len() > MAX_STDIN_BYTES {
        return Err(Block::new("INPUT_TOO_LARGE", "hook input over 1 MiB"));
    }
    if bytes.iter().all(u8::is_ascii_whitespace) {
        return Err(Block::new("NO_INPUT", "no hook JSON on stdin"));
    }
    let v: Value = serde_json::from_slice(bytes).map_err(|e| Block::new("BAD_INPUT", format!("hook input is not JSON: {e}")))?;
    let obj = v.as_object().ok_or_else(|| Block::new("BAD_INPUT", "hook input is not a JSON object"))?;
    let event = opt_string(obj, "hook_event_name")?;
    if let Some(e) = &event {
        if e != "PreToolUse" {
            return Err(Block::new("WRONG_EVENT", format!("wg-gate runs on PreToolUse only, not {}", crate::gate::sanitize_line(e, 40))));
        }
    }
    let tool_input = match obj.get("tool_input") {
        None | Some(Value::Null) => Value::Object(Map::new()),
        Some(Value::String(s)) => serde_json::from_str(s).unwrap_or_else(|_| Value::String(s.clone())),
        Some(other) => other.clone(),
    };
    Ok(HookInput { event, tool_name: opt_string(obj, "tool_name")?, tool_input, cwd: opt_string(obj, "cwd")? })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn parses_the_documented_shape() {
        let h = parse_hook(br#"{"hook_event_name":"PreToolUse","cwd":"/w","session_id":"s","tool_name":"fs_write","tool_input":{"path":"a"}}"#).unwrap();
        assert_eq!(h.tool_name.as_deref(), Some("fs_write"));
        assert_eq!(h.tool_input, json!({"path": "a"}));
        assert_eq!(h.cwd.as_deref(), Some("/w"));
        let h = parse_hook(br#"{"tool_name":"x","tool_input":"{\"path\":\"b\"}"}"#).unwrap();
        assert_eq!(h.tool_input, json!({"path": "b"}));
    }

    #[test]
    fn anything_else_blocks() {
        for bad in [&b""[..], b"  \n", b"[]", b"{", br#"{"tool_name":3}"#, br#"{"hook_event_name":"PostToolUse"}"#] {
            assert!(parse_hook(bad).is_err(), "{:?}", String::from_utf8_lossy(bad));
        }
        assert_eq!(parse_hook(&vec![b' '; MAX_STDIN_BYTES + 1]).unwrap_err().code, "INPUT_TOO_LARGE");
    }
}
