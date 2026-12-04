//! Fixtures for tests, the sandbox and `make demo`: fixed test keys, the sandbox route, interpreter and
//! graft certificates signed with a test verifier key, and a simulated Envoy. Nothing here is a real
//! certificate; the keys are public test seeds.

use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use ed25519_dalek::{Signer, SigningKey};
use serde_json::{json, Value};
use wg_verifier::dsse::{self, Envelope, GRAFT_PAYLOAD_TYPE, INTERPRETER_PAYLOAD_TYPE};

use crate::canon::sha256_hex;
use crate::certs::VerifierAllowlist;
use crate::controller::{CatalogEntry, Controller, ControllerConfig};
use crate::ecds::WasmModule;
use crate::envoy::effective_config_sha256;
use crate::ledger::{Ledger, LedgerKey};
use crate::plugin::{all_modes, PluginContext};
use crate::policyfile::{Approvers, KeyedApprover};
use crate::profile::{profile, ProfileName};
use crate::sim::SimEnvoy;
use crate::types::RouteEntry;

pub const VERIFIER_SEED: [u8; 32] = [7u8; 32];
pub const VERIFIER_KEYID: &str = "wg-verifier-fixture";
pub const LEDGER_SEED: [u8; 32] = [11u8; 32];
pub const LEDGER_KEYID: &str = "wg-ledger-fixture";
pub const APPROVER_SEED: [u8; 32] = [9u8; 32];
pub const APPROVER_ID: &str = "builder";
pub const APPROVER_KEYID: &str = "builder-fixture";
pub const AUDIENCE: &str = "sandbox-room-1";
pub const CATALOG_GRAFT_ID: &str = "graft-20261203-001";
/// 2026-12-03T00:00:00Z.
pub const T0_MS: u64 = 1_796_256_000_000;

pub fn hex_of(c: char) -> String {
    std::iter::repeat_n(c, 64).collect()
}

pub fn verifier_key() -> SigningKey {
    SigningKey::from_bytes(&VERIFIER_SEED)
}

pub fn approver_key() -> SigningKey {
    SigningKey::from_bytes(&APPROVER_SEED)
}

pub fn allowlist() -> VerifierAllowlist {
    VerifierAllowlist::new(vec![(VERIFIER_KEYID.to_string(), verifier_key().verifying_key())])
}

pub fn ledger_key() -> LedgerKey {
    LedgerKey::from_seed(LEDGER_SEED, LEDGER_KEYID)
}

pub fn module(name: &str) -> WasmModule {
    let c = match name {
        "wg-normalize" => 'a',
        "wg-block" => 'b',
        _ => 'c',
    };
    WasmModule { name: name.to_string(), sha256: hex_of(c), path: format!("/etc/wiregraft/modules/{name}.wasm") }
}

pub fn modules() -> Vec<WasmModule> {
    vec![module("wg-normalize"), module("wg-block"), module("wg-passthrough")]
}

/// The sandbox route `POST /api/v1/items` from the verifier's sandbox OpenAPI document.
pub fn route() -> RouteEntry {
    let spec = wg_verifier::fixtures::openapi_bytes();
    let schema = wg_verifier::schema::RouteSchema::from_spec(&spec, "POST", "/api/v1/items");
    RouteEntry {
        route_id: "items_post".into(),
        method: "POST".into(),
        path: "/api/v1/items".into(),
        guardable: true,
        slot_id: "slot1".into(),
        // The shipped fixture spec always parses; an empty object schema keeps this total.
        schema: schema.unwrap_or_else(|_| fallback_schema_unreachable()),
        openapi_spec_sha256: wg_verifier::fixtures::openapi_sha256(),
        sample_body: json!({"name": "widget", "limit": 5}),
        extra_endpoints: Vec::new(),
    }
}

fn fallback_schema_unreachable() -> wg_verifier::schema::RouteSchema {
    wg_verifier::schema::RouteSchema {
        method: String::new(),
        path: String::new(),
        media_types: Vec::new(),
        request: wg_verifier::schema::Node {
            ty: wg_verifier::schema::Ty::Object,
            nullable: false,
            read_only: false,
            enum_values: None,
            format: None,
            imin: None,
            imax: None,
            fmin: None,
            fmax: None,
            min_len: None,
            max_len: None,
            min_items: None,
            max_items: None,
            props: Default::default(),
            required: Default::default(),
            additional: true,
            items: None,
        },
        success: None,
    }
}

/// Full IR (with `graft_id`) of a Normalize graft on `pointers`.
pub fn normalize_ir(graft_id: &str, pointers: &[&str]) -> Value {
    let mut v = wg_verifier::fixtures::normalize_semantic_ir(pointers);
    v["graft_id"] = json!(graft_id);
    v
}

