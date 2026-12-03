//! Task 6: canary prober, breaker, VM-failure re-push and coverage alert (REQ-CT-01, REQ-T-03, REQ-CT-06).

mod common;

use std::io::{Cursor, Read, Write};
use std::sync::{Arc, Mutex};

use common::*;
use graft_ir::Tier;
use proptest::prelude::*;
use wg_controller::canary::{Action, Breaker, CanaryClient, CanaryKind, CanaryTarget, TrioResult, CANARY_CLIENT_ID, CANARY_HEADER};
use wg_controller::controller::GraftState;
use wg_controller::ecds::FileEcds;
use wg_controller::events::EventType;
use wg_controller::fixtures::{self, CATALOG_GRAFT_ID};
use wg_controller::ledger::Transition;
use wg_controller::live::{Connector, Duplex, LivePlane};
use wg_controller::sim::Behavior;
use wg_controller::types::Mode;

fn trips(r: &Rig) -> usize {
    r.ctl.ledger().entries().iter().filter(|e| e.transition == Transition::BreakerTrip).count()
}

#[test]
fn canaries_run_every_5_s_while_observing_or_enforcing() {
    let mut r = Rig::demo();
    r.observing();
    let n0 = r.sim.canaries.len();
    r.run(30_000, 250);
    let trios = (r.sim.canaries.len() - n0) / 3;
    assert!((5..=7).contains(&trios), "{trios} trios in 30 s");
    let kinds: Vec<CanaryKind> = r.sim.canaries.iter().skip(n0).take(3).map(|(_, k, _)| *k).collect();
    assert_eq!(kinds, CanaryKind::TRIO.to_vec());
    // Not while OFF.
    r.ctl.ungraft(CATALOG_GRAFT_ID, Transition::Ungraft, "test", &mut r.sim, r.now).expect("ungraft");
    let n1 = r.sim.canaries.len();
    r.run(20_000, 500);
    assert_eq!(r.sim.canaries.len(), n1);
}

#[test]
fn two_consecutive_healthy_failures_trip_and_ungraft_with_mode_off() {
    let mut r = Rig::demo();
    let (s, c) = r.promoted();
    r.enforce(&s, &c);
    // One failure, then passes: no trip.
    r.sim.script(CanaryKind::Healthy, Behavior::Fail, 1);
    r.run(11_000, 250);
    assert_eq!((r.state(CATALOG_GRAFT_ID), trips(&r)), (Some(GraftState::Enforcing), 0));
    // Two in a row: trip.
    r.sim.script(CanaryKind::Healthy, Behavior::Fail, 2);
    r.run(11_000, 250);
    assert_eq!(r.state(CATALOG_GRAFT_ID), Some(GraftState::Off));
    assert_eq!(trips(&r), 1);
    let last = r.ctl.pushes().last().expect("push").resource.clone();
    assert_eq!((last.mode, last.module.name.as_str()), (Mode::Off, "wg-normalize"));
    let e = r.ctl.events().last_of(EventType::BreakerTrip).expect("event").to_value();
    assert_eq!(e["breaker"]["state"], "tripped");
}

#[test]
fn a_near_miss_failure_after_a_healthy_failure_also_trips() {
    let mut r = Rig::demo();
    r.observing();
    r.sim.script(CanaryKind::Healthy, Behavior::Fail, 1);
    r.run(5_100, 100);
    r.sim.script(CanaryKind::NearMiss, Behavior::Fail, 1);
    r.run(5_100, 100);
    assert_eq!(r.state(CATALOG_GRAFT_ID), Some(GraftState::Off));
}

#[test]
fn the_normalize_drift_canary_trips_after_3_rejections_in_enforce_only() {
    let mut r = Rig::demo();
    let (s, c) = r.observing();
    // OBSERVE: drift failures are alerts only.
    r.sim.canary_default.insert(CanaryKind::Drift, Behavior::Fail);
    r.run(20_000, 500);
    assert_eq!(trips(&r), 0);
    assert!(r.ctl.alerts().any(|(_, m)| m.contains("drift canary failed")));
    r.sim.canary_default.remove(&CanaryKind::Drift);
    r.traffic(22, 10, 3, 0, 0);
    r.enforce(&s, &c);
    r.sim.script(CanaryKind::Drift, Behavior::Fail, 2);
    r.run(15_000, 250);
    assert_eq!((r.state(CATALOG_GRAFT_ID), trips(&r)), (Some(GraftState::Enforcing), 0), "2 rejections do not trip");
    r.sim.script(CanaryKind::Drift, Behavior::Fail, 3);
    r.run(16_000, 250);
    assert_eq!(r.state(CATALOG_GRAFT_ID), Some(GraftState::Off));
    assert!(r.ctl.graft(CATALOG_GRAFT_ID).and_then(|g| g.breaker.last_reason.clone()).unwrap_or_default().contains("drift"));
}

