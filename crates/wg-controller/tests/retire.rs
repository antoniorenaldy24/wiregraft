//! Task 13: the retire probe and weighted flip (REQ-CT-12): k = 3 consecutive probes on every endpoint in
//! scope, both vectors accepted directly; flip weights; healthy canary through the graft for 10 s;
//! ungraft; unload; `RETIRED{reason: upstream_fixed}`.

mod common;

use common::*;
use proptest::prelude::*;
use wg_controller::canary::CanaryKind;
use wg_controller::controller::{GraftState, UnloadReason};
use wg_controller::fixtures::CATALOG_GRAFT_ID;
use wg_controller::ledger::Transition;
use wg_controller::sim::Behavior;
use wg_controller::types::Mode;

/// Envoy reads `<runtime_key_prefix>.<cluster>` for each weighted cluster (`deploy/envoy.yaml.tmpl`).
const FIXED: &str = "wg.retire.items_post.backend_fixed";
const BUGGY: &str = "wg.retire.items_post.backend_buggy";

fn m(k: &str, v: &str) -> (String, String) {
    (k.to_string(), v.to_string())
}

fn enforcing() -> (Rig, String) {
    let mut r = Rig::demo();
    let (s, c) = r.promoted();
    r.enforce(&s, &c);
    (r, s)
}

#[test]
fn retire_after_three_consecutive_accepted_probes() {
    let (mut r, s) = enforcing();
    r.sim.backend_fixed = true;
    r.ctl.room_retire(&s, r.now).expect("retire");
    let start = r.now;
    // Probes run once per second, the first right away: rounds at +0.25 s, +1.25 s, +2.25 s.
    r.run(2_000, 250);
    assert!(r.sim.runtime_modifications.is_empty(), "no flip before 3 probes");
    assert_eq!(r.sim.probes.len(), 4, "two rounds of two vectors");
    r.run(500, 250);
    // Both weights change, the gaining one first, so Envoy never splits 50/50 after the flip.
    assert_eq!(r.sim.runtime_modifications, vec![m(FIXED, "100"), m(BUGGY, "0")]);
    assert_eq!(r.sim.retire_split("items_post"), (0, 100), "all traffic on backend_fixed");
    let flip = r.ctl.events().all().filter(|e| e.kind == wg_controller::events::EventType::RetireProgress).find_map(|e| e.detail.as_ref().filter(|d| d.get("flipped").is_some()).cloned()).expect("flip event");
    assert_eq!(flip["weights"], serde_json::json!({FIXED: 100, BUGGY: 0}));
    let flipped_at = r.now;
    // Both vectors on the endpoint, each probe round.
    let bodies: Vec<String> = r.sim.probes.iter().take(2).map(|(_, _, b)| String::from_utf8_lossy(b).to_string()).collect();
    assert!(bodies[0].contains("\"limit\":25") && bodies[1].contains("\"limit\":\"25\""), "{bodies:?}");
    // The healthy canary runs through the graft for 10 s, then ungraft and unload.
    r.run(9_000, 250);
    assert_eq!(r.state(CATALOG_GRAFT_ID), Some(GraftState::Enforcing));
    r.run(1_500, 250);
    assert_eq!(r.state(CATALOG_GRAFT_ID), Some(GraftState::Unloaded(UnloadReason::Retired)));
    let healthy_after_flip = r.sim.canaries.iter().filter(|(t, k, _)| *t >= flipped_at && *k == CanaryKind::Healthy).count();
    assert!(healthy_after_flip >= 9, "{healthy_after_flip} healthy canaries in the 10 s window");
    let tail: Vec<(&str, Mode, String)> = r.ctl.pushes().iter().rev().take(2).map(|p| (p.why, p.resource.mode, p.resource.module.name.clone())).collect();
    assert_eq!(tail, vec![("unload", Mode::Off, "wg-passthrough".to_string()), ("ungraft", Mode::Off, "wg-normalize".to_string())]);
    let e = r.ctl.ledger().entries().iter().rev().find(|e| e.transition == Transition::Retire).expect("RETIRED").clone();
    assert_eq!(e.data["reason"], "upstream_fixed");
    assert!(r.now - start < 20_000);
}