pub fn block_a1_ir(graft_id: &str, kind: &str) -> Value {
    let mut v = wg_verifier::fixtures::block_a1_semantic_ir(kind);
    v["graft_id"] = json!(graft_id);
    v
}

/// An interpreter certificate payload (fixture build facts, not a real module).
pub fn interpreter_payload(name: &str, status: &str) -> Value {
    let m = module(name);
    json!({
        "module_name": name,
        "module_sha256": m.sha256,
        "unstripped_sha256": hex_of('d'),
        "source_commit": "0123456789abcdef0123456789abcdef01234567",
        "cargo_lock_sha256": hex_of('e'),
        "toolchain_image_digest": format!("sha256:{}", hex_of('f')),
        "imports_sha256": hex_of('1'),
        "imports": ["proxy_get_buffer_bytes", "proxy_log"],
        "memory_max_pages": 16,
        "abi_path": "R",
        "fuzz_cpu_hours": 2.5,
        "fuel_model": {"a": 1200, "b": 14.5, "unit": "fuel_per_byte"},
        "v8_timing": [{"size_class": "1KiB", "p99_us": 40}],
        "properties_passed": ["I-15", "I-16", "I-4"],
        "issued_at": "2026-12-02T00:00:00Z",
        "status": status,
    })
}

pub fn sign_with(payload_type: &str, payload: &Value, key: &SigningKey, keyid: &str) -> Envelope {
    let jcs = dsse::canonical_json(payload).unwrap_or_default();
    dsse::sign(payload_type, &jcs, keyid, key)
}

pub fn interpreter_cert(name: &str) -> Envelope {
    sign_with(INTERPRETER_PAYLOAD_TYPE, &interpreter_payload(name, "active"), &verifier_key(), VERIFIER_KEYID)
}

pub fn payload_sha(env: &Envelope) -> String {
    env.payload_bytes().map(|b| sha256_hex(&b)).unwrap_or_default()
}

/// Knobs for a fixture graft certificate.
#[derive(Debug, Clone)]
pub struct CertSpec {
    pub tier: &'static str,
    pub audience: String,
    pub not_before_s: u64,
    pub expires_at_s: u64,
    pub effective_config_sha256: String,
    pub module: String,
    pub interpreter_cert_sha256: String,
    /// The approver registry the plugin configurations are computed with (BLOCK A2 carries its signer's key).
    pub approvers: Approvers,
}

/// The approver registry of the fixture controller (`config`): the shipped file plus the fixture keyed approver.
pub fn approvers() -> Approvers {
    let mut a = Approvers::parse(crate::policyfile::DEFAULT_APPROVERS).unwrap_or_default();
    a.add_keyed(keyed_approver(&["sandbox-room-*", "prod-*"]));
    a
}

impl CertSpec {
    pub fn normalize(now_ms: u64) -> CertSpec {
        CertSpec {
            tier: "NORMALIZE",
            audience: AUDIENCE.into(),
            not_before_s: now_ms / 1000 - 60,
            expires_at_s: now_ms / 1000 + 24 * 3600,
            effective_config_sha256: effective_config_sha256(&crate::sim::base_config_dump()).unwrap_or_default(),
            module: "wg-normalize".into(),
            interpreter_cert_sha256: payload_sha(&interpreter_cert("wg-normalize")),
            approvers: approvers(),
        }
    }

    pub fn block(now_ms: u64) -> CertSpec {
        CertSpec { tier: "BLOCK", module: "wg-block".into(), interpreter_cert_sha256: payload_sha(&interpreter_cert("wg-block")), ..CertSpec::normalize(now_ms) }
    }
}

