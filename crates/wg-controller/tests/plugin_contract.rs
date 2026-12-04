//! Cross-crate contracts between wg-controller and the interpreters, checked with the interpreters' own code:
//!
//! 1. every plugin configuration `plugin::plugin_config` produces is accepted by
//!    `wg_normalize::ModuleConfig::parse` (NORMALIZE) or `wg_block::ModuleConfig::parse` (BLOCK), with the
//!    graft id, mode, self-expiry, limits, field ranges and A2 approver key the controller meant;
//! 2. every `wasmcustom.wg.*` stat name the controller reads is a metric both interpreters define, and every
//!    cluster stat names a cluster of `deploy/envoy.yaml.tmpl`.

use proptest::prelude::*;
use serde_json::Value;
use tokenizer::{IntRule, Op};
use wg_controller::controller::Controller;
use wg_controller::envoy::{StatNames, CLUSTER_BUGGY, CLUSTER_FIXED, UNSOURCED_PREFIX, WASM_CUSTOM_PREFIX};
use wg_controller::fixtures::{self, CertSpec, CATALOG_GRAFT_ID, T0_MS};
use wg_controller::plugin::{all_modes, plugin_config, PluginConfig, PluginContext, CONFIG_VERSION, MAX_PLUGIN_CONFIG_BYTES};
use wg_controller::policyfile::Approvers;
use wg_controller::profile::{profile, ProfileName};
use wg_controller::types::Mode;

const EXPIRES_S: u64 = T0_MS / 1000 + 24 * 3600;

fn typed(ir: &Value) -> graft_ir::GraftIr {
    graft_ir::from_value(ir).expect("fixture IR")
}

fn configs(ir: &Value, approvers: &Approvers) -> [PluginConfig; 3] {
    let route = fixtures::route();
    let ctx = PluginContext { schema: Some(&route.schema), approvers, expires_at_s: EXPIRES_S, max_body: profile(ProfileName::Demo).max_body };
    all_modes(&typed(ir), &ctx).expect("plugin configs")
}

fn json(c: &PluginConfig) -> Value {
    serde_json::from_slice(&c.bytes).expect("plugin config is JSON")
}

fn a2_ir(graft_id: &str) -> Value {
    let mut v = wg_verifier::fixtures::block_a2_semantic_ir("json_depth_exceeds", Some(8), None, fixtures::APPROVER_ID, &fixtures::approver_key()).expect("A2 fixture");
    v["graft_id"] = serde_json::json!(graft_id);
    v
}

// ------------------------------------------------------------------------------------------ plugin config

#[test]
fn normalize_configs_are_accepted_by_wg_normalize_as_meant() {
    let ir = fixtures::normalize_ir(CATALOG_GRAFT_ID, &["/limit", "/count"]);
    for (c, want) in configs(&ir, &fixtures::approvers()).iter().zip([wg_normalize::Mode::Off, wg_normalize::Mode::Observe, wg_normalize::Mode::Enforce]) {
        let p = wg_normalize::ModuleConfig::parse(&c.bytes).unwrap_or_else(|e| panic!("{:?}: {e}", c.mode));
        assert_eq!(p.mode, want);
        assert_eq!(p.graft_id, CATALOG_GRAFT_ID, "the full IR, graft_id included");
        assert_eq!(p.expires_at_ns, Some(EXPIRES_S * 1_000_000_000));
        assert_eq!(p.limits.max_body, profile(ProfileName::Demo).max_body);
        assert_eq!((p.method.as_str(), p.path.as_str(), p.media_types.clone()), ("POST", "/api/v1/items", vec!["application/json".to_string()]));
        // The schema ranges of the sandbox spec (limit: int32 1..=100, count: int64 >= 0).
        let ops: Vec<Op> = p.tokenizer.targets().iter().map(|t| t.op()).collect();
        assert_eq!(ops[0], Op::Int(IntRule { min: 1, max: 100, int64_exact: false }));
        assert!(matches!(ops[1], Op::Int(IntRule { min: 0, int64_exact: false, .. })), "{ops:?}");
        let v = json(c);
        assert_eq!(v["wiregraft_plugin_config"], CONFIG_VERSION);
        assert_eq!(v["fields"][0], serde_json::json!({"pointer": "/limit", "min": 1, "max": 100, "int64_exact": false}));
        assert!(v.get("approvers").is_none() && v.get("expires_at").is_none() && v.get("int_rules").is_none());
        // The wrong module refuses it, so a push to the wrong interpreter fails loudly instead of passing traffic.
        assert!(matches!(wg_block::ModuleConfig::parse(&c.bytes), Err(wg_block::ConfigError::NotBlock)));
    }
}

