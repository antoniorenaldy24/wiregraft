//! Task 2: Layer 2 checks 1–11 in order with exact codes (REQ-T-01), and the negative tests T-G1–T-G10.
//!
//! The T-G table itself is not in the controller spec files, so the numbering here follows the checks it
//! traces: T-G1 certificate, T-G2 tier, T-G3 plugin config, T-G4 approval phase, T-G5 approval validity,
//! T-G6 sandbox_demo scope, T-G7 slot and route, T-G8 runtime guard and effective config, T-G9 revoked
//! interpreter, T-G10 auto_demo used for A2.

mod common;

use std::collections::{BTreeMap, BTreeSet};

use graft_ir::{GraftIr, Tier};
use proptest::prelude::*;
use serde_json::{json, Value};
use wg_controller::approval::{Approval, ApproverClass, NonceStore, Phase};
use wg_controller::certs::InterpreterThresholds;
use wg_controller::ecds::WasmModule;
use wg_controller::envoy::RUNTIME_GUARD;
use wg_controller::error::Reject;
use wg_controller::fixtures::{self, CertSpec, AUDIENCE, CATALOG_GRAFT_ID, T0_MS};
use wg_controller::gate::{check_activatable, run, GateEnv, GateRequest, RoomState};
use wg_controller::ledger::LedgerKey;
use wg_controller::policyfile::{Approvers, Revocations};
use wg_controller::profile::{profile, ProfileName};
use wg_controller::promotion::{self, SignedRecord};
use wg_controller::sim::base_config_dump;
use wg_controller::types::{Identity, IdentityKind, Mode, RouteEntry, AUTO_DEMO_APPROVER_ID};
use wg_verifier::dsse::Envelope;

const ROOM: &str = "room-1:abcd1234";
const CODE: &str = "ABCD23";

/// Every input of one Layer 2 evaluation, valid by default (auto_demo A1 in the sandbox).
#[derive(Clone)]
struct Case {
    mode: Mode,
    cert: Envelope,
    ir: Value,
    approval: Approval,
    approver: Identity,
    requester: Identity,
    promotion: Option<SignedRecord>,
    graft_room: Option<String>,
    now_s: u64,
    profile: ProfileName,
    audience: String,
    revocations: Revocations,
    approvers: Approvers,
    routes: Vec<RouteEntry>,
    slots: BTreeMap<String, String>,
    nonces: NonceStore,
    catalog: BTreeSet<String>,
    rooms: BTreeMap<String, RoomState>,
    interpreter_certs: Vec<Envelope>,
    modules: Vec<WasmModule>,
    runtime: Result<Value, String>,
    config_dump: Result<Value, String>,
}

fn ts(s: u64) -> String {
    wg_controller::time::utc(s)
}

impl Case {
    fn new() -> Case {
        Case::for_audience(AUDIENCE, ProfileName::Demo)
    }

