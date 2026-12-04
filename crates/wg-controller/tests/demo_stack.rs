//! `wg-demo-init` output (`wg_controller::demo`): the files it writes load in wg-controller and wg-api, the
//! certificates match the schemas, and the catalog graft passes Layer 2 through the whole sandbox flow
//! (break → dry run → A2 → ENFORCE → retire) against the simulated Envoy whose config dump it certified.
mod common;

use std::path::{Path, PathBuf};

use common::*;
use serde_json::{json, Value};
use wg_controller::approval::{Approval, ApproverClass, Phase};
use wg_controller::controller::{Controller, GraftState, UnloadReason};
use wg_controller::demo::{generate, DemoInputs, DemoOutput, ModuleInput};
use wg_controller::fixtures::T0_MS;
use wg_controller::ledger::{Ledger, LedgerKey};
use wg_controller::live::{load_api_config, load_controller_config};
use wg_controller::sim::SimEnvoy;
use wg_controller::types::{Identity, IdentityKind};

const GRAFT: &str = "graft-20261202-001";
const AUDIENCE: &str = "sandbox-room-1";

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn leb(mut v: u64) -> Vec<u8> {
    let mut out = Vec::new();
    loop {
        let b = (v & 0x7f) as u8;
        v >>= 7;
        if v == 0 {
            out.push(b);
            return out;
        }
        out.push(b | 0x80);
    }
}

/// A minimal module with the given `env.proxy_*` function imports and a 256-page memory maximum.
fn module_bytes(imports: &[&str]) -> Vec<u8> {
    let section = |id: u8, body: Vec<u8>| -> Vec<u8> {
        let mut s = vec![id];
        s.extend(leb(body.len() as u64));
        s.extend(body);
        s
    };
    let name = |s: &str| -> Vec<u8> {
        let mut v = leb(s.len() as u64);
        v.extend_from_slice(s.as_bytes());
        v
    };
    let mut m = b"\0asm\x01\0\0\0".to_vec();
    m.extend(section(1, vec![1, 0x60, 0, 0]));
    let mut imp = leb(imports.len() as u64);
    for i in imports {
        imp.extend(name("env"));
        imp.extend(name(i));
        imp.extend([0, 0]);
    }
    m.extend(section(2, imp));
    m.extend(section(5, vec![1, 1, 17, 0x80, 0x02]));
    m
}

struct Generated {
    dir: PathBuf,
    out: DemoOutput,
}

