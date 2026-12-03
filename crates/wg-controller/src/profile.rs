//! Profiles and thresholds (design §8.6, §6.6; REQ-CT-14) and the Wasm `failure_policy` (task 14).

use graft_ir::Tier;
use serde::{Deserialize, Serialize};

use crate::types::Mode;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProfileName {
    Demo,
    Production,
}

impl ProfileName {
    pub fn as_str(self) -> &'static str {
        match self {
            ProfileName::Demo => "demo",
            ProfileName::Production => "production",
        }
    }
}

/// Every threshold the controller applies. Loaded once; recorded in every promotion record.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Profile {
    pub name: ProfileName,
    /// Dry-run minimum window, seconds.
    pub t_min_s: u64,
    /// `would_act_decided` minimum.
    pub v_min: u64,
    /// `requests_seen` minimum.
    pub s_min: u64,
    /// `accepted_not_acted` minimum.
    pub h_min: u64,
    /// At least this many distinct client sources (production: 2).
    pub min_distinct_sources: u64,
    /// `(undetermined + aborted) / requests_seen` above this many per mille is `EVIDENCE_INVALID`.
    pub max_undetermined_per_mille: u64,
    pub ttl_s: u64,
    pub max_renewals: u32,
    pub canary_interval_s: u64,
    /// Equals the tap's `max_buffered_rx_bytes` (§7.2).
    pub max_body: usize,
    pub n_iid: u64,
    /// Human approvers required for A2.
    pub a2_approvers: u32,
    pub traffic_label: &'static str,
    /// How long an approval stays usable after its `ts`. Not in the §8.6 table: a controller parameter.
    pub approval_ttl_s: u64,
}

pub const DEMO: Profile = Profile {
    name: ProfileName::Demo,
    t_min_s: 20,
    v_min: 30,
    s_min: 150,
    h_min: 100,
    min_distinct_sources: 0,
    max_undetermined_per_mille: 20,
    ttl_s: 24 * 3600,
    max_renewals: 2,
    canary_interval_s: 5,
    max_body: 262_144,
    n_iid: 10_000,
    a2_approvers: 1,
    traffic_label: "synthetic",
    approval_ttl_s: 600,
};

/// [ROADMAP] values from §8.6. `MAX_BODY` is per route in production; the demo value is the default.
pub const PRODUCTION: Profile = Profile {
    name: ProfileName::Production,
    t_min_s: 600,
    v_min: 200,
    s_min: 1_000,
    h_min: 500,
    min_distinct_sources: 2,
    max_undetermined_per_mille: 20,
    ttl_s: 24 * 3600,
    max_renewals: 2,
    canary_interval_s: 5,
    max_body: 262_144,
    n_iid: 100_000,
    a2_approvers: 2,
    traffic_label: "live",
    approval_ttl_s: 600,
};

pub fn profile(name: ProfileName) -> &'static Profile {
    match name {
        ProfileName::Demo => &DEMO,
        ProfileName::Production => &PRODUCTION,
    }
}

/// Envoy Wasm `failure_policy`. Only `FAIL_OPEN` is used: `fail_open` (deprecated) and `FAIL_RELOAD`
/// are not, and `FAIL_CLOSED` would turn a VM failure into a 503 (never 503 by default, §7.4).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FailurePolicy {
    FailOpen,
}

impl FailurePolicy {
    pub fn as_str(self) -> &'static str {
        match self {
            FailurePolicy::FailOpen => "FAIL_OPEN",
        }
    }
}

/// `failure_policy` derived from the computed tier and the mode, never read from the IR (task 14).
///
/// Every demo mode is `FAIL_OPEN`. The production rows of §7.6 were not in the files this crate was built
/// from; `FAIL_OPEN` is the only value the security rules allow, so production uses it too
/// `[VERIFY-BUILD: confirm against §7.6]`. A REFUSE tier has no policy because it is never pushed.
pub fn failure_policy(tier: Tier, mode: Mode, _profile: ProfileName) -> Option<FailurePolicy> {
    match (tier, mode) {
        (Tier::Refuse, _) => None,
        (Tier::Normalize | Tier::Block, Mode::Off | Mode::Observe | Mode::Enforce) => Some(FailurePolicy::FailOpen),
    }
}
