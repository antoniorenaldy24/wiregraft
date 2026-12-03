//! Tasks 3 and 4: ECDS resources, `vm_id`, `version_info`, WORKERS_READY, rollback, the first canary trio,
//! ungraft via mode OFF, unload only at retire/expiry/revocation, ADS reconnect with expiry check; the
//! file writer's atomic swap; and a property test of the whole state machine.

mod common;

use std::collections::BTreeSet;

use common::*;
use proptest::prelude::*;
use serde_json::Value;
use wg_controller::canary::CanaryKind;
use wg_controller::controller::{GraftState, UnloadReason};
use wg_controller::ecds::{resource_name, version_info, vm_id, AdsModel, EcdsSink, FileEcds, FileStep};
use wg_controller::events::EventType;
use wg_controller::fixtures::{self, CATALOG_GRAFT_ID};
use wg_controller::ledger::{verify_chain, Transition};
use wg_controller::sim::Behavior;
use wg_controller::types::Mode;

fn base_vm() -> String {
    format!("wg-{}-slot1", &fixtures::module("wg-normalize").sha256[..12])
}

#[test]
fn vm_id_and_version_info_formats() {
    let sha = fixtures::hex_of('a');
    assert_eq!(vm_id(&sha, "slot1", None), "wg-aaaaaaaaaaaa-slot1");
    assert_eq!(vm_id(&sha, "slot1", Some(3)), "wg-aaaaaaaaaaaa-slot1-r3");
    assert_eq!(version_info("graft-20261203-001", Mode::Enforce, 7), "graft-20261203-001.ENFORCE.7");
    assert_eq!(resource_name("slot1"), "wg.graft.slot1");
}

#[test]
fn activation_waits_for_workers_ready_then_the_first_trio() {
    let mut r = Rig::demo();
    let (s, _) = r.room();
    r.ctl.room_break(&s, &mut r.sim, r.now).expect("break");
    // Pushed, but no worker has configured yet.
    let first = r.sim.pushes.first().map(|(_, p)| p.clone()).expect("push");
    assert_eq!((first.mode, first.vm_id.as_str(), first.generation), (Mode::Observe, base_vm().as_str(), 1));
    assert_eq!(first.version_info, format!("{CATALOG_GRAFT_ID}.OBSERVE.1"));
    assert_eq!(r.state(CATALOG_GRAFT_ID), Some(GraftState::Certified));
    // The healthy canary fails once: workers are ready, but the activation is not Active yet.
    r.sim.script(CanaryKind::Healthy, Behavior::Fail, 1);
    r.run(100, 10);
    assert_eq!(r.state(CATALOG_GRAFT_ID), Some(GraftState::Certified), "Active only after a trio passes");
    let states: Vec<String> = r.ctl.events().all().filter(|e| e.kind == EventType::Activation).filter_map(|e| e.activation.as_ref()).map(|a| format!("{:?}", a.state)).collect();
    assert_eq!(states, vec!["Pushing", "WorkersReady"]);
    // The next trio (5 s later) passes.
    r.run(5_100, 100);
    assert_eq!(r.state(CATALOG_GRAFT_ID), Some(GraftState::Observing));
    let ready = r.ctl.events().all().filter_map(|e| e.activation.as_ref()).find(|a| format!("{:?}", a.state) == "WorkersReady").cloned().expect("ready");
    assert_eq!((ready.k, ready.n), (2, 2), "WORKERS_READY at N + workers");
    assert!(r.ctl.ledger().entries().iter().any(|e| e.transition == Transition::ObserveStart));
}

#[test]
fn workers_ready_needs_both_the_configure_delta_and_the_config_dump_version() {
    let mut r = Rig::demo();
    r.sim.workers = 1; // only one of two workers configures
    let (s, _) = r.room();
    r.ctl.room_break(&s, &mut r.sim, r.now).expect("break");
    r.run(1_900, 10);
    assert_eq!(r.state(CATALOG_GRAFT_ID), Some(GraftState::Certified));
    assert!(r.ctl.activation_in_progress());
}