    fn for_audience(audience: &str, p: ProfileName) -> Case {
        let ir = fixtures::normalize_ir(CATALOG_GRAFT_ID, &["/limit"]);
        let spec = CertSpec { audience: audience.into(), ..CertSpec::normalize(T0_MS) };
        let cert = fixtures::graft_cert(&ir, &spec);
        let cert_sha = fixtures::payload_sha(&cert);
        let payload: Value = serde_json::from_slice(&cert.payload_bytes().expect("b64")).expect("json");
        let mut approvers = Approvers::parse(wg_controller::policyfile::DEFAULT_APPROVERS).expect("approvers");
        approvers.add_keyed(fixtures::keyed_approver(&["sandbox-room-*", "prod-*"]));
        let mut rooms = BTreeMap::new();
        rooms.insert(ROOM.into(), RoomState { room_session: ROOM.into(), pairing_code: CODE.into(), audience: audience.into(), last_activity_ms: T0_MS });
        Case {
            mode: Mode::Observe,
            approval: Approval {
                phase: Phase::EnterObserve,
                cert_sha256: cert_sha.clone(),
                plugin_config_sha256: payload["plugin_config_sha256"]["OBSERVE"].as_str().unwrap_or("").into(),
                promotion_record_sha256: None,
                approver_class: ApproverClass::AutoDemo,
                approver_id: AUTO_DEMO_APPROVER_ID.into(),
                audience: audience.into(),
                catalog_only: None,
                room_session: None,
                pairing_code: None,
                challenge: None,
                ts: ts(T0_MS / 1000),
                nonce: "0123456789abcdef0123456789abcdef".into(),
                signature: None,
            },
            approver: Identity::auto_demo(),
            requester: Identity::new(IdentityKind::Room, ROOM),
            promotion: None,
            graft_room: Some(ROOM.into()),
            cert,
            ir,
            now_s: T0_MS / 1000,
            profile: p,
            audience: audience.into(),
            revocations: Revocations::default(),
            approvers,
            routes: vec![fixtures::route()],
            slots: BTreeMap::new(),
            nonces: NonceStore::default(),
            catalog: [cert_sha].into_iter().collect(),
            rooms,
            interpreter_certs: vec![fixtures::interpreter_cert("wg-normalize"), fixtures::interpreter_cert("wg-block")],
            modules: fixtures::modules(),
            runtime: Ok(json!({"entries": {}})),
            config_dump: Ok(base_config_dump()),
        }
    }

    fn payload(&self) -> Value {
        serde_json::from_slice(&self.cert.payload_bytes().expect("b64")).expect("json")
    }

    fn run(&self) -> Result<Tier, Reject> {
        let ir: GraftIr = graft_ir::from_value(&self.ir).expect("ir");
        let thresholds = InterpreterThresholds::default();
        let req = GateRequest {
            mode: self.mode,
            cert: &self.cert,
            ir: &ir,
            approval: &self.approval,
            approver: &self.approver,
            requester: &self.requester,
            promotion: self.promotion.as_ref(),
            graft_room: self.graft_room.as_deref(),
        };
        let env = GateEnv {
            now_s: self.now_s,
            profile: profile(self.profile),
            audience: &self.audience,
            allow: &fixtures::allowlist(),
            revocations: &self.revocations,
            approvers: &self.approvers,
            routes: &self.routes,
            slots: &self.slots,
            nonces: &self.nonces,
            catalog: &self.catalog,
            rooms: &self.rooms,
            interpreter_certs: &self.interpreter_certs,
            modules: &self.modules,
            thresholds: &thresholds,
            runtime: &self.runtime,
            config_dump: &self.config_dump,
        };
        run(&req, &env).map(|p| p.tier)
    }

    fn expect(&self, check: u8, code: &str) -> Reject {
        let r = self.run().expect_err("must be refused");
        assert_eq!((r.check, r.code), (check, code), "{r}");
        r
    }

    /// Make this an A2 with a signed promotion record and a sandbox_demo approval.
    fn a2_demo(mut self) -> Case {
        let rec = promotion_record(&self.approval.cert_sha256);
        self.mode = Mode::Enforce;
        self.approval.phase = Phase::PromoteEnforce;
        self.approval.plugin_config_sha256 = self.payload()["plugin_config_sha256"]["ENFORCE"].as_str().unwrap_or("").into();
        self.approval.promotion_record_sha256 = Some(rec.sha256.clone());
        self.approval.approver_class = ApproverClass::SandboxDemo;
        self.approval.approver_id = "demo-1".into();
        self.approval.catalog_only = Some(true);
        self.approval.room_session = Some(ROOM.into());
        self.approval.pairing_code = Some(CODE.into());
        self.approver = Identity::new(IdentityKind::DemoSession, "demo-1");
        self.promotion = Some(rec);
        self
    }

    fn keyed(mut self) -> Case {
        self.approval.approver_class = ApproverClass::Keyed;
        self.approval.approver_id = fixtures::APPROVER_ID.into();
        self.approval.catalog_only = None;
        self.approval.room_session = None;
        self.approval.pairing_code = None;
        fixtures::sign_approval(&mut self.approval, &fixtures::approver_key(), fixtures::APPROVER_KEYID);
        self.approver = Identity::new(IdentityKind::Keyed, fixtures::APPROVER_ID);
        self
    }

