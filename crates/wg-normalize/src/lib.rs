//! `wg-normalize`: the Normalize interpreter (design §5.6, §7.3-§7.9).
//!
//! Host-independent logic (`config`, `meta`, `metrics`, `stream`, `root`) is generic over `host::Host`
//! and runs unchanged in the host model (`tests/`) and in Envoy (`wasm`, wasm32 only, on the raw ABI in
//! `wg-abi`). Streaming tokenization, planning and compaction come from the `tokenizer` crate; the IR
//! comes from `graft-ir`.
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
pub mod host;
pub mod meta;
pub mod metrics;
pub mod root;
pub mod stream;

#[cfg(target_arch = "wasm32")]
mod wasm;

pub use config::{ConfigError, Limits, Mode, ModuleConfig, MAX_BODY, MAX_BUFFERED_STREAMS, MAX_PER_SOURCE};
pub use host::Host;
pub use meta::{Bypass, Eligible};
pub use root::Root;
pub use stream::{Cap, Shared, St, Stream, ACTION_HEADER};
