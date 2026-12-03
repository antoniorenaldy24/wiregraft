//! Declared pointers and per-field rules (REQ-B-01, REQ-B-04, REQ-B-05, REQ-TK-03).
//!
//! Fixed-size storage, no allocation. Pointers are RFC 6901 with a depth of 1..=8 and
//! non-empty tokens of at most 64 decoded bytes, mirroring the IR constraints.

/// Maximum container depth tracked (REQ-B-04).
pub const D_MAX: u16 = 64;
/// Fixed key buffer size in bytes (REQ-B-05).
pub const KEY_MAX: usize = 64;
/// Maximum number of declared pointers (the IR allows 1..=4 transforms).
pub const MAX_TARGETS: usize = 4;
/// Maximum pointer depth, `D_ptr`.
pub const D_PTR: usize = 8;
/// Span storage capacity; `max_spans` may not exceed it (the IR caps it at 64).
pub const MAX_SPANS_CAP: usize = 64;
/// 2^53 - 1.
pub const MAX_SAFE_INT: i64 = 9_007_199_254_740_991;

/// Range rule of an integer field, from the schema's `minimum`/`maximum`/`format`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct IntRule {
    pub min: i64,
    pub max: i64,
    /// The route declares `upstream_numeric: int64_exact`: allow the full i64 range
    /// instead of |v| <= 2^53 - 1.
    pub int64_exact: bool,
}

impl Default for IntRule {
    fn default() -> Self {
        IntRule { min: i64::MIN, max: i64::MAX, int64_exact: false }
    }
}

impl IntRule {
    /// Effective inclusive bounds.
    pub fn bounds(&self) -> (i64, i64) {
        let (lo, hi) = if self.int64_exact {
            (i64::MIN, i64::MAX)
        } else {
            (MAX_SAFE_INT.saturating_neg(), MAX_SAFE_INT)
        };
        (self.min.max(lo), self.max.min(hi))
    }

    pub fn admits(&self, v: i128) -> bool {
        let (lo, hi) = self.bounds();
        v >= i128::from(lo) && v <= i128::from(hi)
    }
}

/// What a declared pointer's string token becomes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Op {
    /// `int_from_lexical`: `"25"` -> `25`.
    Int(IntRule),
    /// `bool_from_lexical` (COULD): `"true"` -> `true`, `"false"` -> `false`.
    Bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConfigError {
    /// Not an RFC 6901 pointer (must start with `/`, `~` only as `~0`/`~1`).
    BadPointer,
    /// More than `D_PTR` tokens.
    TooDeep,
    /// A decoded token is longer than `KEY_MAX` bytes.
    TokenTooLong,
    /// An empty token (`/a//b`, `/`).
    EmptyToken,
    /// The same pointer was declared twice.
    Duplicate,
    /// More than `MAX_TARGETS` pointers.
    TooManyTargets,
    /// `max_spans` is 0 or above `MAX_SPANS_CAP`.
    MaxSpans,
}

/// One declared pointer, tokens already decoded.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Target {
    tokens: [[u8; KEY_MAX]; D_PTR],
    lens: [u8; D_PTR],
    depth: u8,
    op: Op,
}

impl Target {
    const fn empty() -> Self {
        Target { tokens: [[0; KEY_MAX]; D_PTR], lens: [0; D_PTR], depth: 0, op: Op::Bool }
    }

    /// Decoded bytes of token `i` (0-based).
    pub fn token(&self, i: usize) -> Option<&[u8]> {
        let len = usize::from(*self.lens.get(i)?);
        self.tokens.get(i)?.get(..len)
    }

    /// Number of tokens, which is also the container depth that holds the target key.
    pub fn depth(&self) -> usize {
        usize::from(self.depth)
    }

    pub fn op(&self) -> Op {
        self.op
    }

    fn same_pointer(&self, other: &Target) -> bool {
        self.depth == other.depth && (0..self.depth()).all(|i| self.token(i) == other.token(i))
    }
}

/// Immutable plan configuration shared by every request of a graft.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Config {
    targets: [Target; MAX_TARGETS],
    count: usize,
    max_spans: usize,
}

impl Default for Config {
    /// No declared pointers and `max_spans = 1`: every body is `NoMatch` or a syntax outcome.
    fn default() -> Self {
        Config {
            targets: [Target::empty(), Target::empty(), Target::empty(), Target::empty()],
            count: 0,
            max_spans: 1,
        }
    }
}

impl Config {
    pub fn new(max_spans: usize) -> Result<Self, ConfigError> {
        if max_spans == 0 || max_spans > MAX_SPANS_CAP {
            return Err(ConfigError::MaxSpans);
        }
        Ok(Config {
            targets: [Target::empty(), Target::empty(), Target::empty(), Target::empty()],
            count: 0,
            max_spans,
        })
    }

    pub fn max_spans(&self) -> usize {
        self.max_spans
    }

    pub fn targets(&self) -> &[Target] {
        self.targets.get(..self.count).unwrap_or(&[])
    }

    pub fn add_int(&mut self, pointer: &str, rule: IntRule) -> Result<(), ConfigError> {
        self.add(pointer, Op::Int(rule))
    }

    pub fn add_bool(&mut self, pointer: &str) -> Result<(), ConfigError> {
        self.add(pointer, Op::Bool)
    }

    pub fn add(&mut self, pointer: &str, op: Op) -> Result<(), ConfigError> {
        let target = parse_pointer(pointer, op)?;
        if self.targets().iter().any(|t| t.same_pointer(&target)) {
            return Err(ConfigError::Duplicate);
        }
        let slot = self.targets.get_mut(self.count).ok_or(ConfigError::TooManyTargets)?;
        *slot = target;
        self.count = self.count.saturating_add(1);
        Ok(())
    }
}

fn parse_pointer(pointer: &str, op: Op) -> Result<Target, ConfigError> {
    let rest = pointer.strip_prefix('/').ok_or(ConfigError::BadPointer)?;
    let mut target = Target::empty();
    target.op = op;
    let mut depth = 0usize;
    for raw in rest.split('/') {
        if depth >= D_PTR {
            return Err(ConfigError::TooDeep);
        }
        let mut buf = [0u8; KEY_MAX];
        let mut n = 0usize;
        let mut bytes = raw.bytes();
        while let Some(b) = bytes.next() {
            let decoded = if b == b'~' {
                match bytes.next() {
                    Some(b'0') => b'~',
                    Some(b'1') => b'/',
                    _ => return Err(ConfigError::BadPointer),
                }
            } else {
                b
            };
            *buf.get_mut(n).ok_or(ConfigError::TokenTooLong)? = decoded;
            n = n.saturating_add(1);
        }
        if n == 0 {
            return Err(ConfigError::EmptyToken);
        }
        *target.tokens.get_mut(depth).ok_or(ConfigError::TooDeep)? = buf;
        *target.lens.get_mut(depth).ok_or(ConfigError::TooDeep)? = u8::try_from(n).map_err(|_| ConfigError::TokenTooLong)?;
        depth = depth.saturating_add(1);
    }
    target.depth = u8::try_from(depth).map_err(|_| ConfigError::TooDeep)?;
    Ok(target)
}