    fn resign(&mut self) {
        if self.approval.approver_class == ApproverClass::Keyed {
            fixtures::sign_approval(&mut self.approval, &fixtures::approver_key(), fixtures::APPROVER_KEYID);
        }
    }
}

fn promotion_record(cert_sha: &str) -> SignedRecord {
    let payload = json!({
        "cert_sha256": cert_sha, "profile": "demo", "window_s": 20, "requests_seen": 200, "would_act_decided": 60, "vetoes": 0,
        "accepted_not_acted": 140, "undetermined": 0, "aborted": 0,
        "healthy_per_scope": [{"method": "POST", "media_type": "application/json", "count": 140}],
        "traffic_label": "synthetic", "ts": ts(T0_MS / 1000),
    });
    promotion::sign(&payload, &LedgerKey::from_seed(fixtures::LEDGER_SEED, fixtures::LEDGER_KEYID)).expect("record")
}

#[test]
fn a_valid_a1_passes_every_check() {
    assert_eq!(Case::new().run().expect("pass"), Tier::Normalize);
    assert_eq!(Case::new().keyed().run().expect("keyed A1 passes"), Tier::Normalize);
    assert_eq!(Case::new().a2_demo().run().expect("demo A2 passes"), Tier::Normalize);
    assert_eq!(Case::new().a2_demo().keyed().run().expect("keyed A2 passes"), Tier::Normalize);
}

#[test]
fn t_g1_certificate() {
    // Signed by a key that is not in the verifier allowlist.
    let mut c = Case::new();
    c.cert = fixtures::sign_with(wg_verifier::dsse::GRAFT_PAYLOAD_TYPE, &c.payload(), &ed25519_dalek::SigningKey::from_bytes(&[42u8; 32]), "intruder");
    assert_eq!(c.expect(1, "CERT_INVALID").status, 403);
    // Same keyid as the verifier, wrong key.
    let mut c = Case::new();
    c.cert = fixtures::sign_with(wg_verifier::dsse::GRAFT_PAYLOAD_TYPE, &c.payload(), &ed25519_dalek::SigningKey::from_bytes(&[42u8; 32]), fixtures::VERIFIER_KEYID);
    c.expect(1, "CERT_INVALID");
    // Expired, not yet valid, other audience, revoked verifier key, tampered payload, schema-invalid payload.
    let mut c = Case::new();
    c.now_s += 25 * 3600;
    c.expect(1, "CERT_INVALID");
    let mut c = Case::new();
    c.now_s -= 3600;
    c.expect(1, "CERT_INVALID");
    let mut c = Case::new();
    c.audience = "sandbox-room-2".into();
    c.expect(1, "CERT_INVALID");
    let mut c = Case::new();
    c.revocations = Revocations::parse(&format!("version = 1\nrevoked = [\"keyid:{}\"]", fixtures::VERIFIER_KEYID)).expect("rev");
    c.expect(1, "CERT_INVALID");
    let mut c = Case::new();
    let mut p = c.payload();
    p["verification"]["counterexamples"] = json!(1);
    c.cert = fixtures::sign_with(wg_verifier::dsse::GRAFT_PAYLOAD_TYPE, &p, &fixtures::verifier_key(), fixtures::VERIFIER_KEYID);
    c.expect(1, "CERT_INVALID");
    let mut c = Case::new();
    c.cert.payload = c.cert.payload.replace('A', "B");
    c.expect(1, "CERT_INVALID");
}