#[test]
fn an_envoy_generated_5xx_trips_within_30_s() {
    let mut r = Rig::demo();
    let (s, c) = r.promoted();
    r.enforce(&s, &c);
    let name = r.sim.names.local_5xx.clone();
    r.sim.bump(&name, 1);
    r.run(1_100, 100);
    assert_eq!(r.state(CATALOG_GRAFT_ID), Some(GraftState::Off));
    assert!(r.ctl.graft(CATALOG_GRAFT_ID).and_then(|g| g.breaker.last_reason.clone()).unwrap_or_default().contains("5xx"));
}

#[test]
fn vm_failures_re_push_with_a_fresh_isolate_alert_and_never_ungraft() {
    let mut r = Rig::demo();
    r.observing();
    let name = r.sim.names.vm_failures.clone();
    let base = format!("wg-{}-slot1", &fixtures::module("wg-normalize").sha256[..12]);
    for (i, gap) in [(1u32, 1_000u64), (2, 1_000), (3, 1_000)] {
        r.sim.bump(&name, 1);
        r.run(gap, 100);
        let p = r.ctl.pushes().last().expect("push").resource.clone();
        assert_eq!(p.vm_id, format!("{base}-r{i}"));
        assert_eq!(p.mode, Mode::Observe);
    }
    assert_eq!(r.state(CATALOG_GRAFT_ID), Some(GraftState::Observing), "VM failures do not ungraft");
    assert_eq!(trips(&r), 0);
    assert!(r.ctl.suspects().contains(&fixtures::module("wg-normalize").sha256), "3 within 60 s: suspect");
    assert!(r.ctl.alerts().any(|(_, m)| m.contains("INTERPRETER_SUSPECT")));
    assert_eq!(r.ctl.ledger().entries().iter().filter(|e| e.transition == Transition::RePush).count(), 3);
    // A normal transition afterwards keeps the recovered vm_id.
    r.ctl.ungraft(CATALOG_GRAFT_ID, Transition::Ungraft, "test", &mut r.sim, r.now).expect("ungraft");
    assert_eq!(r.ctl.pushes().last().expect("push").resource.vm_id, format!("{base}-r3"));
}

#[test]
fn vm_failures_spread_over_more_than_60_s_are_not_suspect() {
    let mut r = Rig::demo();
    r.observing();
    let name = r.sim.names.vm_failures.clone();
    for _ in 0..3 {
        r.sim.bump(&name, 1);
        r.run(31_000, 500);
    }
    assert!(r.ctl.suspects().is_empty());
}

#[test]
fn coverage_below_095_alerts_and_re_pushes_with_the_same_vm() {
    let mut r = Rig::demo();
    r.observing();
    let names = r.sim.names.clone();
    // 100 upstream requests, 90 decisions over the next intervals.
    for _ in 0..12 {
        r.sim.bump(&names.upstream_rq, 10);
        r.sim.bump(&names.decisions, 9);
        r.run(1_000, 500);
    }
    assert!(r.ctl.alerts().any(|(_, m)| m.contains("coverage")));
    let repush = r.ctl.pushes().iter().rev().find(|p| p.why == "re-push").expect("re-push").resource.clone();
    assert_eq!(repush.vm_id, format!("wg-{}-slot1", &fixtures::module("wg-normalize").sha256[..12]));
    assert_eq!(r.state(CATALOG_GRAFT_ID), Some(GraftState::Observing));
}

#[test]
fn rate_signals_only_alert() {
    let mut r = Rig::demo();
    let (s, c) = r.promoted();
    r.enforce(&s, &c);
    let names = r.sim.names.clone();
    let pushes = r.ctl.pushes().len();
    r.sim.bump(&names.acted, 100);
    r.sim.bump(&names.acted_upstream_rejected, 90);
    r.run(12_000, 500);
    assert!(r.ctl.alerts().any(|(_, m)| m.contains("alert only")));
    assert_eq!(r.state(CATALOG_GRAFT_ID), Some(GraftState::Enforcing));
    assert_eq!(trips(&r), 0);
    assert!(r.ctl.pushes()[pushes..].iter().all(|p| p.why != "ungraft"));
}

#[test]
fn unreachable_canaries_are_not_counted_as_failures() {
    let mut r = Rig::demo();
    r.observing();
    r.sim.canary_default.insert(CanaryKind::Healthy, Behavior::Unreachable);
    r.run(40_000, 500);
    assert_eq!((r.state(CATALOG_GRAFT_ID), trips(&r)), (Some(GraftState::Observing), 0));
    assert!(r.ctl.alerts().any(|(_, m)| m.contains("could not be sent")));
}

// ---------------------------------------------------------------- a reference model of the trip rule

