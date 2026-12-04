//! Task 14: profiles and thresholds (§8.6, REQ-CT-14) and `failure_policy` derived from tier and mode
//! (REQ-IR-07); plus loading the controller and API configuration from files.

mod common;

use common::*;
use graft_ir::Tier;
use serde_json::json;
use wg_controller::fixtures;
use wg_controller::live::{load_api_config, load_controller_config};
use wg_controller::profile::{failure_policy, profile, FailurePolicy, ProfileName, DEMO, PRODUCTION};
use wg_controller::types::Mode;

#[test]
fn the_profile_table_matches_8_6() {
    assert_eq!((DEMO.t_min_s, DEMO.v_min, DEMO.s_min, DEMO.h_min), (20, 30, 150, 100));
    assert_eq!((PRODUCTION.t_min_s, PRODUCTION.v_min, PRODUCTION.s_min, PRODUCTION.h_min), (600, 200, 1_000, 500));
    assert_eq!((DEMO.ttl_s, PRODUCTION.ttl_s, PRODUCTION.max_renewals), (86_400, 86_400, 2));
    assert_eq!((DEMO.canary_interval_s, PRODUCTION.canary_interval_s), (5, 5));
    assert_eq!(DEMO.max_body, 262_144);
    assert_eq!((DEMO.n_iid, PRODUCTION.n_iid), (10_000, 100_000));
    assert_eq!((DEMO.a2_approvers, PRODUCTION.a2_approvers), (1, 2));
    assert_eq!((DEMO.traffic_label, PRODUCTION.traffic_label), ("synthetic", "live"));
    assert_eq!((DEMO.min_distinct_sources, PRODUCTION.min_distinct_sources), (0, 2));
    assert_eq!(DEMO.max_undetermined_per_mille, 20);
    assert_eq!(profile(ProfileName::Demo), &DEMO);
    assert_eq!(profile(ProfileName::Production).name.as_str(), "production");
}

#[test]
fn failure_policy_is_derived_from_tier_and_mode_and_is_always_fail_open() {
    for p in [ProfileName::Demo, ProfileName::Production] {
        for m in Mode::ALL {
            for t in [Tier::Normalize, Tier::Block] {
                assert_eq!(failure_policy(t, m, p), Some(FailurePolicy::FailOpen), "{t:?} {m:?} {p:?}");
            }
            assert_eq!(failure_policy(Tier::Refuse, m, p), None);
        }
    }
    assert_eq!(FailurePolicy::FailOpen.as_str(), "FAIL_OPEN");
}

#[test]
fn every_push_carries_fail_open_and_never_the_deprecated_field() {
    let mut r = Rig::demo();
    let (s, c) = r.promoted();
    r.enforce(&s, &c);
    r.ctl.ungraft(fixtures::CATALOG_GRAFT_ID, wg_controller::ledger::Transition::Ungraft, "t", &mut r.sim, r.now).expect("ungraft");
    assert!(r.ctl.pushes().len() >= 3);
    for p in r.ctl.pushes() {
        let cfg = p.resource.typed_extension_config();
        let c = &cfg["typed_config"]["config"];
        assert_eq!(c["failure_policy"], "FAIL_OPEN");
        assert!(c.get("fail_open").is_none());
    }
}

#[test]
fn the_production_controller_refuses_relaxed_interpreter_thresholds() {
    use wg_controller::controller::Controller;
    use wg_controller::ledger::Ledger;
    let new = |c| Controller::new(c, Ledger::new(fixtures::ledger_key())).err();
    let production = || fixtures::config(ProfileName::Production, fixtures::AUDIENCE, fixtures::T0_MS);
    assert_eq!(new(production()), None, "the default thresholds are the production floor");
    for h in [1.99, 0.0, -1.0, f64::NAN, f64::INFINITY] {
        let mut c = production();
        c.interpreter_thresholds.min_fuzz_cpu_hours = h;
        assert!(new(c).is_some_and(|e| e.contains("min_fuzz_cpu_hours")), "{h} CPU-hours");
    }
    for p in ["I-4", "I-15", "I-16"] {
        let mut c = production();
        c.interpreter_thresholds.required_properties.retain(|x| x != p);
        assert!(new(c).is_some_and(|e| e.contains(p)), "{p} dropped");
    }
    let mut stricter = production();
    stricter.interpreter_thresholds.min_fuzz_cpu_hours = 8.0;
    stricter.interpreter_thresholds.required_properties.push("I-2B".into());
    assert_eq!(new(stricter), None, "stricter than the floor is fine");
    // The demo stand-in certificate records 0 fuzzing hours; only the demo profile accepts that.
    let mut demo = fixtures::config(ProfileName::Demo, fixtures::AUDIENCE, fixtures::T0_MS);
    demo.interpreter_thresholds.min_fuzz_cpu_hours = 0.0;
    assert_eq!(new(demo), None);
}

fn write(dir: &std::path::Path, name: &str, bytes: &[u8]) -> std::path::PathBuf {
    let p = dir.join(name);
    std::fs::write(&p, bytes).expect("write");
    p
}