#[test]
fn t_g2_tier_is_re_derived() {
    // A string field is never NORMALIZE: tier() says REFUSE while the certificate says NORMALIZE.
    let mut c = Case::new();
    c.ir = fixtures::normalize_ir(CATALOG_GRAFT_ID, &["/name"]);
    let r = c.expect(2, "TIER_MISMATCH");
    assert!(r.detail.contains("REFUSE") && r.detail.contains("NORMALIZE"), "{}", r.detail);
    // A Block IR under a Normalize certificate.
    let mut c = Case::new();
    c.ir = fixtures::block_a1_ir(CATALOG_GRAFT_ID, "json_syntax_error");
    c.expect(2, "TIER_MISMATCH");
    // A route the controller has no schema for: REFUSE as well.
    let mut c = Case::new();
    c.routes.clear();
    c.expect(2, "TIER_MISMATCH");
}

#[test]
fn check_3_only_normalize_and_block_are_activatable() {
    // With a schema-valid certificate check 2 already catches REFUSE; check 3 stays as defense in depth.
    let r = check_activatable(Tier::Refuse).expect_err("refuse");
    assert_eq!((r.status, r.code, r.check), (403, "TIER_C_NOT_ACTIVATABLE", 3));
    assert!(check_activatable(Tier::Normalize).is_ok() && check_activatable(Tier::Block).is_ok());
}

#[test]
fn t_g3_plugin_config_must_match() {
    // Same tier, different IR: the plugin configuration (which embeds the IR) differs.
    let mut c = Case::new();
    c.ir = fixtures::normalize_ir(CATALOG_GRAFT_ID, &["/count"]);
    c.expect(4, "CONFIG_MISMATCH");
    // A certificate whose OBSERVE hash was computed for another config.
    let mut c = Case::new();
    let mut p = c.payload();
    p["plugin_config_sha256"]["OBSERVE"] = json!(fixtures::hex_of('3'));
    c.cert = fixtures::sign_with(wg_verifier::dsse::GRAFT_PAYLOAD_TYPE, &p, &fixtures::verifier_key(), fixtures::VERIFIER_KEYID);
    c.approval.cert_sha256 = fixtures::payload_sha(&c.cert);
    c.catalog = [c.approval.cert_sha256.clone()].into_iter().collect();
    c.expect(4, "CONFIG_MISMATCH");
    // Same IR, other graft_id.
    let mut c = Case::new();
    c.ir["graft_id"] = json!("graft-20261203-099");
    c.expect(4, "CONFIG_MISMATCH");
}

#[test]
fn t_g4_approval_phase() {
    // A1 used for an ENFORCE push.
    let mut c = Case::new();
    c.mode = Mode::Enforce;
    c.promotion = Some(promotion_record(&c.approval.cert_sha256));
    c.expect(5, "APPROVAL_PHASE");
    // A2 before any promotion record exists.
    let mut c = Case::new().a2_demo();
    c.promotion = None;
    let r = c.expect(5, "APPROVAL_PHASE");
    assert!(r.detail.contains("promotion record"));
    // A2 bound to another record, and a record for another certificate.
    let mut c = Case::new().a2_demo();
    c.approval.promotion_record_sha256 = Some(fixtures::hex_of('4'));
    c.expect(5, "APPROVAL_PHASE");
    let mut c = Case::new().a2_demo();
    let other = promotion_record(&fixtures::hex_of('5'));
    c.approval.promotion_record_sha256 = Some(other.sha256.clone());
    c.promotion = Some(other);
    c.expect(5, "APPROVAL_PHASE");
    // A1 carrying a promotion record hash.
    let mut c = Case::new();
    c.approval.promotion_record_sha256 = Some(fixtures::hex_of('4'));
    c.expect(5, "APPROVAL_PHASE");
}

