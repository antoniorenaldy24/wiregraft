//! Task 7: approvals per `schemas/approval.json`, the demo scope (check 11), pairing codes, and the
//! production two-approver rule (REQ-T-04).

mod common;

use common::*;
use proptest::prelude::*;
use serde_json::{json, Value};
use wg_controller::approval::{is_pairing_code, is_room_session, is_sandbox_audience, new_pairing_code, Approval, ApproverClass, Phase, PAIRING_ALPHABET};
use wg_controller::controller::GraftState;
use wg_controller::fixtures::{self, CertSpec, CATALOG_GRAFT_ID, T0_MS};
use wg_controller::profile::ProfileName;
use wg_controller::types::{Identity, IdentityKind};

#[test]
fn a2_with_the_right_pairing_code_promotes_and_the_wrong_one_is_refused() {
    let mut r = Rig::demo();
    let (s, c) = r.promoted();
    let mut bad = r.demo_a2(&s, &c);
    bad.pairing_code = Some(if c == "ABCDEF" { "ABCDEG".into() } else { "ABCDEF".into() });
    let e = r.ctl.activate(CATALOG_GRAFT_ID, bad, Rig::demo_session(), &mut r.sim, r.now).expect_err("wrong code");
    assert_eq!((e.code, e.check), ("APPROVAL_INVALID", 6));
    r.enforce(&s, &c);
}

#[test]
fn accepted_approvals_validate_against_the_schema() {
    let mut r = Rig::demo();
    let (s, c) = r.promoted();
    let v = validator("approval.json", None);
    let a2 = r.demo_a2(&s, &c);
    assert!(v.is_valid(&a2.to_value()), "{:?}", errors(&v, &a2.to_value()));
    let keyed = r.keyed(Phase::PromoteEnforce);
    assert!(v.is_valid(&keyed.to_value()), "{:?}", errors(&v, &keyed.to_value()));
    // The automatic A1 the controller created is in the ledger; rebuild its shape and validate it.
    let auto = json!({
        "phase": "ENTER_OBSERVE", "cert_sha256": r.cert_sha(), "plugin_config_sha256": r.plugin_sha(false),
        "approver_class": "auto_demo", "approver_id": wg_controller::types::AUTO_DEMO_APPROVER_ID,
        "audience": fixtures::AUDIENCE, "ts": r.ts(), "nonce": "00112233445566778899aabbccddeeff",
    });
    assert!(v.is_valid(&auto), "{:?}", errors(&v, &auto));
    r.enforce(&s, &c);
}

#[test]
fn approvals_are_parsed_strictly() {
    let r = Rig::demo();
    let base = r.keyed(Phase::EnterObserve).to_value();
    let mut extra = base.clone();
    extra["surprise"] = json!(1);
    assert!(Approval::from_value(&extra).is_err());
    let mut null = base.clone();
    null["challenge"] = Value::Null;
    assert!(Approval::from_value(&null).is_err());
    assert!(Approval::from_value(&json!([1])).is_err());
    assert!(Approval::from_value(&base).is_ok());
}

/// What Layer 2 enforces of the schema without the controller's state: shape (6), phase (5), and the
/// demo-scope rules the schema expresses (11).
fn layer2_structural(v: &Value) -> bool {
    let Ok(a) = Approval::from_value(v) else { return false };
    if a.check_shape().is_err() || a.check_phase(a.phase.mode()).is_err() {
        return false;
    }
    match a.approver_class {
        ApproverClass::SandboxDemo => is_sandbox_audience(&a.audience) && a.catalog_only == Some(true),
        ApproverClass::AutoDemo => a.phase == Phase::EnterObserve,
        ApproverClass::Keyed => true,
    }
}

fn mutate(v: &mut Value, which: u8) {
    let o = v.as_object_mut().expect("object");
    match which {
        0 => {
            o.remove("nonce");
        }
        1 => {
            o.insert("nonce".into(), json!("XYZ"));
        }
        2 => {
            o.insert("approver_class".into(), json!("root"));
        }
        3 => {
            o.insert("phase".into(), json!("PROMOTE_ENFORCE"));
        }
        4 => {
            o.insert("promotion_record_sha256".into(), json!(fixtures::hex_of('4')));
        }
        5 => {
            o.insert("signature".into(), json!({"keyid": "k", "sig": "AA=="}));
        }
        6 => {
            o.remove("signature");
        }
        7 => {
            o.insert("approver_class".into(), json!("auto_demo"));
        }
        8 => {
            o.insert("approver_class".into(), json!("sandbox_demo"));
        }
        9 => {
            o.insert("pairing_code".into(), json!("IIIIII"));
        }
        10 => {
            o.insert("room_session".into(), json!("room-x"));
        }
        11 => {
            o.insert("cert_sha256".into(), json!(graft_ir::EMPTY_SHA256_HEX));
        }
        12 => {
            o.insert("audience".into(), json!("prod-1"));
        }
        13 => {
            o.insert("catalog_only".into(), json!(false));
        }
        14 => {
            o.insert("approver_id".into(), json!(""));
        }
        15 => {
            o.insert("extra".into(), json!(true));
        }
        16 => {
            o.insert("challenge".into(), json!("abc"));
        }
        _ => {}
    }
}