#[test]
fn no_workers_ready_within_2_s_rolls_back_with_activation_timeout() {
    let mut r = Rig::demo();
    r.sim.never_ready = true;
    let (s, _) = r.room();
    r.ctl.room_break(&s, &mut r.sim, r.now).expect("break");
    let t0 = r.now;
    r.run(2_100, 10);
    assert!(!r.ctl.activation_in_progress());
    let pushes: Vec<_> = r.ctl.pushes().iter().map(|p| (p.why, p.resource.module.name.clone(), p.at_ms - t0)).collect();
    assert_eq!(pushes.len(), 2, "{pushes:?}");
    assert_eq!(pushes[1].0, "rollback");
    assert!(pushes[1].2 >= 2_000 && pushes[1].2 <= 2_020, "rolled back at {} ms", pushes[1].2);
    // Nothing was loaded before: the rollback restores wg-passthrough.
    assert_eq!(pushes[1].1, "wg-passthrough");
    let g = r.ctl.graft(CATALOG_GRAFT_ID).expect("graft");
    assert_eq!(g.state, GraftState::Certified);
    assert!(g.last_error.as_deref().unwrap_or("").contains("ACTIVATION_TIMEOUT"));
    assert!(r.ctl.events().all().any(|e| e.activation.as_ref().is_some_and(|a| format!("{:?}", a.state) == "RolledBack")));
    assert!(r.ctl.ledger().entries().iter().any(|e| e.transition == Transition::RePush && e.data["reason"] == "ACTIVATION_TIMEOUT"));
}

#[test]
fn a_promotion_that_times_out_rolls_back_to_the_observe_config() {
    let mut r = Rig::demo();
    let (s, c) = r.promoted();
    r.sim.never_ready = true;
    let a = r.demo_a2(&s, &c);
    r.ctl.activate(CATALOG_GRAFT_ID, a, Rig::demo_session(), &mut r.sim, r.now).expect("A2 accepted");
    r.run(2_100, 10);
    let last = r.ctl.pushes().last().expect("push").clone();
    assert_eq!((last.why, last.resource.mode, last.resource.vm_id.as_str()), ("rollback", Mode::Observe, base_vm().as_str()));
    assert_eq!(r.state(CATALOG_GRAFT_ID), Some(GraftState::Observing));
}

#[test]
fn ungraft_pushes_the_same_module_with_mode_off_and_keeps_vm_id() {
    let mut r = Rig::demo();
    r.observing();
    r.ctl.ungraft(CATALOG_GRAFT_ID, Transition::Ungraft, "operator", &mut r.sim, r.now).expect("ungraft");
    let p = r.ctl.pushes().last().expect("push").resource.clone();
    assert_eq!((p.mode, p.module.name.as_str(), p.vm_id.as_str()), (Mode::Off, "wg-normalize", base_vm().as_str()));
    assert_eq!(p.version_info, format!("{CATALOG_GRAFT_ID}.OFF.{}", p.generation));
    let g = r.ctl.graft(CATALOG_GRAFT_ID).expect("graft");
    assert_eq!(p.plugin_config.sha256, g.cert.plugin_config_off, "the OFF config is the certified one");
    assert_eq!(g.state, GraftState::Off);
    // Re-entering OBSERVE reuses the same VM.
    r.ctl.auto_a1(CATALOG_GRAFT_ID, &mut r.sim, r.now).expect("A1 again");
    r.run(200, 10);
    assert_eq!(r.state(CATALOG_GRAFT_ID), Some(GraftState::Observing));
    assert!(r.ctl.pushes().iter().filter(|p| !p.resource.is_passthrough()).all(|p| p.resource.vm_id == base_vm()));
}

