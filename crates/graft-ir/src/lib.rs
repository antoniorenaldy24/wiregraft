//! WireGraft graft IR (`wiregraft.ir.v2`): strict loader, validator, RFC 8785
//! canonicalizer, `semantic_ir_sha256`, the pure `tier()` function and the
//! behavior sentence. One crate, one version, used by `wg-gate`, `wg-api`, the
//! verifier and the controller (REQ-C-01.4).
//!
//! Deterministic by construction: no clock, no randomness, no I/O, no global
//! state, no `HashMap` (its hasher is randomly seeded).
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

mod generated {
    #![allow(
        clippy::all,
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::indexing_slicing,
        clippy::arithmetic_side_effects,
        dead_code,
        unused_imports
    )]
    include!(concat!(env!("OUT_DIR"), "/graft_ir_types.rs"));
}

pub mod amendment;
pub mod error;
pub mod hash;
pub mod jcs;
pub mod json;
pub mod loader;
pub mod sentence;
pub mod tables;
pub mod tier;
pub mod types;
pub mod validate;

pub use amendment::{
    amendment_message, verify_amendment, AmendmentVerifier, Ed25519Registry, RejectAllAmendments, AMENDMENT_DOMAIN,
};
pub use error::IrError;
pub use hash::{
    canonical_bytes, ir_value, reject_empty_digest, renewal_key, semantic_ir, semantic_ir_jcs, semantic_ir_sha256,
    sha256_hex, RenewalKey,
};
pub use jcs::to_jcs;
pub use json::{parse_strict, MAX_IR_BYTES, MAX_IR_DEPTH};
pub use loader::{canonicalize, from_value, load, to_canonical_json};
pub use sentence::behavior_sentence;
pub use tables::{block_entry, normalize_entry, BlockEntry, JsonType, NormalizeEntry, BLOCK_TABLE, NORMALIZE_TABLE};
pub use tier::{
    tier, tier_bytes, tier_value, NoSchema, SchemaOracle, StaticSchema, Tier, TierContext, MAX_TRANSFORMS,
};
pub use types::{
    Action, GraftIr, IrVersion, Method, Policy, PolicyContentEncoding, PolicyOverflow, PolicySignedRequests,
    RouteScope, SchemaAmendment, Transform, TransformOp, Trigger, TriggerGroup, TriggerKind,
};
pub use validate::{validate, D_PTR, EMPTY_SHA256_HEX, IR_VERSION};
