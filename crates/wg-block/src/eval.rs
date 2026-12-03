//! Trigger evaluation (design §5.4). Pure functions over evidence gathered from the body, shared by the
//! buffered ENFORCE path and the streaming OBSERVE path so both reach the same decision (I-15).

use tokenizer::SyntaxClass;

use crate::config::Trigger;

/// Streaming nesting-depth counter, aware of strings and escapes. Counts the nesting of `{` and `[` outside
/// strings whether or not the document is valid, so `json_depth_exceeds(n)` is independent of chunking.
#[derive(Debug, Clone, Copy, Default)]
pub struct DepthScan {
    in_string: bool,
    escaped: bool,
    depth: u32,
    max: u32,
}

impl DepthScan {
    pub fn new() -> Self {
        DepthScan::default()
    }

    pub fn feed(&mut self, chunk: &[u8]) {
        for &b in chunk {
            if self.in_string {
                if self.escaped {
                    self.escaped = false;
                } else if b == b'\\' {
                    self.escaped = true;
                } else if b == b'"' {
                    self.in_string = false;
                }
                continue;
            }
            match b {
                b'"' => self.in_string = true,
                b'{' | b'[' => {
                    self.depth = self.depth.saturating_add(1);
                    self.max = self.max.max(self.depth);
                }
                b'}' | b']' => self.depth = self.depth.saturating_sub(1),
                _ => {}
            }
        }
    }

    /// Deepest nesting seen so far.
    pub fn max_depth(&self) -> u32 {
        self.max
    }
}

/// True when the decoded string at `pointer` contains U+0000 (so `\u0000` counts). Invalid JSON never fires:
/// the syntax triggers own that case.
pub fn nul_at_pointer(body: &[u8], pointer: &str) -> bool {
    serde_json::from_slice::<serde_json::Value>(body)
        .ok()
        .and_then(|v| v.pointer(pointer).and_then(|s| s.as_str().map(|s| s.contains('\0'))))
        .unwrap_or(false)
}

/// What was learned about one request body.
#[derive(Debug, Clone, Copy)]
pub struct Evidence<'a> {
    /// Tokenizer verdict (only meaningful for the A1 triggers).
    pub syntax: Result<(), SyntaxClass>,
    pub max_depth: u32,
    /// Body bytes seen.
    pub total: usize,
    /// The body, when the trigger needs decoded content (`string_contains_nul`).
    pub body: Option<&'a [u8]>,
    /// The request carried a `content-encoding` header.
    pub encoded: bool,
    /// The route requires a body: an empty body is then a `json_syntax_error`.
    pub requires_body: bool,
}

/// Does `trigger` fire on this evidence?
pub fn fires(trigger: &Trigger, ev: &Evidence<'_>) -> bool {
    match trigger {
        Trigger::InvalidUtf8 => ev.syntax == Err(SyntaxClass::InvalidUtf8),
        // Strict RFC 8259: bad UTF-8 is also bad JSON. Too deep is a valid document the contract limits (A2).
        Trigger::JsonSyntaxError => {
            if ev.total == 0 && !ev.requires_body {
                return false;
            }
            matches!(ev.syntax, Err(c) if c != SyntaxClass::Depth)
        }
        Trigger::StringContainsNul(pointer) => ev.body.is_some_and(|b| nul_at_pointer(b, pointer)),
        Trigger::JsonDepthExceeds(n) => ev.max_depth > *n,
        Trigger::BodyExceeds(n) => ev.total > *n,
        Trigger::UnsupportedContentEncoding => ev.encoded,
    }
}
