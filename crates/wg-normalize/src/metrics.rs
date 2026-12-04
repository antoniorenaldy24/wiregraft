//! Metrics with flat names (REQ-N-09; design §7.9). Tags (`slot`, `graft`, `mode`) are extracted by the
//! Envoy `stats_tags` rules in `stats_tags.yaml`, so the names defined here never embed them.
//!
//! Envoy publishes them as `wasmcustom.<name>`; `wg-controller` reads exactly these names
//! (`crates/wg-controller/src/envoy.rs`, checked by `crates/wg-controller/tests/plugin_contract.rs`).
//! The dry-run counters below are what the promotion rule needs (design §6.6): every OBSERVE stream that
//! is classified counts once in `wg.requests_seen` and once in exactly one of `wg.decisions`,
//! `wg.undetermined` or `wg.aborted`.

use wg_abi::{LogLevel, MetricId, MetricKind};

use crate::host::Host;

pub const ON_CONFIGURE: &str = "wg.on_configure";
pub const DECISIONS: &str = "wg.decisions";
pub const ACTED: &str = "wg.acted";
pub const WOULD_ACT: &str = "wg.would_act";
pub const VETOES: &str = "wg.vetoes";
pub const UNDETERMINED: &str = "wg.undetermined";
pub const ABORTED: &str = "wg.aborted";
/// OBSERVE streams classified at stream end (decided, undetermined or aborted).
pub const REQUESTS_SEEN: &str = "wg.requests_seen";
/// OBSERVE decided streams the graft would not act on whose upstream answer was Accepted (2xx, not in F).
pub const ACCEPTED_NOT_ACTED: &str = "wg.accepted_not_acted";
/// ENFORCE: the graft acted and the upstream still answered with a status in F (alert only).
pub const ACTED_UPSTREAM_REJECTED: &str = "wg.acted_upstream_rejected";
/// `wg.accepted_not_acted` split by the IR's media type: `HEALTHY[i]` counts `media_types[i]`.
/// Letters instead of digits keep the names flat (`[a-z_]`, `stats_tags.yaml`).
pub const HEALTHY: [&str; 4] = ["wg.healthy_mt_a", "wg.healthy_mt_b", "wg.healthy_mt_c", "wg.healthy_mt_d"];
pub const OVERFLOW_BYPASS: &str = "wg.overflow_bypass";
pub const CAP_BYPASS: &str = "wg.cap_bypass";
pub const DEPTH_BYPASS: &str = "wg.depth_bypass";
pub const DUP_KEY: &str = "wg.dup_key";
/// Not in the §7.9 table: counts REQ-TK-04.1 ("increment a metric") when `max_spans` is exceeded.
pub const SPAN_LIMIT: &str = "wg.span_limit";
pub const EXPIRED: &str = "wg.expired";
pub const BUFFERED_STREAMS: &str = "wg.buffered_streams";

/// Every metric this module defines, with its kind.
pub const ALL: [(&str, MetricKind); 21] = [
    (ON_CONFIGURE, MetricKind::Counter),
    (DECISIONS, MetricKind::Counter),
    (ACTED, MetricKind::Counter),
    (WOULD_ACT, MetricKind::Counter),
    (VETOES, MetricKind::Counter),
    (UNDETERMINED, MetricKind::Counter),
    (ABORTED, MetricKind::Counter),
    (REQUESTS_SEEN, MetricKind::Counter),
    (ACCEPTED_NOT_ACTED, MetricKind::Counter),
    (ACTED_UPSTREAM_REJECTED, MetricKind::Counter),
    (HEALTHY[0], MetricKind::Counter),
    (HEALTHY[1], MetricKind::Counter),
    (HEALTHY[2], MetricKind::Counter),
    (HEALTHY[3], MetricKind::Counter),
    (OVERFLOW_BYPASS, MetricKind::Counter),
    (CAP_BYPASS, MetricKind::Counter),
    (DEPTH_BYPASS, MetricKind::Counter),
    (DUP_KEY, MetricKind::Counter),
    (SPAN_LIMIT, MetricKind::Counter),
    (EXPIRED, MetricKind::Counter),
    (BUFFERED_STREAMS, MetricKind::Gauge),
];

