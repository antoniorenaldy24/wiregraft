//! wg-verifier (D2): request intake, generators, invariant checks, differential, DSSE certificates,
//! certificate cache, canary scan and oracle mutation testing (design §4.2, §6).
//!
//! What runs here and what does not: every check is written against the `Pipeline` and `BackendPair`
//! traits. This crate ships native models of Envoy plus the filter (`model`) and of a backend. The
//! Envoy-vs-Envoy differential (GO-2), the real-backend differential (GO-1) and the container (GO-9)
//! need the real processes and are `[VERIFY-BUILD]` until a GO run connects implementations of the
//! traits to them. The verification evidence produced against the native model says so in its labels.
//!
//! Panic gate: no `unwrap`, `expect` or `panic!` in library code; no `HashMap`; no `std::time`
//! (timestamps are parameters).
#![forbid(unsafe_code)]
#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used, clippy::panic))]

pub mod backend;
pub mod cache;
pub mod canary;
pub mod cert;
pub mod checks;
pub mod custody;
pub mod dsse;
pub mod error;
pub mod evidence;
pub mod fixtures;
pub mod gen;
pub mod interp;
pub mod intake;
pub mod model;
pub mod mutants;
pub mod pipeline;
pub mod policy;
pub mod rng;
pub mod schema;

pub use error::VerifyError;