#[test]
fn block_a1_configs_are_accepted_by_wg_block() {
    let ir = fixtures::block_a1_ir("graft-20261203-002", "json_syntax_error");
    for c in configs(&ir, &fixtures::approvers()) {
        let p = wg_block::ModuleConfig::parse(&c.bytes).unwrap_or_else(|e| panic!("{:?}: {e}", c.mode));
        assert_eq!(p.graft_id, "graft-20261203-002");
        assert_eq!(p.trigger, Some(wg_block::Trigger::JsonSyntaxError));
        assert_eq!(p.expires_at_ns, Some(EXPIRES_S * 1_000_000_000));
        let v = json(&c);
        assert!(v.get("approvers").is_none(), "A1 needs no approver");
        assert!(v.get("fields").is_none());
        assert!(matches!(wg_normalize::ModuleConfig::parse(&c.bytes), Err(wg_normalize::ConfigError::NotNormalize)));
    }
}

#[test]
fn block_a2_configs_carry_exactly_the_signers_key() {
    let ir = a2_ir("graft-20261203-003");
    let approvers = fixtures::approvers();
    let key_hex: String = fixtures::approver_key().verifying_key().to_bytes().iter().map(|b| format!("{b:02x}")).collect();
    for c in configs(&ir, &approvers) {
        let p = wg_block::ModuleConfig::parse(&c.bytes).unwrap_or_else(|e| panic!("{:?}: {e}", c.mode));
        assert_eq!(p.trigger, Some(wg_block::Trigger::JsonDepthExceeds(8)));
        assert_eq!(json(&c)["approvers"], serde_json::json!({fixtures::APPROVER_ID: key_hex}));
        // Without the key the module itself re-derives REFUSE (I-5): the field is load-bearing.
        let mut stripped = json(&c);
        stripped.as_object_mut().expect("object").remove("approvers");
        let bytes = serde_json::to_vec(&stripped).expect("json");
        assert!(matches!(wg_block::ModuleConfig::parse(&bytes), Err(wg_block::ConfigError::TierRefused(_))));
    }
    // Unrelated approvers do not change the bytes (the certificate binds them).
    let mut more = approvers.clone();
    let other = ed25519_dalek::SigningKey::from_bytes(&[42u8; 32]);
    more.add_keyed(wg_controller::policyfile::KeyedApprover { approver_id: "someone-else".into(), keyid: "k2".into(), public_key: other.verifying_key(), audiences: vec!["*".into()] });
    assert_eq!(configs(&ir, &approvers), configs(&ir, &more));
    // A signer that is not a keyed approver has no configuration at all.
    let route = fixtures::route();
    let ctx = PluginContext { schema: Some(&route.schema), approvers: &Approvers::default(), expires_at_s: EXPIRES_S, max_body: 262_144 };
    let err = plugin_config(&typed(&ir), &ctx, Mode::Enforce).expect_err("unknown signer");
    assert!(err.contains(fixtures::APPROVER_ID), "{err}");
}

#[test]
fn the_certified_hashes_are_the_hashes_of_bytes_the_interpreter_accepts() {
    let ir = fixtures::normalize_ir(CATALOG_GRAFT_ID, &["/limit"]);
    let spec = CertSpec { expires_at_s: EXPIRES_S, ..CertSpec::normalize(T0_MS) };
    let payload = fixtures::graft_payload(&ir, &spec);
    let [off, obs, enf] = configs(&ir, &fixtures::approvers());
    for (name, c) in [("OFF", off), ("OBSERVE", obs), ("ENFORCE", enf)] {
        assert_eq!(payload["plugin_config_sha256"][name], c.sha256, "{name}");
        assert!(wg_normalize::ModuleConfig::parse(&c.bytes).is_ok(), "{name}");
        assert!(c.bytes.len() <= MAX_PLUGIN_CONFIG_BYTES && c.bytes.len() <= wg_normalize::config::MAX_CONFIG_BYTES);
    }
}