#[test]
fn t_g5_approval_validity() {
    let base = Case::new().keyed();
    let mut cases: Vec<(&str, Case)> = Vec::new();
    let mut c = base.clone();
    c.requester = Identity::new(IdentityKind::Keyed, fixtures::APPROVER_ID);
    cases.push(("approver is the requester", c));
    let mut c = base.clone();
    c.nonces.consume(&c.approval.nonce.clone(), u64::MAX);
    cases.push(("nonce reused", c));
    let mut c = base.clone();
    c.approval.ts = ts(T0_MS / 1000 - 601);
    c.resign();
    cases.push(("older than TTL", c));
    let mut c = base.clone();
    c.approval.ts = ts(T0_MS / 1000 + 120);
    c.resign();
    cases.push(("dated in the future", c));
    let mut c = base.clone();
    c.approval.cert_sha256 = fixtures::hex_of('9');
    c.resign();
    cases.push(("other certificate", c));
    let mut c = base.clone();
    c.approval.plugin_config_sha256 = fixtures::hex_of('9');
    c.resign();
    cases.push(("other plugin config", c));
    let mut c = base.clone();
    c.approval.audience = "sandbox-room-9".into();
    c.resign();
    cases.push(("other audience", c));
    let mut c = base.clone();
    c.approval.approver_id = "someone-else".into();
    cases.push(("signature no longer covers the body", c));
    let mut c = base.clone();
    fixtures::sign_approval(&mut c.approval, &ed25519_dalek::SigningKey::from_bytes(&[3u8; 32]), fixtures::APPROVER_KEYID);
    cases.push(("signed by another key", c));
    let mut c = base.clone();
    fixtures::sign_approval(&mut c.approval, &fixtures::approver_key(), "unknown-keyid");
    cases.push(("keyid not in registry", c));
    let mut c = base.clone();
    c.revocations = Revocations::parse("version = 1\nrevoked = [\"approver:builder\"]").expect("rev");
    cases.push(("approver revoked", c));
    let mut c = base.clone();
    c.approvers.add_keyed(fixtures::keyed_approver(&["prod-*"]));
    cases.push(("approver not allowed for this audience", c));
    let mut c = base.clone();
    c.approval.signature = None;
    cases.push(("keyed without signature", c));
    let demo = Case::new().a2_demo();
    let mut c = demo.clone();
    c.approval.pairing_code = Some("ZZZZ99".into());
    cases.push(("wrong pairing code", c));
    let mut c = demo.clone();
    c.rooms.clear();
    cases.push(("room closed", c));
    let mut c = demo.clone();
    c.approver = Identity::new(IdentityKind::DemoSession, "demo-2");
    cases.push(("demo session does not match approver_id", c));
    let mut c = demo.clone();
    c.graft_room = Some("room-1:ffff0000".into());
    cases.push(("paired with another room session", c));
    let mut c = demo.clone();
    c.approval.signature = Some(wg_controller::approval::ApprovalSignature { keyid: "k".into(), sig: "AA==".into() });
    cases.push(("sandbox_demo carrying a signature", c));
    let mut c = Case::new();
    c.approval.approver_id = "auto".into();
    cases.push(("auto_demo with another approver_id", c));
    let mut c = Case::new();
    c.approval.nonce = "xyz".into();
    cases.push(("bad nonce", c));
    for (label, c) in cases {
        let r = c.run().expect_err(label);
        assert_eq!((r.check, r.code, r.status), (6, "APPROVAL_INVALID", 403), "{label}: {r}");
    }
}

#[test]
fn t_g6_sandbox_demo_out_of_scope() {
    // Targets an audience that is not sandbox-room-*.
    let mut c = Case::for_audience("prod-eu-1", ProfileName::Demo).a2_demo();
    c.approval.audience = "prod-eu-1".into();
    c.expect(11, "DEMO_APPROVAL_OUT_OF_SCOPE");
    // A graft outside the pre-certified catalog, or catalog_only false.
    let mut c = Case::new().a2_demo();
    c.catalog.clear();
    c.expect(11, "DEMO_APPROVAL_OUT_OF_SCOPE");
    let mut c = Case::new().a2_demo();
    c.approval.catalog_only = Some(false);
    c.expect(11, "DEMO_APPROVAL_OUT_OF_SCOPE");
    // Under the production profile.
    let c = Case::for_audience(AUDIENCE, ProfileName::Production).a2_demo();
    c.expect(11, "DEMO_APPROVAL_OUT_OF_SCOPE");
    // A deployment that does not enable the class.
    let mut c = Case::new().a2_demo();
    c.approvers.classes.remove("sandbox_demo");
    c.expect(11, "DEMO_APPROVAL_OUT_OF_SCOPE");
}

