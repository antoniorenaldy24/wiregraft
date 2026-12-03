//! Metrics with flat names, the same set as wg-normalize (REQ-A-06 -> REQ-N-09; design 7.9). `wg.acted` counts
//! Block local replies in ENFORCE; `wg.would_act` counts OBSERVE decisions that would have replied.

use wg_abi::{LogLevel, MetricId, MetricKind};

use crate::host::Host;

pub const ON_CONFIGURE: &str = "wg.on_configure";
pub const DECISIONS: &str = "wg.decisions";
pub const ACTED: &str = "wg.acted";
pub const WOULD_ACT: &str = "wg.would_act";
pub const VETOES: &str = "wg.vetoes";
pub const UNDETERMINED: &str = "wg.undetermined";
pub const ABORTED: &str = "wg.aborted";
pub const OVERFLOW_BYPASS: &str = "wg.overflow_bypass";
pub const CAP_BYPASS: &str = "wg.cap_bypass";
pub const DEPTH_BYPASS: &str = "wg.depth_bypass";
pub const DUP_KEY: &str = "wg.dup_key";
/// Not in the Â§7.9 table: counts REQ-TK-04.1 ("increment a metric") when `max_spans` is exceeded.
pub const SPAN_LIMIT: &str = "wg.span_limit";
pub const EXPIRED: &str = "wg.expired";
pub const BUFFERED_STREAMS: &str = "wg.buffered_streams";

/// Every metric this module defines, with its kind.
pub const ALL: [(&str, MetricKind); 14] = [
    (ON_CONFIGURE, MetricKind::Counter),
    (DECISIONS, MetricKind::Counter),
    (ACTED, MetricKind::Counter),
    (WOULD_ACT, MetricKind::Counter),
    (VETOES, MetricKind::Counter),
    (UNDETERMINED, MetricKind::Counter),
    (ABORTED, MetricKind::Counter),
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
    pub overflow_bypass: Option<MetricId>,
    pub cap_bypass: Option<MetricId>,
    pub depth_bypass: Option<MetricId>,
    pub dup_key: Option<MetricId>,
    pub span_limit: Option<MetricId>,
    pub expired: Option<MetricId>,
    pub buffered_streams: Option<MetricId>,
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