#[derive(Debug, Clone, Copy, Default)]
pub struct MetricIds {
    pub on_configure: Option<MetricId>,
    pub decisions: Option<MetricId>,
    pub acted: Option<MetricId>,
    pub would_act: Option<MetricId>,
    pub vetoes: Option<MetricId>,
    pub undetermined: Option<MetricId>,
    pub aborted: Option<MetricId>,
    pub requests_seen: Option<MetricId>,
    pub accepted_not_acted: Option<MetricId>,
    pub acted_upstream_rejected: Option<MetricId>,
    pub healthy: [Option<MetricId>; 4],
    pub overflow_bypass: Option<MetricId>,
    pub cap_bypass: Option<MetricId>,
    pub depth_bypass: Option<MetricId>,
    pub dup_key: Option<MetricId>,
    pub span_limit: Option<MetricId>,
    pub expired: Option<MetricId>,
    pub buffered_streams: Option<MetricId>,
}

impl MetricIds {
    /// The healthy counter of media type `index` (an index beyond the IR's 4 media types has none).
    pub fn healthy_for(&self, index: usize) -> Option<MetricId> {
        self.healthy.get(index).copied().flatten()
    }
}

/// Define every metric once per root context. A metric the host refuses stays `None` and is skipped.
pub fn define<H: Host>(host: &H) -> MetricIds {
    let get = |name: &str, kind: MetricKind| match host.define_metric(kind, name) {
        Ok(id) => Some(id),
        Err(_) => {
            host.log(LogLevel::Warn, "wg-normalize: could not define a metric");
            None
        }
    };
    MetricIds {
        on_configure: get(ON_CONFIGURE, MetricKind::Counter),
        decisions: get(DECISIONS, MetricKind::Counter),
        acted: get(ACTED, MetricKind::Counter),
        would_act: get(WOULD_ACT, MetricKind::Counter),
        vetoes: get(VETOES, MetricKind::Counter),
        undetermined: get(UNDETERMINED, MetricKind::Counter),
        aborted: get(ABORTED, MetricKind::Counter),
        requests_seen: get(REQUESTS_SEEN, MetricKind::Counter),
        accepted_not_acted: get(ACCEPTED_NOT_ACTED, MetricKind::Counter),
        acted_upstream_rejected: get(ACTED_UPSTREAM_REJECTED, MetricKind::Counter),
        healthy: HEALTHY.map(|name| get(name, MetricKind::Counter)),
        overflow_bypass: get(OVERFLOW_BYPASS, MetricKind::Counter),
        cap_bypass: get(CAP_BYPASS, MetricKind::Counter),
        depth_bypass: get(DEPTH_BYPASS, MetricKind::Counter),
        dup_key: get(DUP_KEY, MetricKind::Counter),
        span_limit: get(SPAN_LIMIT, MetricKind::Counter),
        expired: get(EXPIRED, MetricKind::Counter),
        buffered_streams: get(BUFFERED_STREAMS, MetricKind::Gauge),
    }
}

/// Add `delta` to a metric if it was defined.
pub fn bump<H: Host>(host: &H, id: Option<MetricId>, delta: i64) {
    if let Some(id) = id {
        host.increment_metric(id, delta);
    }
}

/// Accepted as the dry run counts it: a 2xx status that is not in the failure set F. The interpreter sees
/// only the status; the verifier's response-schema part of "Accepted" (§6.5) is not checked here.
pub fn accepted(status: u16, failure_statuses: &[u16]) -> bool {
    (200..=299).contains(&status) && !failure_statuses.contains(&status)
}
