//! Result types: syntax classes, outcome, spans and metrics (REQ-TK-02, REQ-B-04, REQ-TK-04).

use crate::config::MAX_SPANS_CAP;

/// Why input is not valid RFC 8259 JSON (REQ-TK-02.1). The first error in byte order wins.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SyntaxClass {
    /// Bytes that are not valid UTF-8, including a truncated sequence at end of input.
    InvalidUtf8,
    /// Input ended inside a value or before one started. An empty body is `Unterminated`.
    Unterminated,
    /// A non-whitespace byte after the top-level value.
    Trailing,
    /// Nesting deeper than `D_MAX`.
    Depth,
    /// Any other syntax error.
    Other,
}

/// Bypass reasons (no transform, count a metric).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Bypass {
    /// Depth exceeded `D_MAX` (`wg.depth_bypass`).
    Depth,
}

/// Reasons a request that could be parsed gets no transform.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Skip {
    /// The input is not valid JSON (other than by depth).
    Syntax(SyntaxClass),
    /// A declared pointer's key appears more than once in one object (`wg.dup_key`).
    DupKey,
    /// More matches than `max_spans`.
    SpanLimit,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Outcome {
    /// At least one span to splice out.
    Splice,
    /// Valid JSON, nothing eligible.
    NoMatch,
    Bypass(Bypass),
    Skip(Skip),
}

/// Per-request metric increments the caller adds to its counters.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Metrics {
    pub depth_bypass: u8,
    pub dup_key: u8,
    pub span_limit: u8,
}

/// Quote-byte offsets to delete: `(open_quote, close_quote)` per eligible token, ascending.
/// Unused slots are zero, so equal plans compare equal.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Spans {
    len: u8,
    items: [(usize, usize); MAX_SPANS_CAP],
}

impl Spans {
    pub(crate) const fn new() -> Self {
        Spans { len: 0, items: [(0, 0); MAX_SPANS_CAP] }
    }

    pub(crate) fn push(&mut self, span: (usize, usize)) -> bool {
        let idx = usize::from(self.len);
        match self.items.get_mut(idx) {
            Some(slot) => {
                *slot = span;
                self.len = self.len.saturating_add(1);
                true
            }
            None => false,
        }
    }

    pub fn len(&self) -> usize {
        usize::from(self.len)
    }

    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    pub fn as_slice(&self) -> &[(usize, usize)] {
        self.items.get(..usize::from(self.len)).unwrap_or(&[])
    }
}

/// Everything a caller needs after the last byte. OBSERVE and ENFORCE both read this.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Decision {
    pub syntax: Result<(), SyntaxClass>,
    pub outcome: Outcome,
    /// Non-empty only when `outcome == Outcome::Splice`.
    pub spans: Spans,
    pub metrics: Metrics,
}

impl Decision {
    /// The spans to apply: empty unless the outcome is `Splice`.
    pub fn splice_spans(&self) -> &[(usize, usize)] {
        if self.outcome == Outcome::Splice {
            self.spans.as_slice()
        } else {
            &[]
        }
    }
}

/// Body length after deleting `spans` (each removes two quote bytes). Use it to rewrite
/// `content-length` (I-3); a stale value is PBT candidate #6.
pub fn length_after_splice(original_len: usize, spans: &[(usize, usize)]) -> usize {
    original_len.saturating_sub(spans.len().saturating_mul(2))
}
