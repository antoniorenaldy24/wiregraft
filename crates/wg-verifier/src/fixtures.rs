//! Sandbox fixtures: a small OpenAPI route, fixture IRs, a fixture interpreter registry and a keyed
//! approver. Used by the tests, the mutation suite and the `mutation-test` subcommand.
//!
//! Everything here is a fixture. The interpreter certificates are issued from fixture build facts (not
//! from the real `wg-*.wasm` files, whose reachable panic sites are not zero), and the keys are fixed
//! test keys. Nothing here is a certificate of a real module.

use std::collections::BTreeSet;

use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use ed25519_dalek::{Signer, SigningKey};
use graft_ir::{amendment_message, from_value, sha256_hex, to_jcs, Ed25519Registry};
use serde_json::{json, Value};

use crate::custody::Custody;
use crate::error::VerifyError;
use crate::interp::{certify_interpreter, InterpreterPolicy, InterpreterRegistry, InterpreterRequest};
use crate::intake::{admit, Admitted, ApiIdentity, IntakeEnv};
use crate::policy::Revocations;

pub const METHOD: &str = "POST";
pub const PATH: &str = "/api/v1/items";
pub const MEDIA: &str = "application/json";

pub fn hex_of(c: char) -> String {
    std::iter::repeat_n(c, 64).collect()
}

/// The OpenAPI document the fixtures run against (JSON).
pub fn openapi_json() -> Value {
    json!({
      "openapi": "3.0.3",
      "info": {"title": "wiregraft sandbox", "version": "1"},
      "paths": {
        PATH: {
          "post": {
            "requestBody": {"content": {MEDIA: {"schema": {
              "type": "object",
              "required": ["name", "limit"],
              "additionalProperties": false,
              "properties": {
                "name": {"type": "string", "minLength": 1, "maxLength": 20},
                "limit": {"type": "integer", "format": "int32", "minimum": 1, "maximum": 100},
                "count": {"type": "integer", "format": "int64", "minimum": 0},
                "nested": {"type": "object", "additionalProperties": false, "properties": {
                  "qty": {"type": "integer", "format": "int32", "minimum": 0, "maximum": 1000}
                }},
                "tags": {"type": "array", "maxItems": 3, "items": {"type": "string", "maxLength": 8}},
                "id": {"type": "string", "readOnly": true},
                "created_at": {"type": "string", "format": "date-time", "readOnly": true}
              }
            }}}},
            "responses": {"201": {"content": {MEDIA: {"schema": {
              "type": "object",
              "additionalProperties": true,
              "required": ["id"],
              "properties": {"id": {"type": "string"}, "created_at": {"type": "string", "format": "date-time"}}
            }}}}}
          }
        }
      }
    })
}

pub fn openapi_bytes() -> Vec<u8> {
    serde_json::to_vec(&openapi_json()).unwrap_or_default()
}

pub fn openapi_sha256() -> String {
    sha256_hex(&openapi_bytes()).unwrap_or_default()
}

fn ir_base(action: &str, spec_sha: &str) -> Value {
    json!({
      "ir_version": "wiregraft.ir.v2",
      "route_scope": {"method": METHOD, "path": PATH},
      "openapi_spec_sha256": spec_sha,
      "media_types": [MEDIA],
      "action": action,
      "transforms": [],
      "policy": {"overflow": "PASSTHROUGH", "content_encoding": "PASSTHROUGH", "signed_requests": "PASSTHROUGH", "max_spans": 8, "ttl_seconds": 3600}
    })
}

/// `semantic_ir` for a Normalize graft on the given pointers.
pub fn normalize_semantic_ir(pointers: &[&str]) -> Value {
    let mut v = ir_base("NORMALIZE", &openapi_sha256());
    v["transforms"] = Value::Array(pointers.iter().map(|p| json!({"op": "int_from_lexical", "json_pointer": p})).collect());
    v
}

/// `semantic_ir` for an A1 Block graft.
pub fn block_a1_semantic_ir(kind: &str) -> Value {
    let mut v = ir_base("BLOCK", &openapi_sha256());
    v["trigger"] = json!({"group": "A1_SYNTAX", "kind": kind});
    v
}

/// `semantic_ir` for an A2 Block graft, with an amendment signed by `approver`.
pub fn block_a2_semantic_ir(kind: &str, limit: Option<u64>, pointer: Option<&str>, approver_id: &str, approver: &SigningKey) -> Result<Value, VerifyError> {
    let mut v = ir_base("BLOCK", &openapi_sha256());
    let mut trig = json!({"group": "A2_CONTRACT", "kind": kind});
    if let Some(l) = limit {
        trig["limit"] = json!(l);
    }
    if let Some(p) = pointer {
        trig["json_pointer"] = json!(p);
    }
    v["trigger"] = trig;
    v["schema_amendment"] = json!({
        "description": "The backend never accepts this input.",
        "rule": format!("Reject requests matching trigger {kind}."),
        "rejected_examples": ["{}"],
        "signer": approver_id,
        "sig": "AA=="
    });
    let mut with_id = v.clone();
    with_id["graft_id"] = json!("graft-20261203-001");
    let ir = from_value(&with_id).map_err(|e| VerifyError::IrInvalid(e.to_string()))?;
    let msg = amendment_message(&ir).map_err(|e| VerifyError::IrInvalid(e.to_string()))?;
    v["schema_amendment"]["sig"] = json!(STANDARD.encode(approver.sign(&msg).to_bytes()));
    Ok(v)
}