#[test]
fn an_unfixed_backend_is_never_retired() {
    let (mut r, s) = enforcing();
    r.ctl.room_retire(&s, r.now).expect("retire");
    r.run(30_000, 500);
    assert_eq!(r.state(CATALOG_GRAFT_ID), Some(GraftState::Enforcing));
    assert!(r.sim.runtime_modifications.is_empty());
}

#[test]
fn every_endpoint_in_scope_must_accept_both_vectors() {
    let mut r = Rig::demo();
    let entry = r.ctl.config().catalog.first().cloned().expect("catalog");
    let mut cfg = r.ctl.config().clone();
    cfg.routes[0].extra_endpoints = vec![("PUT".into(), "/api/v1/items/1".into())];
    r.ctl = wg_controller::controller::Controller::new(cfg, wg_controller::ledger::Ledger::new(wg_controller::fixtures::ledger_key())).expect("controller");
    let (s, c) = r.promoted();
    r.enforce(&s, &c);
    let _ = entry;
    // The main endpoint accepts both, the extra endpoint rejects the quoted vector, round after round.
    for _ in 0..40 {
        r.sim.probe_script.extend([true, true, true, false]);
    }
    r.ctl.room_retire(&s, r.now).expect("retire");
    r.run(10_000, 500);
    assert!(r.sim.runtime_modifications.is_empty());
    assert!(r.sim.probes.iter().any(|(m, p, _)| m == "PUT" && p == "/api/v1/items/1"));
}

#[test]
fn a_failing_canary_after_the_flip_restores_the_weights_and_keeps_the_graft() {
    let (mut r, s) = enforcing();
    r.sim.backend_fixed = true;
    r.ctl.room_retire(&s, r.now).expect("retire");
    r.run(3_500, 250);
    assert_eq!(r.sim.runtime_modifications, vec![m(FIXED, "100"), m(BUGGY, "0")]);
    r.sim.script(CanaryKind::Healthy, Behavior::Fail, 1);
    r.run(2_000, 250);
    // Restored the other way round: backend_buggy regains weight first, then backend_fixed drops to 0.
    assert_eq!(r.sim.runtime_modifications[2..], [m(BUGGY, "100"), m(FIXED, "0")]);
    assert_eq!(r.sim.retire_split("items_post"), (100, 0));
    assert_eq!(r.state(CATALOG_GRAFT_ID), Some(GraftState::Enforcing));
    assert!(r.ctl.graft(CATALOG_GRAFT_ID).expect("g").retire.is_none());
}

#[test]
fn a_half_applied_flip_is_undone_and_the_probe_starts_over() {
    let (mut r, s) = enforcing();
    r.sim.backend_fixed = true;
    // backend_fixed gets 100, then lowering backend_buggy fails: a 50/50 split must not stay.
    r.sim.runtime_modify_fail.insert(BUGGY.to_string());
    r.ctl.room_retire(&s, r.now).expect("retire");
    r.run(2_600, 250);
    assert_eq!(r.sim.runtime_modifications[..2], [m(FIXED, "100"), m(FIXED, "0")]);
    assert_eq!(r.sim.retire_split("items_post"), (100, 0), "back on backend_buggy, where the graft still works");
    assert!(r.ctl.alerts().any(|(_, a)| a.contains("retire flip failed")), "{:?}", r.ctl.alerts().collect::<Vec<_>>());
    let st = r.ctl.graft(CATALOG_GRAFT_ID).expect("g").retire.clone().expect("still probing");
    assert_eq!(st.phase, wg_controller::controller::RetirePhase::Probing);
    assert_eq!(r.state(CATALOG_GRAFT_ID), Some(GraftState::Enforcing));
    // Once the runtime accepts writes again, three new consecutive rounds flip both keys.
    r.sim.runtime_modify_fail.clear();
    r.run(4_000, 250);
    assert_eq!(r.sim.retire_split("items_post"), (0, 100));
}

