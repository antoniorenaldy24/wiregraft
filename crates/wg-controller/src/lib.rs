//! wg-controller (D3a) and wg-api (D3b), design §4.1, §4.3–§4.5, §6.6–§6.8, §8, §9.2–§9.4.
//!
//! - D3a `wg-controller`: Layer 2 (checks 1–11), ECDS push and WORKERS_READY, rollback, ungraft/unload,
//!   reconnect, stats scraper with latching, promotion records, canary prober and breaker, approvals,
//!   revocation watcher, hash-chained ledger (ledger key ≠ verifier key), tap receiver with a RAM ring,
//!   typed features and the incident engine, retire probe. Unix sockets only; no internet listener.
//! - D3b `wg-api`: the §8.4 endpoints, D1 token binding, rate limits, SSE, sandbox rooms, `/tier`, the
//!   audit log. No keys; a fixed-schema RPC to the controller.
//!
//! The data plane is behind traits (`controller::Plane`), so every rule runs on a host against
//! `sim::SimEnvoy`. What needs the real Envoy, verifier and containers is marked `[VERIFY-BUILD]`.
//!
//! Panic gate: no `unwrap`, `expect` or `panic!` in library code; no `HashMap`/`HashSet` (clippy.toml).
#![forbid(unsafe_code)]
#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used, clippy::panic))]

pub mod api;
pub mod approval;
pub mod audit;
pub mod canary;
pub mod canon;
pub mod certs;
pub mod controller;
pub mod demo;
pub mod ecds;
pub mod envoy;
pub mod error;
pub mod events;
pub mod fixtures;
pub mod gate;
pub mod http;
pub mod incident;
pub mod kpi;
pub mod ledger;
pub mod live;
pub mod plugin;
pub mod policyfile;
pub mod profile;
pub mod promotion;
pub mod rpc;
pub mod sim;
pub mod stats;
pub mod tap;
pub mod time;
pub mod types;
pub mod vectors;

pub use error::Reject;