#[test]
fn expiry_unloads_to_passthrough_and_reconnect_never_resurrects() {
    let mut r = Rig::demo();
    r.observing_d1();
    let expires = r.ctl.graft(CATALOG_GRAFT_ID).expect("graft").cert.expires_at_s * 1000;
    // ADS reconnect before expiry: same state re-pushed with a new version_info.
    let before = r.ctl.pushes().len();
    r.ctl.on_ads_reconnect(&mut r.sim, r.now);
    let p = r.ctl.pushes().last().expect("push").resource.clone();
    assert_eq!(r.ctl.pushes().len(), before + 1);
    assert_eq!((p.mode, p.vm_id.as_str()), (Mode::Observe, base_vm().as_str()));
    assert_eq!(p.version_info, format!("{CATALOG_GRAFT_ID}.OBSERVE.{}", p.generation));
    assert!(r.ctl.ledger().entries().iter().any(|e| e.transition == Transition::RePush && e.data["reason"] == "ads_reconnect"));
    // Jump past expiry and reconnect before any tick: the expiry check runs first.
    r.now = expires + 1;
    r.sim.set_now(r.now);
    r.ctl.on_ads_reconnect(&mut r.sim, r.now);
    let p = r.ctl.pushes().last().expect("push").clone();
    assert_eq!((p.why, p.resource.module.name.as_str()), ("unload", "wg-passthrough"));
    assert_eq!(r.state(CATALOG_GRAFT_ID), Some(GraftState::Unloaded(UnloadReason::Expired)));
    let n = r.ctl.pushes().len();
    r.ctl.on_ads_reconnect(&mut r.sim, r.now);
    assert!(r.ctl.pushes()[n..].iter().all(|p| p.resource.is_passthrough()), "an expired graft is never re-pushed");
    assert!(r.ctl.ledger().entries().iter().any(|e| e.transition == Transition::Expire));
}

#[test]
fn the_timer_expires_a_graft_at_expires_at() {
    let mut r = Rig::demo();
    r.observing_d1();
    let expires = r.ctl.graft(CATALOG_GRAFT_ID).expect("graft").cert.expires_at_s * 1000;
    r.now = expires - 500;
    r.step(0);
    assert_eq!(r.state(CATALOG_GRAFT_ID), Some(GraftState::Observing));
    r.step(500);
    assert_eq!(r.state(CATALOG_GRAFT_ID), Some(GraftState::Unloaded(UnloadReason::Expired)));
    assert!(r.ctl.events().all().any(|e| e.kind == EventType::Expired));
}

#[test]
fn file_ecds_writes_a_complete_discovery_response() {
    let dir = std::env::temp_dir().join(format!("wgc-ecds-{}", wg_controller::canon::random_hex16().expect("rng")));
    std::fs::create_dir_all(&dir).expect("dir");
    let mut r = Rig::demo();
    r.observing();
    let res = r.ctl.pushes().last().expect("push").resource.clone();
    let mut f = FileEcds::new(&dir, "slot1");
    f.push(&res).expect("push");
    let v: Value = serde_json::from_slice(&std::fs::read(f.target()).expect("file")).expect("json");
    assert_eq!(v["version_info"], res.version_info);
    let tec = &v["resources"][0];
    assert_eq!(tec["@type"], "type.googleapis.com/envoy.config.core.v3.TypedExtensionConfig");
    assert_eq!(tec["name"], "wg.graft.slot1");
    let cfg = &tec["typed_config"]["config"];
    assert_eq!(cfg["vm_config"]["vm_id"], base_vm());
    assert_eq!(cfg["failure_policy"], "FAIL_OPEN");
    assert_eq!(cfg["allow_on_headers_stop_iteration"], true);
    assert!(cfg.get("fail_open").is_none());
    assert_eq!(cfg["configuration"]["value"].as_str().map(|s| wg_controller::canon::sha256_hex(s.as_bytes())), Some(res.plugin_config.sha256.clone()));
    std::fs::remove_dir_all(&dir).ok();
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(48))]

    // ECDS atomic swap: whatever step fails, the target is either the previous complete file or the new
    // one, it always parses, and no temporary file is left behind.
    #[test]
    fn file_ecds_swaps_atomically(faults in proptest::collection::vec(proptest::option::of(0u8..4), 1..12)) {
        let dir = std::env::temp_dir().join(format!("wgc-swap-{}", wg_controller::canon::random_hex16().expect("rng")));
        std::fs::create_dir_all(&dir).expect("dir");
        let mut r = Rig::demo();
        r.observing();
        let base = r.ctl.pushes().last().expect("push").resource.clone();
        let mut f = FileEcds::new(&dir, "slot1");
        let mut last_ok: Option<String> = None;
        for (i, fault) in faults.iter().enumerate() {
            let mut res = base.clone();
            res.generation = i as u64 + 10;
            res.version_info = version_info(CATALOG_GRAFT_ID, Mode::Observe, res.generation);
            if let Some(k) = fault {
                f.inject_fault([FileStep::Create, FileStep::Write, FileStep::Sync, FileStep::Rename][*k as usize]);
            }
            let ok = f.push(&res).is_ok();
            prop_assert_eq!(ok, fault.is_none());
            if ok {
                last_ok = Some(res.version_info.clone());
            }
            match &last_ok {
                None => prop_assert!(!f.target().exists()),
                Some(v) => {
                    let text = std::fs::read(f.target()).expect("target");
                    let parsed: Value = serde_json::from_slice(&text).expect("the target always parses");
                    prop_assert_eq!(parsed["version_info"].as_str(), Some(v.as_str()));
                }
            }
            let tmp = std::fs::read_dir(&dir).expect("dir").filter_map(Result::ok).filter(|e| e.file_name().to_string_lossy().ends_with(".tmp")).count();
            prop_assert_eq!(tmp, 0);
        }
        std::fs::remove_dir_all(&dir).ok();
    }
}