fn approval_schema() -> &'static jsonschema::Validator {
    static V: std::sync::OnceLock<jsonschema::Validator> = std::sync::OnceLock::new();
    V.get_or_init(|| validator("approval.json", None))
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(64))]
    // Everything the JSON Schema refuses, Layer 2 refuses (soundness of the split across checks 5, 6, 11).
    #[test]
    fn layer2_refuses_whatever_the_schema_refuses(start in 0u8..3, muts in proptest::collection::vec(0u8..18, 1..4)) {
        let r = Rig::demo();
        let fill = |mut a: Approval| {
            a.cert_sha256 = fixtures::hex_of('a');
            a.plugin_config_sha256 = fixtures::hex_of('b');
            if a.approver_class == ApproverClass::Keyed {
                fixtures::sign_approval(&mut a, &fixtures::approver_key(), fixtures::APPROVER_KEYID);
            }
            a.to_value()
        };
        let mut v = match start {
            0 => fill(r.keyed(Phase::EnterObserve)),
            1 => fill(r.demo_a2("room-1:abcd1234", "ABCD23")),
            _ => json!({
                "phase": "ENTER_OBSERVE", "cert_sha256": fixtures::hex_of('a'), "plugin_config_sha256": fixtures::hex_of('b'),
                "approver_class": "auto_demo", "approver_id": "auto_demo:demo", "audience": "sandbox-room-1",
                "ts": "2026-12-03T00:00:00Z", "nonce": "00112233445566778899aabbccddeeff",
            }),
        };
        // The demo A2 here has no promotion record yet; give it one so the base is schema-valid.
        if start == 1 {
            v["promotion_record_sha256"] = json!(fixtures::hex_of('c'));
        }
        let schema = approval_schema();
        prop_assert!(schema.is_valid(&v) && layer2_structural(&v), "base {}", v);
        for m in muts {
            mutate(&mut v, m);
        }
        if !schema.is_valid(&v) {
            prop_assert!(!layer2_structural(&v), "schema refuses but Layer 2 accepts: {}", v);
        }
    }

    #[test]
    fn pairing_codes_use_the_schema_alphabet(_n in 0u8..50) {
        let c = new_pairing_code().expect("code");
        prop_assert!(is_pairing_code(&c));
        prop_assert!(c.bytes().all(|b| PAIRING_ALPHABET.contains(&b)));
        prop_assert!(!c.contains('I') && !c.contains('O') && !c.contains('0') && !c.contains('1'));
    }
}

#[test]
fn patterns_match_the_schema() {
    assert!(is_room_session("room-1:abcd") && !is_room_session("room-1:abc") && !is_room_session("room-:abcd") && !is_room_session("room-1:ABCD"));
    assert!(is_sandbox_audience("sandbox-room-12") && !is_sandbox_audience("sandbox-room-") && !is_sandbox_audience("sandbox-room-1x"));
    assert!(is_pairing_code("ABCD23") && !is_pairing_code("ABCD2") && !is_pairing_code("ABCDI3"));
}

#[test]
fn approver_and_requester_are_compared_on_server_set_identities() {
    let mut r = Rig::demo();
    let entry = r.ctl.config().catalog.first().cloned().expect("catalog");
    // The keyed approver registers the graft itself, then tries to approve it.
    r.ctl.register(&entry.ir, entry.cert, Identity::new(IdentityKind::Keyed, fixtures::APPROVER_ID), None, true, r.now).expect("register");
    let a = r.keyed(Phase::EnterObserve);
    let e = r.ctl.activate(CATALOG_GRAFT_ID, a, Identity::new(IdentityKind::Keyed, "whatever-the-body-says"), &mut r.sim, r.now).expect_err("same identity");
    assert_eq!(e.code, "APPROVAL_INVALID");
    assert!(e.detail.contains("same identity"));
}

#[test]
fn a_nonce_is_single_use() {
    let mut r = Rig::demo();
    let gid = r.register_d1();
    let a = r.keyed(Phase::EnterObserve);
    r.ctl.activate(&gid, a.clone(), Identity::new(IdentityKind::Keyed, fixtures::APPROVER_ID), &mut r.sim, r.now).expect("first use");
    r.run(200, 10);
    r.ctl.ungraft(&gid, wg_controller::ledger::Transition::Ungraft, "test", &mut r.sim, r.now).expect("ungraft");
    let e = r.ctl.activate(&gid, a, Identity::new(IdentityKind::Keyed, fixtures::APPROVER_ID), &mut r.sim, r.now).expect_err("replay");
    assert!(e.detail.contains("nonce"), "{e}");
}