#[test]
fn coverage_counts_both_weighted_clusters() {
    let (mut r, _) = enforcing();
    let names = r.sim.names.clone();
    // After a flip every upstream request is counted on backend_fixed. A coverage drop there (90 decisions
    // for 100 upstream requests) must still be seen; counting backend_buggy alone would see 0 upstream.
    for _ in 0..12 {
        r.sim.bump(&names.upstream_rq_fixed, 10);
        r.sim.bump(&names.decisions, 9);
        r.run(1_000, 500);
    }
    assert!(r.ctl.alerts().any(|(_, a)| a.contains("coverage")), "{:?}", r.ctl.alerts().collect::<Vec<_>>());
}

#[test]
fn simulated_upstream_follows_the_weights() {
    let (mut r, _) = enforcing();
    let names = r.sim.names.clone();
    let (b0, f0) = (r.sim.stats[&names.upstream_rq], r.sim.stats.get(&names.upstream_rq_fixed).copied().unwrap_or(0));
    r.sim.runtime.insert(FIXED.into(), "100".into());
    r.sim.runtime.insert(BUGGY.into(), "0".into());
    r.sim.observe_traffic("POST", "application/json", 20, 5, 0, 0);
    assert_eq!((r.sim.stats[&names.upstream_rq] - b0, r.sim.stats[&names.upstream_rq_fixed] - f0), (0, 20));
}

#[test]
fn retire_is_defined_for_normalize_grafts_only() {
    let mut r = Rig::demo();
    let ir = wg_controller::fixtures::block_a1_ir("graft-20261203-002", "json_syntax_error");
    let cert = wg_controller::fixtures::graft_cert(&ir, &wg_controller::fixtures::CertSpec::block(wg_controller::fixtures::T0_MS));
    let gid = r.ctl.register(&ir, cert, wg_controller::types::Identity::new(wg_controller::types::IdentityKind::D1, "agent-1"), None, false, r.now).expect("register");
    r.ctl.auto_a1(&gid, &mut r.sim, r.now).expect("A1");
    r.run(200, 10);
    assert_eq!(r.state(&gid), Some(GraftState::Observing));
    assert_eq!(r.ctl.start_retire(&gid, r.now).expect_err("block").code, "RETIRE_NOT_DEFINED");
}

/// The round index at which the third consecutive accepted round happens.
fn reference(rounds: &[bool]) -> Option<usize> {
    let mut k = 0;
    for (i, ok) in rounds.iter().enumerate() {
        k = if *ok { k + 1 } else { 0 };
        if k == 3 {
            return Some(i);
        }
    }
    None
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(24))]
    #[test]
    fn the_flip_happens_exactly_at_three_consecutive_successes(rounds in proptest::collection::vec(proptest::bool::weighted(0.6), 1..12)) {
        let (mut r, s) = enforcing();
        for ok in &rounds {
            r.sim.probe_script.extend([*ok, *ok]);
        }
        // After the script, the backend stays unfixed.
        r.ctl.room_retire(&s, r.now).expect("retire");
        let start_probes = r.sim.probes.len();
        r.run(rounds.len() as u64 * 1_000 + 500, 250);
        let flipped = !r.sim.runtime_modifications.is_empty();
        let expected = reference(&rounds);
        prop_assert_eq!(flipped, expected.is_some());
        if let Some(i) = expected {
            // Probing stops at the flip: exactly i + 1 rounds of two calls.
            prop_assert_eq!(r.sim.probes.len() - start_probes, (i + 1) * 2);
        }
    }
}