/// The request wg-controller sends: `semantic_ir` is the JCS text.
pub fn request_bytes(graft_id: &str, semantic_ir: &Value, tier: Option<&str>) -> Result<Vec<u8>, VerifyError> {
    let text = to_jcs(semantic_ir).map_err(|e| VerifyError::IrInvalid(e.to_string()))?;
    let mut r = json!({
        "graft_id": graft_id,
        "semantic_ir": String::from_utf8_lossy(&text),
        "route_scope": {"method": METHOD, "path": PATH},
        "openapi_spec_sha256": openapi_sha256(),
        "envoy_effective_config_sha256": hex_of('e'),
    });
    if let Some(t) = tier {
        r["tier"] = json!(t);
    }
    serde_json::to_vec(&r).map_err(|e| VerifyError::BadRequest(e.to_string()))
}

pub struct Sandbox {
    pub custody: Custody,
    pub approver_id: String,
    pub approver_key: SigningKey,
    pub approvers: Ed25519Registry,
    pub interpreters: InterpreterRegistry,
    pub revocations: Revocations,
    pub spec: Vec<u8>,
}

pub fn interpreter_request(module: &str, imports: &[&str]) -> InterpreterRequest {
    InterpreterRequest {
        module_name: module.to_string(),
        module_sha256: hex_of(if module == "wg-block" { 'b' } else { 'a' }),
        unstripped_sha256: hex_of('c'),
        restripped_sha256: hex_of(if module == "wg-block" { 'b' } else { 'a' }),
        source_commit: "0123456789abcdef0123456789abcdef01234567".into(),
        cargo_lock_sha256: hex_of('d'),
        toolchain_image_digest: format!("sha256:{}", hex_of('f')),
        imports: imports.iter().map(|s| s.to_string()).collect(),
        memory_max_pages: 16,
        abi_path: "R".into(),
        panic_sites: 0,
        panic_sites_inventory_sha256: None,
        wasm_features_valid: true,
        fault_behavior_passed: true,
        fuzz_cpu_hours: 2.5,
        fuel_a: 1200.0,
        fuel_b: 14.5,
        v8_timing: vec![("1KiB".into(), 40.0), ("64KiB".into(), 900.5)],
        issued_at: "2026-12-03T00:00:00Z".into(),
    }
}

impl Sandbox {
    pub fn new() -> Result<Sandbox, VerifyError> {
        let custody = Custody::from_seed([7u8; 32], "wg-verifier-fixture");
        let approver_key = SigningKey::from_bytes(&[9u8; 32]);
        let mut approvers = Ed25519Registry::new();
        approvers.insert("approver-1", &approver_key.verifying_key().to_bytes()).map_err(|e| VerifyError::Custody(e.to_string()))?;
        let mut interpreters = InterpreterRegistry::new(custody.verifying_key(), custody.keyid());
        let normalize_imports = ["proxy_get_buffer_bytes", "proxy_set_buffer_bytes", "proxy_get_header_map_pairs", "proxy_replace_header_map_value", "proxy_increment_metric"];
        let mut block_imports = normalize_imports.to_vec();
        block_imports.push("proxy_send_local_response");
        for (module, imports) in [("wg-normalize", normalize_imports.to_vec()), ("wg-block", block_imports)] {
            let policy = InterpreterPolicy {
                import_allowlist: imports.iter().map(|s| s.to_string()).collect::<BTreeSet<_>>(),
                min_fuzz_cpu_hours: 2.0,
                seed: 11,
                native_cases: 40,
            };
            let env = certify_interpreter(&interpreter_request(module, &imports), &policy, &custody)?;
            interpreters.add(&env)?;
        }
        Ok(Sandbox { custody, approver_id: "approver-1".into(), approver_key, approvers, interpreters, revocations: Revocations::default(), spec: openapi_bytes() })
    }

    pub fn admit(&self, graft_id: &str, semantic_ir: &Value, tier: Option<&str>) -> Result<Admitted, VerifyError> {
        let raw = request_bytes(graft_id, semantic_ir, tier)?;
        admit(
            &raw,
            &ApiIdentity::from_api("d1-user-1")?,
            &IntakeEnv { spec: &self.spec, approvers: &self.approvers, interpreters: &self.interpreters, revocations: &self.revocations, pinned_module_sha256: None },
        )
    }

    pub fn normalize(&self) -> Result<Admitted, VerifyError> {
        self.admit("graft-20261203-001", &normalize_semantic_ir(&["/limit", "/count", "/nested/qty"]), Some("NORMALIZE"))
    }

    pub fn block_a1(&self, kind: &str) -> Result<Admitted, VerifyError> {
        self.admit("graft-20261203-002", &block_a1_semantic_ir(kind), Some("BLOCK"))
    }

    pub fn block_a2(&self, kind: &str, limit: Option<u64>, pointer: Option<&str>) -> Result<Admitted, VerifyError> {
        let ir = block_a2_semantic_ir(kind, limit, pointer, &self.approver_id, &self.approver_key)?;
        self.admit("graft-20261203-003", &ir, Some("BLOCK"))
    }
}