impl Drop for Generated {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn generated() -> Generated {
    let dir = std::env::temp_dir().join(format!("wg-demo-test-{}", wg_controller::canon::random_hex16().expect("rng")));
    let modules = dir.join("modules");
    std::fs::create_dir_all(&modules).expect("dir");
    let mut inputs = Vec::new();
    for (name, imports) in [
        ("wg-normalize", vec!["proxy_get_buffer_bytes", "proxy_set_buffer_bytes", "proxy_log", "proxy_define_metric", "proxy_increment_metric"]),
        ("wg-passthrough", vec!["proxy_log", "proxy_define_metric", "proxy_increment_metric"]),
    ] {
        let bytes = module_bytes(&imports);
        let path = modules.join(format!("{name}.wasm"));
        std::fs::write(&path, &bytes).expect("module");
        inputs.push(ModuleInput { name: name.into(), path: path.display().to_string(), bytes, provenance: None });
    }
    let read = |p: &str| std::fs::read(repo().join(p)).expect(p);
    let out = generate(&DemoInputs {
        openapi: read("ops/openapi/sandbox-items.json"),
        catalog_ir: serde_json::from_slice(&read("ops/.kiro/specs/grafts/demo-normalize.json")).expect("ir"),
        modules: inputs,
        ref_config_dump: wg_controller::sim::base_config_dump(),
        approvers_toml: String::from_utf8(read("policy/approvers.toml")).expect("utf8"),
        envoy_image_digest: "sha256:57e14a549d7bd43c8d3f6d03e8cfa653e037d4b38e133acd9b54f38c524401b4".into(),
        envoy_build_version: "1.39.1".into(),
        audience: AUDIENCE.into(),
        policy_dir: repo().join("policy").display().to_string(),
        now_s: T0_MS / 1000,
        key_seed: [42u8; 32],
        evidence_seed: Some(2026_1204),
    })
    .expect("generate");
    let cfg = dir.join("config");
    for f in &out.files {
        let p = cfg.join(&f.name);
        std::fs::create_dir_all(p.parent().expect("parent")).expect("dir");
        std::fs::write(p, &f.bytes).expect("write");
    }
    Generated { dir, out }
}

fn file(g: &Generated, name: &str) -> Value {
    let f = g.out.files.iter().find(|f| f.name == name).unwrap_or_else(|| panic!("{name} not written"));
    serde_json::from_slice(&f.bytes).expect("json")
}

fn payload(envelope: &Value) -> Value {
    use base64::Engine;
    let b = base64::engine::general_purpose::STANDARD.decode(envelope["payload"].as_str().expect("payload")).expect("b64");
    serde_json::from_slice(&b).expect("payload json")
}

fn controller(g: &Generated) -> Controller {
    let cfg = load_controller_config(&g.dir.join("config/wg-controller.json")).expect("wg-controller.json loads");
    Controller::new(cfg, Ledger::new(LedgerKey::from_seed([11u8; 32], "ledger-demo-test"))).expect("controller")
}

fn a2(rig: &Rig, session: &str, code: &str) -> Approval {
    let r = rig.ctl.graft(GRAFT).expect("graft");
    Approval {
        phase: Phase::PromoteEnforce,
        cert_sha256: r.cert.cert_sha256.clone(),
        plugin_config_sha256: r.cert.plugin_config_enforce.clone(),
        promotion_record_sha256: r.promotion.as_ref().map(|p| p.sha256.clone()),
        approver_class: ApproverClass::SandboxDemo,
        approver_id: "demo-1".into(),
        audience: AUDIENCE.into(),
        catalog_only: Some(true),
        room_session: Some(session.into()),
        pairing_code: Some(code.into()),
        challenge: None,
        ts: rig.ts(),
        nonce: wg_controller::canon::random_hex16().expect("nonce"),
        signature: None,
    }
}

#[test]
fn the_generated_files_load_and_the_certificates_match_the_schemas() {
    let g = generated();
    let names: Vec<&str> = g.out.files.iter().map(|f| f.name.as_str()).collect();
    for want in ["wg-controller.json", "wg-api.json", "openapi/sandbox-items.json", "interpreter/wg-normalize.cert.json", "catalog/graft-20261202-001.ir.json", "catalog/graft-20261202-001.cert.json", "verifier.pub.json", "demo-summary.json"] {
        assert!(names.contains(&want), "{want} missing from {names:?}");
    }
    let ctl = controller(&g);
    assert_eq!(ctl.config().catalog.len(), 1);
    assert_eq!(ctl.config().interpreter_thresholds.min_fuzz_cpu_hours, 0.0, "the demo threshold is applied");
    assert_eq!(ctl.config().interpreter_thresholds.required_properties, vec!["I-4", "I-15", "I-16"], "required properties are never relaxed");
    let (api, trusted) = load_api_config(&g.dir.join("config/wg-api.json")).expect("wg-api.json loads");
    assert_eq!(api.routes.len(), 1);
    assert!(api.d1_tokens.is_empty() && trusted.is_empty());

    let gp = payload(&file(&g, "catalog/graft-20261202-001.cert.json"));
    let v = validator_with_amendment();
    assert!(v.is_valid(&gp), "{:?}", errors(&v, &gp));
    assert_eq!(gp["tier"], "NORMALIZE");
    assert_eq!(gp["audience"]["envoy_cluster"], AUDIENCE);
    assert_eq!(gp["backend"]["label"], "our-test-backend");
    assert_eq!(gp["verification"]["n_iid"], 10_000);
    assert_eq!(gp["envoy_effective_config_sha256"], json!(wg_controller::envoy::effective_config_sha256(&wg_controller::sim::base_config_dump()).expect("hash")));
    let ip = payload(&file(&g, "interpreter/wg-normalize.cert.json"));
    let iv = validator("interpreter-cert.json", Some("InterpreterCert"));
    assert!(iv.is_valid(&ip), "{:?}", errors(&iv, &ip));
    assert_eq!(ip["fuzz_cpu_hours"].as_f64(), Some(0.0), "the stand-in certificate claims no fuzzing");

    // The private key is not in any file: only the public key and the key id.
    let pubfile = file(&g, "verifier.pub.json");
    let seed_hex: String = [42u8; 32].iter().map(|b| format!("{b:02x}")).collect();
    for f in &g.out.files {
        let text = String::from_utf8_lossy(&f.bytes);
        assert!(!text.contains(&seed_hex), "{} contains the key seed", f.name);
    }
    assert_eq!(pubfile["keyid"], json!(g.out.verifier_keyid));
    assert!(g.out.verifier_keyid.starts_with("wg-demo-verifier-"));
    let summary = file(&g, "demo-summary.json");
    assert!(summary["not_evidence"].as_array().is_some_and(|a| a.len() == 3));
}

fn validator_with_amendment() -> jsonschema::Validator {
    let read = |f: &str| -> Value { serde_json::from_slice(&std::fs::read(schemas_dir().join(f)).expect("schema")).expect("json") };
    let mut doc = read("graft-cert.json");
    doc["$defs"]["GraftEvidence"]["properties"]["schema_amendment"]["oneOf"][1] = read("graft-ir.v2.json")["properties"]["schema_amendment"].clone();
    jsonschema::validator_for(&json!({"$schema": "https://json-schema.org/draft/2020-12/schema", "$ref": "#/$defs/GraftEvidence", "$defs": doc["$defs"].clone()})).expect("compile")
}

#[test]
fn the_catalog_graft_runs_the_whole_sandbox_flow_through_layer_2() {
    let g = generated();
    let mut rig = Rig { ctl: controller(&g), sim: SimEnvoy::new(T0_MS), now: T0_MS };
    let (session, code) = rig.room();
    rig.ctl.room_break(&session, &mut rig.sim, rig.now).expect("break: Layer 2 accepts the A1");
    rig.run(200, 10);
    assert_eq!(rig.state(GRAFT), Some(GraftState::Observing), "alerts: {:?}", rig.ctl.alerts().collect::<Vec<_>>());
    rig.traffic(22, 10, 3, 0, 0);
    assert!(rig.ctl.graft(GRAFT).and_then(|r| r.promotion.as_ref()).is_some(), "promotion record; alerts {:?}", rig.ctl.alerts().collect::<Vec<_>>());
    let approval = a2(&rig, &session, &code);
    rig.ctl.activate(GRAFT, approval, Identity::new(IdentityKind::DemoSession, "demo-1"), &mut rig.sim, rig.now).expect("A2 passes Layer 2");
    rig.run(200, 10);
    assert_eq!(rig.state(GRAFT), Some(GraftState::Enforcing));
    let pushed = rig.sim.applied.clone().expect("applied");
    assert_eq!(pushed.module.name, "wg-normalize");
    let plugin: Value = serde_json::from_slice(&pushed.plugin_config.bytes).expect("plugin json");
    assert_eq!(plugin["wiregraft_plugin_config"], 2);
    assert_eq!(plugin["mode"], "ENFORCE");
    assert_eq!(plugin["fields"], json!([{"pointer": "/limit", "min": 1, "max": 100, "int64_exact": false}]));

    rig.sim.backend_fixed = true;
    rig.ctl.room_retire(&session, rig.now).expect("retire");
    rig.run(16_000, 250);
    assert_eq!(rig.state(GRAFT), Some(GraftState::Unloaded(UnloadReason::Retired)), "alerts {:?}", rig.ctl.alerts().collect::<Vec<_>>());
    assert_eq!(rig.sim.applied.as_ref().map(|r| r.module.name.as_str()), Some("wg-passthrough"));
}

#[test]
fn without_the_demo_threshold_the_stand_in_interpreter_certificate_is_refused() {
    let g = generated();
    let path = g.dir.join("config/wg-controller.json");
    let mut v: Value = serde_json::from_slice(&std::fs::read(&path).expect("read")).expect("json");
    v.as_object_mut().expect("object").remove("demo_min_fuzz_cpu_hours");
    std::fs::write(&path, serde_json::to_vec(&v).expect("json")).expect("write");
    let mut rig = Rig { ctl: controller(&g), sim: SimEnvoy::new(T0_MS), now: T0_MS };
    let (session, _) = rig.room();
    let e = rig.ctl.room_break(&session, &mut rig.sim, rig.now).expect_err("check 10 refuses 0 fuzzing hours");
    assert_eq!((e.check, e.code), (10, "INTERPRETER_CERT_INVALID"), "{e}");

    // And the field is refused outside the demo profile.
    v["profile"] = json!("production");
    v["demo_min_fuzz_cpu_hours"] = json!(0.0);
    std::fs::write(&path, serde_json::to_vec(&v).expect("json")).expect("write");
    let err = load_controller_config(&path).expect_err("production refuses the demo threshold");
    assert!(err.contains("demo profile"), "{err}");
}
