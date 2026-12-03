//! `wg-gate`: the Layer 1 hook gate of the `ops/` Kiro workspace (design §10.3, Appendix B.1).
//!
//! Kiro runs `bin/wg-gate --mode <mode>` as a `PreToolUse` command hook and writes the hook JSON
//! (`tool_name`, `tool_input`, `cwd`, ...) on stdin. Exit 0 allows the call; exit 2 blocks it with a
//! one-line reason on stderr. Every internal error is a block (fail closed).
//!
//! Layer 1 is advisory. The authoritative checks are Layer 2 in `wg-controller` (checks 1-11); this
//! gate only stops the agent early, with the same `tier()` the controller re-derives.
//!
//! The library is shared with `wg-mcp`: the ops layout, path confinement and the local tier.
#![forbid(unsafe_code)]
#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::indexing_slicing))]

pub mod gate;
pub mod hook;
pub mod layout;
pub mod local;
pub mod paths;

pub use gate::{decide, Allowed, Block, Mode};
pub use hook::{parse_hook, HookInput, MAX_STDIN_BYTES};
pub use layout::{Layout, ALLOWED_DIRS, MARKER};
pub use local::{classify, Classified, SchemaSource};
