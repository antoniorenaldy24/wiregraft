//! End to end on the host: room → break → OBSERVE (auto A1) → dry run → promotion record → A2 (demo) →
//! ENFORCE → ungraft → retire, with the ledger and the event log checked along the way.

mod common;

use common::*;
use wg_controller::controller::GraftState;
use wg_controller::fixtures::CATALOG_GRAFT_ID;
use wg_controller::ledger::{verify_chain, Transition};
use wg_controller::types::Mode;

#[test]
fn the_sandbox_story_runs_end_to_end() {
    let mut r = Rig::demo();
    let (session, code) = r.promoted();
    r.enforce(&session, &code);
    // The drift canary now passes (efficacy) and the breaker stays armed.
    r.run(12_000, 500);
    assert_eq!(r.state(CATALOG_GRAFT_ID), Some(GraftState::Enforcing));
    let g = r.ctl.graft(CATALOG_GRAFT_ID).expect("graft");
    assert!(g.breaker.is_armed());
    assert_eq!(g.mode, Mode::Enforce);

    // Retire after the backend is fixed.
    r.sim.backend_fixed = true;
    r.ctl.room_retire(&session, r.now).expect("retire");
    r.run(16_000, 250);
    assert_eq!(r.state(CATALOG_GRAFT_ID), Some(GraftState::Unloaded(wg_controller::controller::UnloadReason::Retired)));

    let kinds: Vec<Transition> = r.ctl.ledger().entries().iter().map(|e| e.transition).collect();
    for t in [Transition::Certify, Transition::A1, Transition::ObserveStart, Transition::Promotion, Transition::A2, Transition::ObserveStop, Transition::Enforce, Transition::Ungraft, Transition::Retire] {
        assert!(kinds.contains(&t), "{t:?} missing from {kinds:?}");
    }
    let key = r.ctl.ledger().key();
    verify_chain(r.ctl.ledger().entries(), key.keyid(), &key.verifying_key()).expect("chain");

    // Every event validates against schemas/sse-event.json.
    let v = validator("sse-event.json", None);
    let mut n = 0;
    for e in r.ctl.events().all() {
        let j = e.to_value();
        assert!(v.is_valid(&j), "{:?}: {j}", errors(&v, &j));
        n += 1;
    }
    assert!(n > 20, "{n} events");
}