#[test]
fn t_g7_route_and_slot() {
    let mut c = Case::new();
    c.routes[0].guardable = false;
    let r = c.expect(7, "ROUTE_NOT_GUARDABLE");
    assert_eq!(r.status, 403);
    let mut c = Case::new();
    c.slots.insert("slot1".into(), "graft-20261203-777".into());
    assert_eq!(c.expect(7, "SLOT_BUSY").status, 409);
    // The graft that already holds the slot may change mode.
    let mut c = Case::new();
    c.slots.insert("slot1".into(), CATALOG_GRAFT_ID.into());
    assert!(c.run().is_ok());
}

#[test]
fn t_g8_runtime_guard_and_effective_config() {
    let mut c = Case::new();
    c.runtime = Ok(json!({"entries": {RUNTIME_GUARD: {"final_value": "false"}}}));
    assert_eq!(c.expect(8, "RUNTIME_GUARD").status, 409);
    let mut c = Case::new();
    c.runtime = Ok(json!({"entries": {RUNTIME_GUARD: {"final_value": "true"}}}));
    assert!(c.run().is_ok());
    let mut c = Case::new();
    c.runtime = Err("admin down".into());
    c.expect(8, "RUNTIME_GUARD");
    let mut c = Case::new();
    let mut d = base_config_dump();
    d["configs"].as_array_mut().expect("configs").push(json!({"@type": "type.googleapis.com/envoy.admin.v3.ClustersConfigDump", "static_clusters": [{"name": "extra"}]}));
    c.config_dump = Ok(d);
    assert_eq!(c.expect(9, "EFFECTIVE_CONFIG_DRIFT").status, 409);
    let mut c = Case::new();
    c.config_dump = Err("admin down".into());
    c.expect(9, "EFFECTIVE_CONFIG_DRIFT");
    // The ECDS slot and timestamps are not part of the effective config.
    let mut c = Case::new();
    let mut d = base_config_dump();
    d["configs"].as_array_mut().expect("configs").push(json!({"@type": "type.googleapis.com/envoy.admin.v3.EcdsConfigDump", "ecds_filters": [{"version_info": "x.OBSERVE.9"}]}));
    d["configs"][1]["static_listeners"][0]["last_updated"] = json!("2030-01-01T00:00:00Z");
    c.config_dump = Ok(d);
    assert!(c.run().is_ok());
}

#[test]
fn t_g9_interpreter_revoked_or_invalid() {
    let m = fixtures::module("wg-normalize").sha256;
    let mut c = Case::new();
    c.revocations = Revocations::parse(&format!("version = 1\nrevoked = [\"{m}\"]")).expect("rev");
    assert_eq!(c.expect(10, "INTERPRETER_REVOKED").status, 403);
    let mut c = Case::new();
    let icert = fixtures::payload_sha(&fixtures::interpreter_cert("wg-normalize"));
    c.revocations = Revocations::parse(&format!("version = 1\nrevoked = [\"{icert}\"]")).expect("rev");
    c.expect(10, "INTERPRETER_REVOKED");
    let mut c = Case::new();
    c.interpreter_certs.clear();
    c.expect(10, "INTERPRETER_CERT_INVALID");
    let mut c = Case::new();
    c.modules.retain(|m| m.name != "wg-normalize");
    c.expect(10, "INTERPRETER_CERT_INVALID");
    // Deprecated, below thresholds, or signed by a stranger: invalid (the hash no longer matches either).
    for payload in [fixtures::interpreter_payload("wg-normalize", "deprecated"), {
        let mut p = fixtures::interpreter_payload("wg-normalize", "active");
        p["fuzz_cpu_hours"] = json!(0.5);
        p
    }] {
        let env = fixtures::sign_with(wg_verifier::dsse::INTERPRETER_PAYLOAD_TYPE, &payload, &fixtures::verifier_key(), fixtures::VERIFIER_KEYID);
        let mut c = Case::new();
        let mut p = c.payload();
        p["interpreter"]["interpreter_cert_sha256"] = json!(fixtures::payload_sha(&env));
        c.cert = fixtures::sign_with(wg_verifier::dsse::GRAFT_PAYLOAD_TYPE, &p, &fixtures::verifier_key(), fixtures::VERIFIER_KEYID);
        c.approval.cert_sha256 = fixtures::payload_sha(&c.cert);
        c.interpreter_certs = vec![env];
        c.expect(10, "INTERPRETER_CERT_INVALID");
    }
}