/// The GraftEvidence payload for `ir`, with plugin hashes computed exactly as Layer 2 recomputes them.
pub fn graft_payload(ir: &Value, spec: &CertSpec) -> Value {
    let typed = graft_ir::from_value(ir).ok();
    let r = route();
    let ctx = PluginContext { schema: Some(&r.schema), approvers: &spec.approvers, expires_at_s: spec.expires_at_s, max_body: profile(ProfileName::Demo).max_body };
    let (off, obs, enf) = match typed.as_ref().and_then(|t| all_modes(t, &ctx).ok()) {
        Some([a, b, c]) => (a.sha256, b.sha256, c.sha256),
        None => (hex_of('2'), hex_of('3'), hex_of('4')),
    };
    let sem = typed.as_ref().and_then(|t| graft_ir::semantic_ir_sha256(t).ok()).unwrap_or_else(|| hex_of('5'));
    json!({
        "graft_id": ir.get("graft_id").cloned().unwrap_or(json!("graft-20261203-001")),
        "semantic_ir_sha256": sem,
        "tier": spec.tier,
        "interpreter": {"module_sha256": module(&spec.module).sha256, "interpreter_cert_sha256": spec.interpreter_cert_sha256, "abi_path": "R"},
        "plugin_config_sha256": {"OFF": off, "OBSERVE": obs, "ENFORCE": enf},
        "envoy_effective_config_sha256": spec.effective_config_sha256,
        "runtime": {
            "envoy_image_digest": format!("sha256:{}", hex_of('6')),
            "envoy_build_version": "1.39.1",
            "v8_version": "fixture",
            "runtime_guard_forward_added_data_on_continue": true,
            "normalization_policy_sha256": hex_of('7'),
            "response_normalization_sha256": hex_of('8'),
        },
        "openapi_spec_sha256": wg_verifier::fixtures::openapi_sha256(),
        "media_types": ir.get("media_types").cloned().unwrap_or(json!(["application/json"])),
        "route_scope": ir.get("route_scope").cloned().unwrap_or(json!({"method": "POST", "path": "/api/v1/items"})),
        "audience": {"envoy_cluster": spec.audience, "listener": "ingress_http"},
        "backend": {"image_digest": format!("sha256:{}", hex_of('9')), "commit": "fixture", "label": "our-test-backend"},
        "verification": {
            "seed_source": "verifier_csprng", "seed": 1, "n_iid": 10000, "n_directed": 400, "n_corpus": 20,
            "counterexamples": 0, "iid_upper_bound_95": "3/10000", "envoy_diff_mismatches": 0, "backend_diff_failures": 0,
            "framing_violations": 0, "matrix_cells": {"passed": 1344, "envoy_rejects": 0}, "modes_tested": ["OBSERVE", "ENFORCE"],
            "parsers_checked": ["serde_json", "model-backend"], "unsupported_schema_keywords": [],
        },
        "corpus": {"provenance": "synthetic_sandbox", "corpus_sha256": hex_of('a'), "count": 20},
        "schema_amendment": ir.get("schema_amendment").cloned().unwrap_or(Value::Null),
        "lifecycle": {
            "not_before": crate::time::utc(spec.not_before_s),
            "expires_at": crate::time::utc(spec.expires_at_s),
            "max_renewals": 2,
            "renewal_key": "fixture",
        },
        "nonce": "00112233445566778899aabbccddeeff",
    })
}

pub fn graft_cert(ir: &Value, spec: &CertSpec) -> Envelope {
    sign_with(GRAFT_PAYLOAD_TYPE, &graft_payload(ir, spec), &verifier_key(), VERIFIER_KEYID)
}

pub fn keyed_approver(audiences: &[&str]) -> KeyedApprover {
    KeyedApprover {
        approver_id: APPROVER_ID.into(),
        keyid: APPROVER_KEYID.into(),
        public_key: approver_key().verifying_key(),
        audiences: audiences.iter().map(|s| s.to_string()).collect(),
    }
}

/// Sign a keyed approval in place.
pub fn sign_approval(a: &mut crate::approval::Approval, key: &SigningKey, keyid: &str) {
    a.signature = None;
    let msg = a.signing_bytes().unwrap_or_default();
    a.signature = Some(crate::approval::ApprovalSignature { keyid: keyid.into(), sig: STANDARD.encode(key.sign(&msg).to_bytes()) });
}

/// Controller configuration for the sandbox audience with the fixture catalog.
pub fn config(profile_name: ProfileName, audience: &str, now_ms: u64) -> ControllerConfig {
    let mut c = ControllerConfig::new(profile_name, audience);
    c.routes = vec![route()];
    c.verifier_keys = allowlist();
    c.approvers = approvers();
    c.modules = modules();
    c.interpreter_certs = vec![interpreter_cert("wg-normalize"), interpreter_cert("wg-block")];
    let ir = normalize_ir(CATALOG_GRAFT_ID, &["/limit"]);
    let spec = CertSpec { audience: audience.to_string(), ..CertSpec::normalize(now_ms) };
    c.catalog = vec![CatalogEntry { cert: graft_cert(&ir, &spec), ir }];
    c
}

/// A controller plus simulated Envoy at `T0_MS`.
pub fn sandbox(profile_name: ProfileName, audience: &str) -> Result<(Controller, SimEnvoy), String> {
    let cfg = config(profile_name, audience, T0_MS);
    let ctl = Controller::new(cfg, Ledger::new(ledger_key()))?;
    Ok((ctl, SimEnvoy::new(T0_MS)))
}
