//! Streaming JSON tokenizer and quote-splice planner for `wg-normalize`.
//!
//! - One byte-level state machine, fed chunk by chunk, with fixed-size carried state
//!   (REQ-TK-01). OBSERVE and ENFORCE use the same `Tokenizer::feed` / `finish`, so the decision
//!   and the splice spans are identical for every chunking of the same bytes (I-15, REQ-O-02).
//! - Strict RFC 8259 syntax with streaming UTF-8 validation and syntax classes (REQ-TK-02).
//! - Depth limit 64 with checked counters and per-depth bitmask frames (REQ-B-04).
//! - Keys compared after escape decoding in a 64-byte buffer; duplicate and lone-surrogate
//!   handling (REQ-B-05).
//! - Planner for `int_from_lexical` (and `bool_from_lexical`, COULD): emits exactly the two quote
//!   offsets of an eligible token (REQ-B-01, REQ-TK-03, REQ-TK-04).
//! - `compact_in_place` removes those bytes in one pass, in place (REQ-TK-05).
//!
//! No allocation, no clock, no randomness, no global state, no panics (REQ-TK-06).
#![forbid(unsafe_code)]
// Panic gate (security rules): no unwrap/expect/panic/indexing/unchecked arithmetic in library code.
#![cfg_attr(
    not(test),
    deny(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::indexing_slicing,
        clippy::arithmetic_side_effects
    )
)]

pub mod compact;
pub mod config;
pub mod decision;
pub mod scan;
mod utf8;

pub use compact::{compact_in_place, CompactError};
pub use config::{
    Config, ConfigError, IntRule, Op, Target, D_MAX, D_PTR, KEY_MAX, MAX_SAFE_INT, MAX_SPANS_CAP, MAX_TARGETS,
};
pub use decision::{
    length_after_splice, Bypass, Decision, Metrics, Outcome, Skip, Spans, SyntaxClass,
};
pub use scan::{plan, Tokenizer};

/// Plan and splice a buffered body in place (the ENFORCE path). Returns the decision and the new
/// body length; the caller truncates the buffer to it and rewrites `content-length` (I-3).
pub fn normalize_in_place(cfg: &Config, body: &mut [u8]) -> Result<(Decision, usize), CompactError> {
    let decision = plan(cfg, body);
    let new_len = compact_in_place(body, decision.splice_spans())?;
    Ok((decision, new_len))
}
