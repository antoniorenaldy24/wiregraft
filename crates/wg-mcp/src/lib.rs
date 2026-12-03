//! `wg-mcp`: the `wiregraft` MCP server of the `ops/` Kiro workspace (design §10.6, REQ-K-02).
//!
//! Five tools: `ir_suggest`, `ir_validate`, `graft_verify`, `graft_activate_observe`, `graft_status`.
//! None enforces, approves, signs or revokes, and the HTTP backend can only reach the four D1
//! endpoints of `wg-api` plus its public stateless `/tier`. The server holds the D1 token and no key.
//!
//! The tier shown and checked here is the local `tier()` from `graft-ir` with the same oracles as
//! `wg-gate`; Layer 2 in `wg-controller` re-derives it and is authoritative.
#![forbid(unsafe_code)]
#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used, clippy::panic))]

pub mod backend;
pub mod server;
pub mod tools;

pub use backend::{ApiReply, Backend, HttpBackend, NoBackend};
pub use server::{Server, MAX_MESSAGE_BYTES, PROTOCOL_VERSIONS};
pub use tools::{definitions, ToolOutcome, TOOL_NAMES};
