//! The `kpi` field of `observe_tick` and `canary` events (`schemas/sse-event.json`, ui-console design §14.4):
//! two cohorts from Envoy's virtual-cluster stats, success with its n over a 10 s window, never blended.
mod common;

use common::*;
use wg_controller::events::{Event, EventType};
use wg_controller::fixtures::CATALOG_GRAFT_ID;

fn with_kpi(rig: &Rig, kind: EventType) -> Vec<Event> {
    rig.ctl.events().all().filter(|e| e.kind == kind && e.kpi.is_some()).cloned().collect()
}

/// One second of client traffic: `act` of 10 dry-run requests are quoted integers; the affected cohort is 3
/// requests per second, `affected_ok` of them answered 2xx; the unaffected cohort is 7, all 2xx.
fn second(rig: &mut Rig, affected_ok: u64) {
    rig.sim.cohort_traffic(3, affected_ok, 7, 7);
    rig.sim.observe_traffic("POST", "application/json", 10, 3, 0, 0);
    rig.run(1000, 250);
}

#[test]
fn every_event_with_a_kpi_matches_the_event_schema() {
    let mut rig = Rig::demo();
    let (session, code) = rig.observing();
    for _ in 0..24 {
        second(&mut rig, 0);
    }
    assert!(rig.ctl.graft(CATALOG_GRAFT_ID).and_then(|r| r.promotion.as_ref()).is_some(), "promotion record");
    rig.enforce(&session, &code);
    for _ in 0..12 {
        second(&mut rig, 3);
    }
    let v = validator("sse-event.json", None);
    let mut with = 0;
    for e in rig.ctl.events().all() {
        let j = e.to_value();
        assert!(v.is_valid(&j), "{:?}: {:?}", e.kind, errors(&v, &j));
        if let Some(k) = j.get("kpi") {
            with += 1;
            assert!(matches!(e.kind, EventType::ObserveTick | EventType::Canary), "kpi only on observe_tick and canary, got {:?}", e.kind);
            let keys: Vec<&String> = k.as_object().expect("object").keys().collect();
            assert_eq!(keys, ["affected", "unaffected"], "two cohorts, never a blended rate");
        }
    }
    assert!(with >= 5, "{with} events carry a kpi");
}

#[test]
fn the_affected_cohort_recovers_after_enforce_and_the_unaffected_stays_unchanged() {
    let mut rig = Rig::demo();
    let (session, code) = rig.observing();
    for _ in 0..24 {
        second(&mut rig, 0);
    }
    let ticks = with_kpi(&rig, EventType::ObserveTick);
    let last = ticks.last().and_then(|e| e.kpi).expect("an observe_tick with a kpi");
    assert_eq!(last.affected.success, 0.0, "the drift requests are rejected upstream during the dry run");
    assert!((24..=36).contains(&last.affected.n), "n over 10 s: {}", last.affected.n);
    assert_eq!(last.unaffected.success, 1.0);
    assert!((56..=84).contains(&last.unaffected.n), "n over 10 s: {}", last.unaffected.n);
    assert!(!with_kpi(&rig, EventType::Canary).is_empty(), "canary events carry the kpi too");

    rig.enforce(&session, &code);
    for _ in 0..12 {
        second(&mut rig, 3);
    }
    let canary = with_kpi(&rig, EventType::Canary).last().and_then(|e| e.kpi).expect("a canary with a kpi");
    assert!(canary.affected.success >= 0.85, "affected after enforce: {}", canary.affected.success);
    assert_eq!(canary.unaffected.success, 1.0);
    let now = rig.ctl.kpi().expect("kpi");
    assert_eq!(now.affected.success, 1.0, "the whole window is after the fix");
    assert_eq!(now.unaffected.success, 1.0);
}

#[test]
fn no_cohort_traffic_means_no_kpi_field() {
    let mut rig = Rig::demo();
    rig.observing();
    for _ in 0..8 {
        rig.sim.observe_traffic("POST", "application/json", 10, 3, 0, 0);
        rig.run(1000, 250);
    }
    assert!(rig.ctl.kpi().is_none());
    let ticks: Vec<Event> = rig.ctl.events().all().filter(|e| e.kind == EventType::ObserveTick).cloned().collect();
    assert!(!ticks.is_empty());
    for t in ticks {
        assert!(t.to_value().get("kpi").is_none(), "no kpi without requests in both cohorts");
    }
}
