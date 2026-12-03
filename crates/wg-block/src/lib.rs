//! `wg-block`: the Block interpreter (design §5.4, §7.3-§7.6; SHOULD).
//!
//! A1 triggers (`invalid_utf8`, `json_syntax_error`) need nothing else. A2 triggers (`string_contains_nul`,
//! `json_depth_exceeds`, `body_exceeds`, `unsupported_content_encoding`) run only when the IR carries an
//! amendment signed by a configured approver; the module re-derives the tier with `graft_ir::tier`.
//!
//! The decision logic is generic over `host::Host` and runs unchanged in the host model (`tests/`) and in Envoy
//! (`wasm`, wasm32 only, on the raw ABI in `wg-abi` with the `local-reply` feature). Syntax verdicts come from
//! the `tokenizer` crate, so OBSERVE and ENFORCE share one tokenizer.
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

pub mod config;
pub mod eval;
pub mod host;
pub mod meta;
pub mod metrics;
pub mod reply;
pub mod root;
pub mod stream;

#[cfg(target_arch = "wasm32")]
mod wasm;

pub use config::{ConfigError, Limits, Mode, ModuleConfig, Trigger, MAX_BODY, MAX_BUFFERED_STREAMS, MAX_PER_SOURCE};
pub use host::Host;
pub use meta::{Bypass, Eligible};
pub use root::Root;
pub use stream::{Cap, Shared, St, Stream};