#[test]
fn t_g10_auto_demo_is_never_valid_for_a2_or_outside_demo() {
    let mut c = Case::new().a2_demo();
    c.approval.approver_class = ApproverClass::AutoDemo;
    c.approval.approver_id = AUTO_DEMO_APPROVER_ID.into();
    c.approval.catalog_only = None;
    c.approval.room_session = None;
    c.approval.pairing_code = None;
    c.approver = Identity::auto_demo();
    let r = c.expect(11, "DEMO_APPROVAL_OUT_OF_SCOPE");
    assert!(r.detail.contains("A2"));
    let c = Case::for_audience(AUDIENCE, ProfileName::Production);
    c.expect(11, "DEMO_APPROVAL_OUT_OF_SCOPE");
    let mut c = Case::new();
    c.approvers.classes.remove("auto_demo");
    c.expect(11, "DEMO_APPROVAL_OUT_OF_SCOPE");
}

/// One injected fault per check, each breaking only its own check.
fn inject(c: &mut Case, check: u8) {
    match check {
        1 => c.cert = fixtures::sign_with(wg_verifier::dsse::GRAFT_PAYLOAD_TYPE, &c.payload(), &ed25519_dalek::SigningKey::from_bytes(&[42u8; 32]), "intruder"),
        2 => c.ir = fixtures::normalize_ir(CATALOG_GRAFT_ID, &["/name"]),
        4 => {
            if c.ir.pointer("/transforms/0/json_pointer") == Some(&json!("/limit")) {
                c.ir = fixtures::normalize_ir(CATALOG_GRAFT_ID, &["/count"]);
            }
        }
        5 => c.approval.promotion_record_sha256 = Some(fixtures::hex_of('4')),
        6 => {
            let n = c.approval.nonce.clone();
            c.nonces.consume(&n, u64::MAX);
        }
        7 => {
            c.slots.insert("slot1".into(), "graft-20261203-777".into());
        }
        8 => c.runtime = Ok(json!({"entries": {RUNTIME_GUARD: {"final_value": "false"}}})),
        9 => c.config_dump = Ok(json!({"configs": []})),
        10 => c.interpreter_certs.clear(),
        11 => c.profile = ProfileName::Production,
        _ => {}
    }
}

const CHECKS: [u8; 10] = [1, 2, 4, 5, 6, 7, 8, 9, 10, 11];

proptest! {
    #![proptest_config(ProptestConfig::with_cases(96))]
    // REQ-T-01: checks run in order and the first failing one answers.
    #[test]
    fn the_first_failing_check_answers(mask in 1u16..(1 << 10)) {
        let mut c = Case::new();
        let chosen: Vec<u8> = CHECKS.iter().enumerate().filter(|(i, _)| mask & (1 << i) != 0).map(|(_, k)| *k).collect();
        // Check 2 replaces the IR, which also covers what check 4 would have changed.
        for k in chosen.iter().rev() {
            inject(&mut c, *k);
        }
        let first = chosen.iter().copied().min().unwrap_or(0);
        let r = c.run().expect_err("a fault was injected");
        prop_assert_eq!(r.check, first, "{} for faults {:?}", r, chosen);
    }

    // No single fault is ever silently accepted.
    #[test]
    fn every_single_fault_is_refused(i in 0usize..10) {
        let mut c = Case::new();
        inject(&mut c, CHECKS[i]);
        prop_assert!(c.run().is_err());
    }
}