#[test]
fn production_needs_keyed_approvals_and_two_approvers_for_a2() {
    let audience = "prod-eu-1";
    let mut r = Rig::new(ProfileName::Production, audience);
    let second = ed25519_dalek::SigningKey::from_bytes(&[21u8; 32]);
    r.ctl.register_keyed(wg_controller::policyfile::KeyedApprover {
        approver_id: "operator-2".into(),
        keyid: "operator-2-key".into(),
        public_key: second.verifying_key(),
        audiences: vec!["prod-*".into()],
    });
    let gid = r.register_d1();
    // auto_demo is out of scope under production.
    let e = r.ctl.auto_a1(&gid, &mut r.sim, r.now).expect_err("auto_demo");
    assert_eq!(e.code, "DEMO_APPROVAL_OUT_OF_SCOPE");
    let a1 = r.keyed(Phase::EnterObserve);
    r.ctl.activate(&gid, a1, Identity::new(IdentityKind::Keyed, fixtures::APPROVER_ID), &mut r.sim, r.now).expect("keyed A1");
    r.run(200, 10);
    assert_eq!(r.state(&gid), Some(GraftState::Observing));
    // Production dry run: T_min 10 min, V_min 200, S_min 1000, H_min 500, two distinct sources.
    for ip in ["10.0.0.1", "10.0.0.2"] {
        let mut line = tap_line(ip);
        r.ctl.ingest_tap(&mut line, r.now);
    }
    for _ in 0..610 {
        r.sim.observe_traffic("POST", "application/json", 20, 1, 0, 0);
        r.run(1_000, 1_000);
    }
    let rec = r.promotion_sha().expect("production promotion record");
    assert_eq!(r.ctl.graft(&gid).and_then(|g| g.promotion.as_ref()).map(|p| p.payload["profile"].clone()), Some(json!("production")));
    // First keyed A2: recorded, nothing pushed yet.
    let pushes = r.ctl.pushes().len();
    let a2 = r.keyed(Phase::PromoteEnforce);
    let v = r.ctl.activate(&gid, a2, Identity::new(IdentityKind::Keyed, fixtures::APPROVER_ID), &mut r.sim, r.now).expect("first A2");
    assert_eq!(v["state"], "awaiting_approver");
    assert_eq!(r.ctl.pushes().len(), pushes);
    // The same approver again does not count twice.
    let again = r.keyed(Phase::PromoteEnforce);
    let v = r.ctl.activate(&gid, again, Identity::new(IdentityKind::Keyed, fixtures::APPROVER_ID), &mut r.sim, r.now).expect("same approver");
    assert_eq!(v["state"], "awaiting_approver");
    // A second, distinct keyed approver: ENFORCE is pushed.
    let mut a = r.keyed(Phase::PromoteEnforce);
    a.approver_id = "operator-2".into();
    a.promotion_record_sha256 = Some(rec);
    fixtures::sign_approval(&mut a, &second, "operator-2-key");
    r.ctl.activate(&gid, a, Identity::new(IdentityKind::Keyed, "operator-2"), &mut r.sim, r.now).expect("second A2");
    r.run(200, 10);
    assert_eq!(r.state(&gid), Some(GraftState::Enforcing));
}

fn tap_line(ip: &str) -> Vec<u8> {
    use base64::Engine;
    let req = "POST /api/v1/items HTTP/1.1\r\ncontent-type: application/json\r\ncontent-length: 2\r\n\r\n{}";
    let resp = "HTTP/1.1 201 Created\r\ncontent-length: 0\r\n\r\n";
    let b = base64::engine::general_purpose::STANDARD;
    serde_json::to_vec(&json!({"socket_buffered_trace": {
        "connection": {"remote_address": {"socket_address": {"address": ip, "port_value": 1}}},
        "events": [{"read": {"data": {"as_bytes": b.encode(req)}}}, {"write": {"data": {"as_bytes": b.encode(resp)}}}],
        "read_truncated": false,
    }}))
    .expect("line")
}

#[test]
fn a_catalog_only_demo_approval_for_a_non_catalog_graft_is_out_of_scope() {
    let mut r = Rig::demo();
    let (s, c) = r.room();
    // A graft that is not in the catalog (another pointer, its own certificate).
    let ir = fixtures::normalize_ir("graft-20261203-050", &["/count"]);
    let cert = fixtures::graft_cert(&ir, &CertSpec::normalize(T0_MS));
    let gid = r.ctl.register(&ir, cert, Identity::new(IdentityKind::Room, &s), Some(&s), false, r.now).expect("register");
    r.ctl.auto_a1(&gid, &mut r.sim, r.now).expect("A1");
    r.run(200, 10);
    let g = r.ctl.graft(&gid).expect("graft").clone();
    let mut a = r.demo_a2(&s, &c);
    a.cert_sha256 = g.cert.cert_sha256.clone();
    a.phase = Phase::EnterObserve;
    a.promotion_record_sha256 = None;
    a.plugin_config_sha256 = g.cert.plugin_config_observe.clone();
    r.ctl.ungraft(&gid, wg_controller::ledger::Transition::Ungraft, "test", &mut r.sim, r.now).expect("ungraft");
    let e = r.ctl.activate(&gid, a, Rig::demo_session(), &mut r.sim, r.now).expect_err("non catalog");
    assert_eq!((e.code, e.check), ("DEMO_APPROVAL_OUT_OF_SCOPE", 11));
}
