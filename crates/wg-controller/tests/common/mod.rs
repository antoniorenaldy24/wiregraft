#![allow(dead_code)]
//! Shared rig: a controller and a simulated Envoy on one clock.

use serde_json::{json, Value};
use wg_controller::approval::{Approval, ApproverClass, Phase};
use wg_controller::controller::{Controller, GraftState};
use wg_controller::fixtures::{self, AUDIENCE, CATALOG_GRAFT_ID, T0_MS};
use wg_controller::profile::ProfileName;
use wg_controller::sim::SimEnvoy;
use wg_controller::types::{Identity, IdentityKind};

pub struct Rig {
    pub ctl: Controller,
    pub sim: SimEnvoy,
    pub now: u64,
}

impl Rig {
    pub fn new(profile: ProfileName, audience: &str) -> Rig {
        let (ctl, sim) = fixtures::sandbox(profile, audience).expect("sandbox");
        Rig { ctl, sim, now: T0_MS }
    }

    pub fn demo() -> Rig {
        Rig::new(ProfileName::Demo, AUDIENCE)
    }

    pub fn step(&mut self, ms: u64) {
        self.now += ms;
        self.sim.set_now(self.now);
        self.ctl.tick(&mut self.sim, self.now);
    }

    /// Advance `total_ms` in steps of `step_ms`.
    pub fn run(&mut self, total_ms: u64, step_ms: u64) {
        let end = self.now + total_ms;
        while self.now < end {
            self.step(step_ms.min(end - self.now));
        }
    }

    pub fn state(&self, gid: &str) -> Option<GraftState> {
        self.ctl.graft(gid).map(|r| r.state)
    }

    pub fn room(&mut self) -> (String, String) {
        let v = self.ctl.open_room(&mut self.sim, self.now).expect("room");
        (v["room_session"].as_str().unwrap_or("").to_string(), v["pairing_code"].as_str().unwrap_or("").to_string())
    }

    /// Open a room, break it, and run until the catalog graft observes.
    pub fn observing(&mut self) -> (String, String) {
        let (s, c) = self.room();
        self.ctl.room_break(&s, &mut self.sim, self.now).expect("break");
        self.run(200, 10);
        assert_eq!(self.state(CATALOG_GRAFT_ID), Some(GraftState::Observing), "alerts: {:?}", self.ctl.alerts().collect::<Vec<_>>());
        (s, c)
    }

    /// The catalog graft for a D1 requester (no room, so no room idle timer), observing.
    pub fn observing_d1(&mut self) {
        let gid = self.register_d1();
        self.ctl.auto_a1(&gid, &mut self.sim, self.now).expect("A1");
        self.run(200, 10);
        assert_eq!(self.state(&gid), Some(GraftState::Observing));
    }

    /// Feed `secs` seconds of dry-run traffic, `n` requests per second of which `act` the graft would act on.
    pub fn traffic(&mut self, secs: u64, n: u64, act: u64, vetoes: u64, undetermined: u64) {
        for _ in 0..secs {
            self.sim.observe_traffic("POST", "application/json", n, act, vetoes, undetermined);
            self.run(1000, 250);
        }
    }

    /// Observe until a promotion record exists.
    pub fn promoted(&mut self) -> (String, String) {
        let rc = self.observing();
        self.traffic(22, 10, 3, 0, 0);
        assert!(self.ctl.graft(CATALOG_GRAFT_ID).and_then(|r| r.promotion.as_ref()).is_some(), "no promotion record; alerts {:?}", self.ctl.alerts().collect::<Vec<_>>());
        rc
    }

    pub fn cert_sha(&self) -> String {
        self.ctl.graft(CATALOG_GRAFT_ID).map(|r| r.cert.cert_sha256.clone()).unwrap_or_default()
    }

    pub fn plugin_sha(&self, enforce: bool) -> String {
        self.ctl
            .graft(CATALOG_GRAFT_ID)
            .map(|r| if enforce { r.cert.plugin_config_enforce.clone() } else { r.cert.plugin_config_observe.clone() })
            .unwrap_or_default()
    }

    pub fn promotion_sha(&self) -> Option<String> {
        self.ctl.graft(CATALOG_GRAFT_ID).and_then(|r| r.promotion.as_ref()).map(|p| p.sha256.clone())
    }

    pub fn ts(&self) -> String {
        wg_controller::time::utc_ms(self.now)
    }

    /// A sandbox_demo A2 approval for the catalog graft.
    pub fn demo_a2(&self, session: &str, code: &str) -> Approval {
        Approval {
            phase: Phase::PromoteEnforce,
            cert_sha256: self.cert_sha(),
            plugin_config_sha256: self.plugin_sha(true),
            promotion_record_sha256: self.promotion_sha(),
            approver_class: ApproverClass::SandboxDemo,
            approver_id: "demo-1".into(),
            audience: AUDIENCE.into(),
            catalog_only: Some(true),
            room_session: Some(session.into()),
            pairing_code: Some(code.into()),
            challenge: None,
            ts: self.ts(),
            nonce: wg_controller::canon::random_hex16().expect("nonce"),
            signature: None,
        }
    }

    /// A keyed approval for the catalog graft, signed by the fixture approver.
    pub fn keyed(&self, phase: Phase) -> Approval {
        let enforce = phase == Phase::PromoteEnforce;
        let mut a = Approval {
            phase,
            cert_sha256: self.cert_sha(),
            plugin_config_sha256: self.plugin_sha(enforce),
            promotion_record_sha256: if enforce { self.promotion_sha() } else { None },
            approver_class: ApproverClass::Keyed,
            approver_id: fixtures::APPROVER_ID.into(),
            audience: self.ctl.config().audience.clone(),
            catalog_only: None,
            room_session: None,
            pairing_code: None,
            challenge: None,
            ts: self.ts(),
            nonce: wg_controller::canon::random_hex16().expect("nonce"),
            signature: None,
        };
        fixtures::sign_approval(&mut a, &fixtures::approver_key(), fixtures::APPROVER_KEYID);
        a
    }

    pub fn demo_session() -> Identity {
        Identity::new(IdentityKind::DemoSession, "demo-1")
    }

    pub fn enforce(&mut self, session: &str, code: &str) {
        let a = self.demo_a2(session, code);
        self.ctl.activate(CATALOG_GRAFT_ID, a, Rig::demo_session(), &mut self.sim, self.now).expect("A2");
        self.run(200, 10);
        assert_eq!(self.state(CATALOG_GRAFT_ID), Some(GraftState::Enforcing));
    }

    /// Register the catalog graft for a D1 requester without a room.
    pub fn register_d1(&mut self) -> String {
        let entry = self.ctl.config().catalog.first().cloned().expect("catalog");
        self.ctl.register(&entry.ir, entry.cert, Identity::new(IdentityKind::D1, "agent-1"), None, true, self.now).expect("register")
    }
}

pub fn schemas_dir() -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../schemas")
}

/// A validator for a whole schema file, or for one of its `$defs`.
pub fn validator(file: &str, def: Option<&str>) -> jsonschema::Validator {
    let doc: Value = serde_json::from_slice(&std::fs::read(schemas_dir().join(file)).expect("schema")).expect("json");
    let root = match def {
        None => doc,
        Some(d) => json!({"$schema": "https://json-schema.org/draft/2020-12/schema", "$ref": format!("#/$defs/{d}"), "$defs": doc["$defs"].clone()}),
    };
    jsonschema::validator_for(&root).expect("compile")
}

pub fn errors(v: &jsonschema::Validator, x: &Value) -> Vec<String> {
    v.iter_errors(x).map(|e| e.to_string()).collect()
}