#[test]
fn ads_model_only_accepts_pushes_on_a_connected_stream() {
    let mut r = Rig::demo();
    r.observing();
    let res = r.ctl.pushes().last().expect("push").resource.clone();
    let mut ads = AdsModel::default();
    assert!(ads.push(&res).is_err());
    ads.connect();
    ads.push(&res).expect("push");
    ads.ack("other");
    assert_eq!(ads.acked_version, None);
    ads.ack(&res.version_info);
    assert_eq!(ads.acked_version.as_deref(), Some(res.version_info.as_str()));
}

// ---------------------------------------------------------------- the state machine, as a property

#[derive(Debug, Clone)]
enum Op {
    Tick(u64),
    Traffic(u64),
    VetoTraffic,
    A2,
    Ungraft,
    A1,
    HealthyFail(usize),
    DriftFail(usize),
    VmFailure,
    LocalFiveXx,
    Reconnect,
    Restart,
    NeverReady(bool),
    Revoke,
    JumpPastExpiry,
}

fn op() -> impl Strategy<Value = Op> {
    prop_oneof![
        6 => (10u64..6_000).prop_map(Op::Tick),
        4 => (1u64..25).prop_map(Op::Traffic),
        1 => Just(Op::VetoTraffic),
        2 => Just(Op::A2),
        1 => Just(Op::Ungraft),
        2 => Just(Op::A1),
        1 => (1usize..4).prop_map(Op::HealthyFail),
        1 => (1usize..5).prop_map(Op::DriftFail),
        1 => Just(Op::VmFailure),
        1 => Just(Op::LocalFiveXx),
        1 => Just(Op::Reconnect),
        1 => Just(Op::Restart),
        1 => any::<bool>().prop_map(Op::NeverReady),
        1 => Just(Op::Revoke),
        1 => Just(Op::JumpPastExpiry),
    ]
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(40))]

    #[test]
    fn the_controller_state_machine_keeps_its_invariants(ops in proptest::collection::vec(op(), 1..40)) {
        let mut r = Rig::demo();
        let (session, code) = r.room();
        r.ctl.room_break(&session, &mut r.sim, r.now).expect("break");
        let expires_ms = r.ctl.graft(CATALOG_GRAFT_ID).expect("graft").cert.expires_at_s * 1000;
        let names = r.sim.names.clone();
        for o in &ops {
            match o {
                Op::Tick(ms) => r.run(*ms, 100),
                Op::Traffic(s) => r.traffic(*s, 10, 3, 0, 0),
                Op::VetoTraffic => r.traffic(1, 10, 3, 1, 0),
                Op::A2 => {
                    let a = r.demo_a2(&session, &code);
                    let _ = r.ctl.activate(CATALOG_GRAFT_ID, a, Rig::demo_session(), &mut r.sim, r.now);
                }
                Op::Ungraft => {
                    let _ = r.ctl.ungraft(CATALOG_GRAFT_ID, Transition::Ungraft, "test", &mut r.sim, r.now);
                }
                Op::A1 => {
                    let _ = r.ctl.auto_a1(CATALOG_GRAFT_ID, &mut r.sim, r.now);
                }
                Op::HealthyFail(n) => r.sim.script(CanaryKind::Healthy, Behavior::Fail, *n),
                Op::DriftFail(n) => r.sim.script(CanaryKind::Drift, Behavior::Fail, *n),
                Op::VmFailure => r.sim.bump(&names.vm_failures, 1),
                Op::LocalFiveXx => r.sim.bump(&names.local_5xx, 1),
                Op::Reconnect => r.ctl.on_ads_reconnect(&mut r.sim, r.now),
                Op::Restart => r.sim.restart(),
                Op::NeverReady(b) => r.sim.never_ready = *b,
                Op::Revoke => {
                    let m = fixtures::module("wg-normalize").sha256;
                    let _ = r.ctl.watch_revocations(&format!("version = 1\nrevoked = [\"{m}\"]"), &mut r.sim, r.now);
                }
                Op::JumpPastExpiry => {
                    r.now = r.now.max(expires_ms);
                    r.step(10);
                }
            }
            check_invariants(&r, expires_ms)?;
        }
    }
}

