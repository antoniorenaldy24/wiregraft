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

const KEY: &str = "wg.retire.items_post.backend_fixed";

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
    assert_eq!(r.sim.runtime_modifications, vec![(KEY.to_string(), "100".to_string())]);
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
    assert_eq!(r.sim.runtime_modifications.len(), 1);
    r.sim.script(CanaryKind::Healthy, Behavior::Fail, 1);
    r.run(2_000, 250);
    assert_eq!(r.sim.runtime_modifications.last(), Some(&(KEY.to_string(), "0".to_string())));
    assert_eq!(r.state(CATALOG_GRAFT_ID), Some(GraftState::Enforcing));
    assert!(r.ctl.graft(CATALOG_GRAFT_ID).expect("g").retire.is_none());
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