fn reference_trip_index(outcomes: &[(Option<bool>, Option<bool>, Option<bool>)], enforce: bool) -> Option<usize> {
    let (mut hn, mut d) = (0u32, 0u32);
    for (i, (h, dr, n)) in outcomes.iter().enumerate() {
        if *h == Some(false) || *n == Some(false) {
            hn += 1;
        } else if *h == Some(true) && *n == Some(true) {
            hn = 0;
        }
        match dr {
            Some(false) if enforce => d += 1,
            Some(true) => d = 0,
            _ => {}
        }
        if hn >= 2 || d >= 3 {
            return Some(i);
        }
    }
    None
}

fn outcome() -> impl Strategy<Value = Option<bool>> {
    prop_oneof![6 => Just(Some(true)), 3 => Just(Some(false)), 1 => Just(None)]
}

proptest! {
    #[test]
    fn the_breaker_trips_exactly_when_the_rule_says(outcomes in proptest::collection::vec((outcome(), outcome(), outcome()), 1..30), enforce in any::<bool>()) {
        let mode = if enforce { Mode::Enforce } else { Mode::Observe };
        let mut b = Breaker::default();
        let mut tripped_at = None;
        for (i, (h, d, n)) in outcomes.iter().enumerate() {
            let acts = b.on_trio(Tier::Normalize, mode, TrioResult { healthy: *h, drift: *d, near_miss: *n });
            if acts.iter().any(|a| matches!(a, Action::Trip(_))) {
                tripped_at = Some(i);
                break;
            }
        }
        prop_assert_eq!(tripped_at, reference_trip_index(&outcomes, enforce));
    }

    // Rate-based signals never trip, whatever their value.
    #[test]
    fn rate_signals_never_trip(v in 0u64..2000) {
        let mut b = Breaker::default();
        let acts = b.on_rate_signal("blocked rate vs baseline", v);
        prop_assert!(acts.iter().all(|a| matches!(a, Action::Alert(_))));
        prop_assert!(b.is_armed());
    }
}

// ---------------------------------------------------------------- the real canary client, in memory

struct Fake {
    reply: Cursor<Vec<u8>>,
    sent: Arc<Mutex<Vec<u8>>>,
}

impl Read for Fake {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        self.reply.read(buf)
    }
}

impl Write for Fake {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        if let Ok(mut s) = self.sent.lock() {
            s.extend_from_slice(buf);
        }
        Ok(buf.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

fn fake(reply: &'static str, sent: Arc<Mutex<Vec<u8>>>) -> Connector {
    Box::new(move || Ok(Box::new(Fake { reply: Cursor::new(reply.as_bytes().to_vec()), sent: Arc::clone(&sent) }) as Box<dyn Duplex>))
}

#[test]
fn live_canaries_carry_the_dedicated_identity_and_compare_with_the_reference() {
    let sent = Arc::new(Mutex::new(Vec::new()));
    let dir = std::env::temp_dir();
    let mut plane = LivePlane {
        admin: fake("HTTP/1.1 200 OK\r\ncontent-length: 2\r\n\r\n{}", Arc::clone(&sent)),
        ecds: FileEcds::new(&dir, "slot-test"),
        // The graft and the reference answer the same apart from a volatile id and timestamp.
        graft: fake("HTTP/1.1 201 Created\r\ncontent-length: 54\r\n\r\n{\"id\":\"g-1\",\"created_at\":\"2026-12-03T00:00:01Z\",\"a\":1}", Arc::clone(&sent)),
        reference: fake("HTTP/1.1 201 Created\r\ncontent-length: 54\r\n\r\n{\"id\":\"r-9\",\"created_at\":\"2026-12-03T00:00:09Z\",\"a\":1}", Arc::clone(&sent)),
        fixed_backend: fake("HTTP/1.1 201 Created\r\ncontent-length: 2\r\n\r\n{}", Arc::clone(&sent)),
        host: "api.local".into(),
        response_policy: wg_verifier::policy::ResponsePolicy::parse(wg_verifier::policy::DEFAULT_RESPONSE_NORMALIZATION).expect("policy"),
        routes: vec![fixtures::route()],
    };
    let t = CanaryTarget {
        graft_id: CATALOG_GRAFT_ID.into(),
        method: "POST".into(),
        path: "/api/v1/items".into(),
        media_type: "application/json".into(),
        tier: Tier::Normalize,
        mode: Mode::Observe,
        healthy_body: br#"{"name":"widget","limit":25}"#.to_vec(),
        drift_body: br#"{"name":"widget","limit":"25"}"#.to_vec(),
        near_miss_body: br#"{"name":"widget","limit":"025"}"#.to_vec(),
        drift_headers: vec![],
        trigger_status: None,
    };
    let r = plane.send(CanaryKind::Healthy, &t).expect("canary");
    assert!(r.matches_reference, "volatile fields are normalized away");
    assert!(r.accepted && !r.local_reply);
    let text = String::from_utf8(sent.lock().expect("sent").clone()).expect("utf8");
    assert!(text.contains(&format!("{CANARY_HEADER}: {CANARY_CLIENT_ID}")), "{text}");
    assert!(text.starts_with("POST /api/v1/items HTTP/1.1\r\n"));
}