fn check_invariants(r: &Rig, expires_ms: u64) -> Result<(), TestCaseError> {
    let pushes = r.ctl.pushes();
    // Generations strictly increase; version_info is <graft>.<mode>.<generation>.
    for w in pushes.windows(2) {
        prop_assert!(w[1].resource.generation > w[0].resource.generation);
    }
    let base = base_vm();
    let mut enforce_allowed = false;
    let entries = r.ctl.ledger().entries();
    for p in pushes {
        let res = &p.resource;
        let gid = res.graft_id.clone().unwrap_or_else(|| "passthrough".into());
        prop_assert_eq!(&res.version_info, &format!("{gid}.{}.{}", res.mode.as_str(), res.generation));
        prop_assert_eq!(res.failure_policy.as_str(), "FAIL_OPEN");
        if res.is_passthrough() {
            // wg-passthrough only at retire, expiry or revocation (or a rollback to what was there before).
            prop_assert!(matches!(p.why, "unload" | "rollback" | "re-push"), "passthrough pushed by {}", p.why);
        } else {
            // The graft's VM id is the base id, or base-r<gen> after a VM-trap recovery.
            prop_assert!(res.vm_id == base || res.vm_id.starts_with(&format!("{base}-r")), "vm_id {}", res.vm_id);
            // Never pushed at or after expiry.
            prop_assert!(p.at_ms < expires_ms, "graft config pushed after expiry");
        }
        if res.mode == Mode::Enforce && p.why == "activation" {
            // ENFORCE only after a promotion record and an A2 in the ledger.
            enforce_allowed = entries.iter().any(|e| e.transition == Transition::Promotion) && entries.iter().any(|e| e.transition == Transition::A2);
            prop_assert!(enforce_allowed, "ENFORCE pushed without promotion record and A2");
        }
    }
    let _ = enforce_allowed;
    // Transitions only, chained and signed.
    let key = r.ctl.ledger().key();
    prop_assert!(verify_chain(entries, key.keyid(), &key.verifying_key()).is_ok());
    // At most one graft per slot; a loaded graft is the slot holder.
    let g = r.ctl.graft(CATALOG_GRAFT_ID);
    if let (Some(g), Some(slot)) = (g, r.ctl.slot("slot1")) {
        if g.state.loaded() {
            prop_assert_eq!(slot.graft_id.as_deref(), Some(CATALOG_GRAFT_ID));
        }
        if matches!(g.state, GraftState::Unloaded(_)) {
            prop_assert!(slot.graft_id.is_none() && slot.activation.is_none());
        }
    }
    // Sequence numbers of events are unique and increasing.
    let seqs: Vec<u64> = r.ctl.events().all().map(|e| e.seq).collect();
    prop_assert!(seqs.windows(2).all(|w| w[1] > w[0]));
    let distinct: BTreeSet<u64> = seqs.iter().copied().collect();
    prop_assert_eq!(distinct.len(), seqs.len());
    Ok(())
}
