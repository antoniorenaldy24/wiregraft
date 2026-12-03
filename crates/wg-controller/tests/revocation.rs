//! Task 8: revocation watcher (REQ-T-02): every dependent graft is ungrafted within 5 s of a change to
//! `policy/revocations.toml`, with a ledger entry; new activations get `403 INTERPRETER_REVOKED`.

mod common;

use common::*;
use wg_controller::controller::{GraftState, UnloadReason};
use wg_controller::events::EventType;
use wg_controller::fixtures::{self, CATALOG_GRAFT_ID};
use wg_controller::ledger::Transition;
use wg_controller::policyfile::{Revocations, DEFAULT_REVOCATIONS};

fn revoked(entries: &[&str]) -> String {
    let list: Vec<String> = entries.iter().map(|e| format!("\"{e}\"")).collect();
    format!("version = 1\nrevoked = [{}]\n", list.join(", "))
}

/// The binary's loop: read the file every second and hand it to the watcher.
fn watch_loop(r: &mut Rig, file_text_at: &dyn Fn(u64) -> String, until_ms: u64) {
    let mut last = r.now;
    while r.now < until_ms {
        r.step(250);
        if r.now - last >= 1000 {
            last = r.now;
            let text = file_text_at(r.now);
            let _ = r.ctl.watch_revocations(&text, &mut r.sim, r.now);
        }
    }
}

#[test]
fn revoking_the_module_unloads_an_enforcing_graft_within_5_s() {
    let mut r = Rig::demo();
    let (s, c) = r.promoted();
    r.enforce(&s, &c);
    let m = fixtures::module("wg-normalize").sha256;
    let changed_at = r.now + 300;
    let text = move |t: u64| if t >= changed_at { revoked(&[&m]) } else { DEFAULT_REVOCATIONS.to_string() };
    let until = r.now + 6_000;
    watch_loop(&mut r, &text, until);
    assert_eq!(r.state(CATALOG_GRAFT_ID), Some(GraftState::Unloaded(UnloadReason::Revoked)));
    let p = r.ctl.pushes().iter().find(|p| p.why == "unload").expect("unload push");
    assert!(p.resource.is_passthrough());
    assert!(p.at_ms - changed_at <= 5_000, "unloaded {} ms after the change", p.at_ms - changed_at);
    let e = r.ctl.ledger().entries().iter().find(|e| e.transition == Transition::Revoke).expect("REVOKE entry");
    assert_eq!(e.graft_id.as_deref(), Some(CATALOG_GRAFT_ID));
    assert!(r.ctl.events().all().any(|e| e.kind == EventType::Revoked));
}

#[test]
fn new_activations_of_a_revoked_interpreter_get_403_interpreter_revoked() {
    let mut r = Rig::demo();
    let m = fixtures::module("wg-normalize").sha256;
    r.ctl.watch_revocations(&revoked(&[&m]), &mut r.sim, r.now).expect("watch");
    let gid = r.register_d1();
    let e = r.ctl.auto_a1(&gid, &mut r.sim, r.now).expect_err("revoked");
    assert_eq!((e.status, e.code, e.check), (403, "INTERPRETER_REVOKED", 10));
}

#[test]
fn revoking_the_interpreter_certificate_the_key_or_the_approver_ungrafts_dependents() {
    let icert = fixtures::payload_sha(&fixtures::interpreter_cert("wg-normalize"));
    for entry in [icert.as_str(), &format!("keyid:{}", fixtures::VERIFIER_KEYID)] {
        let mut r = Rig::demo();
        r.observing();
        let n = r.ctl.watch_revocations(&revoked(&[entry]), &mut r.sim, r.now).expect("watch");
        assert_eq!(n, 1, "{entry}");
        assert_eq!(r.state(CATALOG_GRAFT_ID), Some(GraftState::Unloaded(UnloadReason::Revoked)), "{entry}");
    }
    // A graft activated with a keyed approval depends on that approver.
    let mut r = Rig::demo();
    let gid = r.register_d1();
    let a = r.keyed(wg_controller::approval::Phase::EnterObserve);
    r.ctl.activate(&gid, a, wg_controller::types::Identity::new(wg_controller::types::IdentityKind::Keyed, fixtures::APPROVER_ID), &mut r.sim, r.now).expect("A1");
    r.run(200, 10);
    assert_eq!(r.ctl.watch_revocations(&revoked(&[&format!("approver:{}", fixtures::APPROVER_ID)]), &mut r.sim, r.now).expect("watch"), 1);
    assert_eq!(r.state(&gid), Some(GraftState::Unloaded(UnloadReason::Revoked)));
}

#[test]
fn an_unrelated_revocation_leaves_the_graft_alone() {
    let mut r = Rig::demo();
    r.observing();
    assert_eq!(r.ctl.watch_revocations(&revoked(&[&fixtures::hex_of('9')]), &mut r.sim, r.now).expect("watch"), 0);
    assert_eq!(r.state(CATALOG_GRAFT_ID), Some(GraftState::Observing));
    // The same text again is a no-op.
    let pushes = r.ctl.pushes().len();
    assert_eq!(r.ctl.watch_revocations(&revoked(&[&fixtures::hex_of('9')]), &mut r.sim, r.now).expect("watch"), 0);
    assert_eq!(r.ctl.pushes().len(), pushes);
}

#[test]
fn an_unparseable_file_keeps_the_previous_list_and_alerts() {
    let mut r = Rig::demo();
    let m = fixtures::module("wg-normalize").sha256;
    r.ctl.watch_revocations(&revoked(&[&m]), &mut r.sim, r.now).expect("watch");
    assert!(r.ctl.watch_revocations("version = one\n", &mut r.sim, r.now).is_err());
    assert!(r.ctl.revocations().digest(&m), "the previous list stays in force");
    assert!(r.ctl.alerts().any(|(_, a)| a.contains("REVOCATIONS_UNPARSEABLE")));
}

#[test]
fn a_certified_but_never_loaded_graft_is_marked_revoked_without_a_push() {
    let mut r = Rig::demo();
    let gid = r.register_d1();
    let m = fixtures::module("wg-normalize").sha256;
    r.ctl.watch_revocations(&revoked(&[&m]), &mut r.sim, r.now).expect("watch");
    assert_eq!(r.state(&gid), Some(GraftState::Unloaded(UnloadReason::Revoked)));
    assert!(r.ctl.pushes().is_empty());
    assert!(r.ctl.ledger().entries().iter().any(|e| e.transition == Transition::Revoke && e.data["unloaded"] == false));
}

#[test]
fn the_revocations_format_is_compatible_with_the_verifier() {
    let text = revoked(&[&fixtures::hex_of('a'), "keyid:k1", "approver:a1"]);
    let r = Revocations::parse(&text).expect("parse");
    assert!(r.digest(&fixtures::hex_of('a')) && r.key_ids.contains("k1") && r.approvers.contains("a1"));
    // The verifier parses the same file (digest entries are what it acts on).
    let v = wg_verifier::policy::Revocations::parse(&text).expect("verifier parses it");
    assert!(v.contains(&fixtures::hex_of('a')));
    assert!(Revocations::parse("version = 1\nrevoked = [\"nonsense\"]").is_err());
    assert!(Revocations::parse(DEFAULT_REVOCATIONS).expect("shipped").digests.is_empty());
}