#[test]
fn an_expiry_that_does_not_fit_in_nanoseconds_is_refused() {
    let route = fixtures::route();
    let approvers = Approvers::default();
    let ctx = PluginContext { schema: Some(&route.schema), approvers: &approvers, expires_at_s: u64::MAX / 1_000_000_000 + 1, max_body: 1 };
    let ir = typed(&fixtures::normalize_ir(CATALOG_GRAFT_ID, &["/limit"]));
    assert!(plugin_config(&ir, &ctx, Mode::Observe).expect_err("overflow").contains("nanoseconds"));
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(64))]

    /// Whatever the expiry, body limit and pointer set, wg-normalize reads back exactly what was written.
    #[test]
    fn normalize_round_trip(expires_s in 0u64..=u64::MAX / 1_000_000_000, max_body in 1usize..=16 * 1024 * 1024, pick in 1usize..16, mode in 0usize..3) {
        let all = ["/limit", "/count", "/nested/qty", "/name"];
        let pointers: Vec<&str> = all.iter().enumerate().filter(|(i, _)| pick & (1 << i) != 0).map(|(_, p)| *p).collect();
        let ir = fixtures::normalize_ir(CATALOG_GRAFT_ID, &pointers);
        let route = fixtures::route();
        let approvers = Approvers::default();
        let ctx = PluginContext { schema: Some(&route.schema), approvers: &approvers, expires_at_s: expires_s, max_body };
        let m = [Mode::Off, Mode::Observe, Mode::Enforce][mode];
        let c = plugin_config(&typed(&ir), &ctx, m).expect("config");
        let p = wg_normalize::ModuleConfig::parse(&c.bytes).expect("wg-normalize accepts it");
        prop_assert_eq!(p.expires_at_ns, Some(expires_s * 1_000_000_000));
        prop_assert_eq!(p.limits.max_body, max_body);
        prop_assert_eq!(p.tokenizer.targets().len(), pointers.len());
        // Deterministic: the same inputs give the same bytes (the certificate binds the hash).
        prop_assert_eq!(c, plugin_config(&typed(&ir), &ctx, m).expect("again"));
    }
}

// ------------------------------------------------------------------------------------------ stat names

fn interpreter_names<K>(all: &[(&str, K)]) -> Vec<String> {
    all.iter().map(|(n, _)| (*n).to_string()).collect()
}

#[test]
fn both_interpreters_define_the_same_metrics() {
    assert_eq!(interpreter_names(&wg_normalize::metrics::ALL), interpreter_names(&wg_block::metrics::ALL));
}

#[test]
fn every_wasmcustom_stat_the_controller_reads_is_defined_by_both_interpreters() {
    let n = StatNames::default();
    let mut read: Vec<String> = n.counters().iter().map(|s| s.to_string()).collect();
    read.extend(n.healthy_all());
    let normalize = interpreter_names(&wg_normalize::metrics::ALL);
    let block = interpreter_names(&wg_block::metrics::ALL);
    let mut wasm = 0;
    for name in &read {
        if let Some(metric) = name.strip_prefix(WASM_CUSTOM_PREFIX) {
            wasm += 1;
            assert!(normalize.iter().any(|m| m == metric), "{name} is not defined by wg-normalize");
            assert!(block.iter().any(|m| m == metric), "{name} is not defined by wg-block");
        } else if let Some(rest) = name.strip_prefix("cluster.") {
            assert!(rest.starts_with(&format!("{CLUSTER_BUGGY}.")) || rest.starts_with(&format!("{CLUSTER_FIXED}.")), "{name}");
        } else {
            assert!(name.starts_with(UNSOURCED_PREFIX), "{name}: neither an interpreter metric, an Envoy cluster stat nor marked unsourced");
        }
    }
    assert!(wasm >= 14, "{wasm} interpreter metrics read");
    // The promotion rule's inputs are all interpreter metrics.
    for name in [&n.requests_seen, &n.would_act_decided, &n.vetoes, &n.accepted_not_acted, &n.undetermined, &n.aborted] {
        assert!(name.starts_with(WASM_CUSTOM_PREFIX), "{name}");
    }
    assert_eq!(n.healthy(0).as_deref(), Some("wasmcustom.wg.healthy_mt_a"));
    assert_eq!(n.healthy(4), None, "the IR allows at most 4 media types");
    assert_eq!(n.healthy_for(&["application/json", "application/problem+json"], "application/problem+json").as_deref(), Some("wasmcustom.wg.healthy_mt_b"));
}

#[test]
fn cluster_stats_and_retire_keys_match_the_envoy_template() {
    let tmpl = std::fs::read_to_string(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../deploy/envoy.yaml.tmpl")).expect("template");
    for cluster in [CLUSTER_BUGGY, CLUSTER_FIXED] {
        assert!(tmpl.contains(&format!("- name: {cluster}\n")), "cluster {cluster} is defined");
        assert!(tmpl.contains(&format!("{{ name: {cluster}, weight: ")), "{cluster} is a weighted cluster of the guarded route");
    }
    let n = StatNames::default();
    assert_eq!(n.upstream_rq, "cluster.backend_buggy.upstream_rq_total");
    assert_eq!(n.upstream_rq_fixed, "cluster.backend_fixed.upstream_rq_total");
    // Envoy reads weights from `<runtime_key_prefix>.<cluster name>`.
    let route = fixtures::route();
    assert!(tmpl.contains(&format!("runtime_key_prefix: wg.retire.{}", route.route_id)));
    assert_eq!(Controller::retire_key(&route, CLUSTER_FIXED), "wg.retire.items_post.backend_fixed");
    assert_eq!(Controller::retire_key(&route, CLUSTER_BUGGY), "wg.retire.items_post.backend_buggy");
}
