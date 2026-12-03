//! Keyed schema-amendment verification (REQ-A-02, task 7).
mod common;

use common::*;
use ed25519_dalek::{Signer, SigningKey};
use graft_ir::{amendment_message, from_value, verify_amendment, Ed25519Registry, RejectAllAmendments, AMENDMENT_DOMAIN};
use proptest::prelude::*;
use serde_json::{json, Value};

fn ir_value() -> Value {
    sign(json!({
        "ir_version": "wiregraft.ir.v2", "graft_id": "graft-20261202-004",
        "route_scope": {"method": "POST", "path": "/api/v1/items"},
        "openapi_spec_sha256": "a".repeat(64), "media_types": ["application/json"],
        "action": "BLOCK", "transforms": [],
        "trigger": {"group": "A2_CONTRACT", "kind": "body_exceeds", "limit": 65536},
        "schema_amendment": {"description": "bodies over 64 KiB are not part of the contract",
            "rule": "Content-Length <= 65536", "rejected_examples": ["a 70000 byte body"], "signer": SIGNER, "sig": "AAAA"},
        "policy": {"overflow": "PASSTHROUGH", "content_encoding": "PASSTHROUGH",
                   "signed_requests": "PASSTHROUGH", "max_spans": 16, "ttl_seconds": 3600}
    }))
}

#[test]
fn signed_amendment_verifies_only_for_the_keyed_signer() {
    let ir = from_value(&ir_value()).unwrap();
    assert!(verify_amendment(&ir, &registry()));
    assert!(!verify_amendment(&ir, &RejectAllAmendments));
    assert!(!verify_amendment(&ir, &Ed25519Registry::new()));
    // a registry holding a different key for the same signer name
    let mut other = Ed25519Registry::new();
    other.insert(SIGNER, SigningKey::from_bytes(&[9u8; 32]).verifying_key().as_bytes()).unwrap();
    assert!(!verify_amendment(&ir, &other));
}

#[test]
fn message_has_a_domain_prefix_and_excludes_the_signature() {
    let ir = from_value(&ir_value()).unwrap();
    let msg = amendment_message(&ir).unwrap();
    assert!(msg.starts_with(AMENDMENT_DOMAIN));
    let body = String::from_utf8(msg[AMENDMENT_DOMAIN.len()..].to_vec()).unwrap();
    assert!(body.starts_with(r#"{"amendment":{"description":"#));
    assert!(!body.contains("\"sig\""));
    assert!(body.contains(r#""route_scope":{"method":"POST","path":"/api/v1/items"}"#));
    assert!(body.contains(r#""trigger":{"group":"A2_CONTRACT","kind":"body_exceeds","limit":65536}"#));
}

#[test]
fn a_signature_made_without_the_domain_prefix_is_rejected() {
    let ir = from_value(&ir_value()).unwrap();
    let msg = amendment_message(&ir).unwrap();
    let bare = &msg[AMENDMENT_DOMAIN.len()..];
    let sig = signing_key().sign(bare);
    use base64::Engine;
    let mut v = ir_value();
    v["schema_amendment"]["sig"] = json!(base64::engine::general_purpose::STANDARD.encode(sig.to_bytes()));
    assert!(!verify_amendment(&from_value(&v).unwrap(), &registry()));
}

#[test]
fn no_amendment_means_no_verification() {
    let mut v = ir_value();
    v["action"] = json!("BLOCK");
    v["trigger"] = json!({"group": "A1_SYNTAX", "kind": "invalid_utf8"});
    v.as_object_mut().unwrap().remove("schema_amendment");
    let ir = from_value(&v).unwrap();
    assert!(!verify_amendment(&ir, &registry()));
    assert!(amendment_message(&ir).is_err());
}

#[test]
fn a_weak_public_key_is_not_accepted_for_signing_garbage() {
    let ir = from_value(&ir_value()).unwrap();
    let mut r = Ed25519Registry::new();
    // identity point encoding: a degenerate key must not verify an arbitrary signature
    let mut identity = [0u8; 32];
    identity[0] = 1;
    if r.insert(SIGNER, &identity).is_ok() {
        assert!(!verify_amendment(&ir, &r));
    }
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(200))]

    #[test]
    fn any_change_to_a_signed_field_breaks_the_signature(
        description in "[a-z ]{1,30}",
        rule in "[a-z ]{1,30}",
        limit in 1u32..16_777_216,
    ) {
        let original = ir_value();
        let ok = from_value(&original).unwrap();
        prop_assert!(verify_amendment(&ok, &registry()));
        for (path, new) in [
            (vec!["schema_amendment", "description"], json!(description.clone())),
            (vec!["schema_amendment", "rule"], json!(rule.clone())),
            (vec!["trigger", "limit"], json!(limit)),
        ] {
            let mut v = original.clone();
            let mut node = &mut v;
            for k in &path[..path.len() - 1] {
                node = &mut node[*k];
            }
            let leaf = path[path.len() - 1];
            let changed = node[leaf] != new;
            node[leaf] = new;
            let ir = from_value(&v).unwrap();
            prop_assert_eq!(verify_amendment(&ir, &registry()), !changed);
        }
    }
}