#[test]
fn the_controller_configuration_loads_from_files_and_checks_module_hashes() {
    let dir = std::env::temp_dir().join(format!("wgc-cfg-{}", wg_controller::canon::random_hex16().expect("rng")));
    std::fs::create_dir_all(&dir).expect("dir");
    write(&dir, "openapi.json", &wg_verifier::fixtures::openapi_bytes());
    write(&dir, "approvers.toml", wg_controller::policyfile::DEFAULT_APPROVERS.as_bytes());
    write(&dir, "revocations.toml", wg_controller::policyfile::DEFAULT_REVOCATIONS.as_bytes());
    let wasm = b"\0asm\x01\0\0\0fixture";
    write(&dir, "wg-normalize.wasm", wasm);
    write(&dir, "wg-passthrough.wasm", b"\0asm\x01\0\0\0pt");
    let icert = fixtures::interpreter_cert("wg-normalize").to_json();
    write(&dir, "icert.json", &serde_json::to_vec(&icert).expect("json"));
    let ir = fixtures::normalize_ir(fixtures::CATALOG_GRAFT_ID, &["/limit"]);
    write(&dir, "ir.json", &serde_json::to_vec(&ir).expect("json"));
    write(&dir, "cert.json", &serde_json::to_vec(&fixtures::graft_cert(&ir, &fixtures::CertSpec::normalize(fixtures::T0_MS)).to_json()).expect("json"));
    let pk = base64::Engine::encode(&base64::engine::general_purpose::STANDARD, fixtures::verifier_key().verifying_key().to_bytes());
    let cfg = |module_sha: &str| {
        json!({
            "profile": "demo",
            "audience": "sandbox-room-1",
            "routes": [{"route_id": "items_post", "method": "POST", "path": "/api/v1/items", "guardable": true, "slot_id": "slot1", "openapi": "openapi.json", "sample_body": {"name": "w", "limit": 5}}],
            "verifier_keys": [{"keyid": fixtures::VERIFIER_KEYID, "public_key": pk}],
            "approvers": "approvers.toml",
            "revocations": "revocations.toml",
            "modules": [
                {"name": "wg-normalize", "sha256": module_sha, "path": "wg-normalize.wasm"},
                {"name": "wg-passthrough", "sha256": wg_controller::canon::sha256_hex(b"\0asm\x01\0\0\0pt"), "path": "wg-passthrough.wasm"},
            ],
            "interpreter_certs": ["icert.json"],
            "catalog": [{"ir": "ir.json", "cert": "cert.json"}],
            "on_configure_delta": 4,
        })
    };
    let good = write(&dir, "wg-controller.json", &serde_json::to_vec(&cfg(&wg_controller::canon::sha256_hex(wasm))).expect("json"));
    let c = load_controller_config(&good).expect("load");
    assert_eq!((c.routes.len(), c.modules.len(), c.catalog.len(), c.on_configure_delta), (1, 2, 1, 4));
    assert_eq!(c.routes[0].openapi_spec_sha256, wg_verifier::fixtures::openapi_sha256());
    // A module whose bytes do not match the configured hash is refused before anything can push it.
    let bad = write(&dir, "bad.json", &serde_json::to_vec(&cfg(&fixtures::hex_of('a'))).expect("json"));
    assert!(load_controller_config(&bad).expect_err("hash").contains("hashes to"));
    let mut unknown = cfg(&wg_controller::canon::sha256_hex(wasm));
    unknown["ledger_key"] = json!("do-not-put-keys-here");
    let unknown = write(&dir, "unknown.json", &serde_json::to_vec(&unknown).expect("json"));
    assert!(load_controller_config(&unknown).is_err(), "unknown fields, including key material, are refused");
    // The API configuration: D1 tokens bound to exactly one of a certificate or a source IP.
    let api = json!({"d1_tokens": [{"token_id": "a", "token_sha256": fixtures::hex_of('d'), "bind_source_ip": "10.0.0.1"}], "routes": [], "approvers": "approvers.toml", "trusted_proxies": ["10.0.0.254"]});
    let p = write(&dir, "wg-api.json", &serde_json::to_vec(&api).expect("json"));
    let (a, trusted) = load_api_config(&p).expect("api");
    assert_eq!((a.d1_tokens.len(), trusted.len()), (1, 1));
    let both = json!({"d1_tokens": [{"token_id": "a", "token_sha256": fixtures::hex_of('d'), "bind_source_ip": "10.0.0.1", "bind_client_cert_sha256": fixtures::hex_of('e')}], "routes": [], "approvers": "approvers.toml"});
    let p = write(&dir, "both.json", &serde_json::to_vec(&both).expect("json"));
    assert!(load_api_config(&p).is_err());
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn shipped_policy_files_parse() {
    let a = wg_controller::policyfile::Approvers::parse(wg_controller::policyfile::DEFAULT_APPROVERS).expect("approvers");
    assert!(a.keyed.is_empty(), "no keyed approver is committed");
    assert_eq!(a.classes.len(), 3);
    assert!(wg_controller::policyfile::Approvers::parse("version = 1\nclasses = [\"root\"]").is_err());
    assert!(wg_controller::policyfile::Approvers::parse("version = 1\n[[keyed]]\napprover_id = \"x\"\nkeyid = \"k\"\npublic_key = \"AA==\"\naudiences = [\"a\"]").is_err());
}
