//! Two-cohort KPI for the `kpi` field of events (`schemas/sse-event.json`, ui-console design §14.4).
//!
//! - Affected: requests of the drift generator's affected client label (`user-agent: app/4.2…`).
//! - Unaffected: every other request on the guarded route. Canaries are counted apart from both.
//! - Success: upstream 2xx over upstream requests, per cohort, over a 10 s sliding window, with its n.
//!
//! The source is Envoy's virtual-cluster stats (`envoy::StatNames::kpi_*`), latched by the scraper like every
//! other counter. Envoy counts status codes only, so the "Accepted" half of the success definition (the
//! response validates against the success schema) is not applied here `[VERIFY-BUILD: GO-16]`. The KPI never
//! feeds a gate, the breaker or a promotion record: it is display data.

use std::collections::VecDeque;

use serde::Serialize;

/// The sliding window of the KPI tiles ("n over a 10 s window").
pub const KPI_WINDOW_MS: u64 = 10_000;
/// Samples kept: about one per second, so a few more than the window needs.
const MAX_SAMPLES: usize = 64;
const MIN_SPACING_MS: u64 = 1_000;

#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct Cohort {
    /// In [0, 1].
    pub success: f64,
    pub n: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct Kpi {
    pub affected: Cohort,
    pub unaffected: Cohort,
}

/// Latched totals at one scrape.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct KpiTotals {
    pub affected_total: u64,
    pub affected_2xx: u64,
    pub unaffected_total: u64,
    pub unaffected_2xx: u64,
}

fn cohort(total: u64, ok: u64) -> Option<Cohort> {
    if total == 0 {
        return None;
    }
    // A request sent before the window and answered inside it can make the 2xx delta exceed the request
    // delta by a little; the ratio is capped at 1.
    let success = (ok.min(total) as f64) / (total as f64);
    success.is_finite().then_some(Cohort { success, n: total })
}

#[derive(Debug, Clone, Default)]
pub struct KpiWindow {
    samples: VecDeque<(u64, KpiTotals)>,
}

impl KpiWindow {
    /// Record the totals of one scrape. Samples older than the window are dropped, except the newest of them,
    /// which stays as the window's baseline.
    pub fn record(&mut self, now_ms: u64, t: KpiTotals) {
        if self.samples.back().is_some_and(|(at, _)| *at > now_ms) {
            self.samples.clear();
        }
        // The scraper runs every 10 ms during an activation. Kept samples stay about 1 s apart: a sample less
        // than `MIN_SPACING_MS` after the one before the newest replaces the newest instead of adding one.
        let len = self.samples.len();
        let dense = len >= 2 && self.samples.get(len - 2).is_some_and(|(at, _)| now_ms.saturating_sub(*at) < MIN_SPACING_MS);
        if dense {
            self.samples.pop_back();
        }
        self.samples.push_back((now_ms, t));
        let start = now_ms.saturating_sub(KPI_WINDOW_MS);
        while self.samples.len() > 2 && self.samples.get(1).is_some_and(|(at, _)| *at <= start) {
            self.samples.pop_front();
        }
        while self.samples.len() > MAX_SAMPLES {
            self.samples.pop_front();
        }
    }

    /// The KPI over the last `KPI_WINDOW_MS` (shorter right after start). `None` until both cohorts saw at least
    /// one request in the window: a cohort without requests has no success rate, and the schema needs both.
    pub fn current(&self) -> Option<Kpi> {
        let (_, last) = self.samples.back()?;
        let (_, base) = self.samples.front()?;
        if self.samples.len() < 2 {
            return None;
        }
        let d = |a: u64, b: u64| a.saturating_sub(b);
        Some(Kpi {
            affected: cohort(d(last.affected_total, base.affected_total), d(last.affected_2xx, base.affected_2xx))?,
            unaffected: cohort(d(last.unaffected_total, base.unaffected_total), d(last.unaffected_2xx, base.unaffected_2xx))?,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn t(a: u64, a2: u64, u: u64, u2: u64) -> KpiTotals {
        KpiTotals { affected_total: a, affected_2xx: a2, unaffected_total: u, unaffected_2xx: u2 }
    }

    #[test]
    fn needs_two_samples_and_traffic_in_both_cohorts() {
        let mut w = KpiWindow::default();
        assert_eq!(w.current(), None);
        w.record(1_000, t(0, 0, 0, 0));
        assert_eq!(w.current(), None);
        w.record(2_000, t(0, 0, 10, 10));
        assert_eq!(w.current(), None, "no affected request yet");
        w.record(3_000, t(4, 1, 20, 20));
        let k = w.current().expect("kpi");
        assert_eq!(k.affected, Cohort { success: 0.25, n: 4 });
        assert_eq!(k.unaffected, Cohort { success: 1.0, n: 20 });
    }

    #[test]
    fn the_window_slides_over_ten_seconds() {
        let mut w = KpiWindow::default();
        // 1 s scrapes: 3 affected (all rejected) and 7 unaffected (all 2xx) per second.
        for s in 0..=30u64 {
            w.record(s * 1000, t(3 * s, 0, 7 * s, 7 * s));
        }
        let k = w.current().expect("kpi");
        assert_eq!(k.affected.n, 30, "10 s of affected traffic");
        assert_eq!(k.unaffected.n, 70);
        assert_eq!(k.affected.success, 0.0);
        // The fix lands: affected requests now succeed.
        for s in 31..=41u64 {
            w.record(s * 1000, t(3 * s, 3 * (s - 30), 7 * s, 7 * s));
        }
        let k = w.current().expect("kpi");
        assert_eq!(k.affected, Cohort { success: 1.0, n: 30 });
        assert!(w.samples.len() <= 12, "{} samples kept", w.samples.len());
    }

    #[test]
    fn success_is_capped_at_one_and_never_nan() {
        let mut w = KpiWindow::default();
        w.record(0, t(10, 0, 10, 0));
        w.record(1_000, t(12, 5, 11, 3));
        let k = w.current().expect("kpi");
        assert_eq!(k.affected.success, 1.0);
        assert_eq!(k.unaffected.success, 1.0);
        assert!(k.affected.success.is_finite() && k.unaffected.success.is_finite());
    }

    #[test]
    fn fast_scrapes_during_an_activation_keep_the_ten_second_window() {
        let mut w = KpiWindow::default();
        for s in 0..=10u64 {
            w.record(s * 1000, t(s, 0, s, s));
        }
        // 2 s of 10 ms scrapes.
        for i in 1..=200u64 {
            let now = 10_000 + i * 10;
            w.record(now, t(10 + i / 100, 0, 10 + i / 100, 10 + i / 100));
        }
        let k = w.current().expect("kpi");
        assert!(k.affected.n >= 10, "the baseline is still ~10 s back: n = {}", k.affected.n);
        assert!(w.samples.len() <= 14, "{} samples kept", w.samples.len());
    }

    #[test]
    fn a_clock_going_back_restarts_the_window() {
        let mut w = KpiWindow::default();
        w.record(10_000, t(1, 1, 1, 1));
        w.record(11_000, t(2, 2, 2, 2));
        w.record(5_000, t(3, 3, 3, 3));
        assert_eq!(w.current(), None);
    }
}
