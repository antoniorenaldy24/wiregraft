//! Keyed schema-amendment verification for A2 triggers (REQ-A-02, task 7).
//!
//! The signed message is `AMENDMENT_DOMAIN || JCS({"amendment": <amendment
//! without sig>, "route_scope": ..., "trigger": ...})`. Binding the route and
//! trigger stops a signature from being lifted onto another graft. This layout
//! is this crate's choice and is `[VERIFY-BUILD]` against the approver tooling.
//! Which signers count as `keyed` is the verifier's decision (the approver registry).

use std::collections::BTreeMap;

use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use ed25519_dalek::{Signature, VerifyingKey};
use serde_json::{Map, Value};

use crate::error::IrError;
use crate::jcs::to_jcs;
use crate::types::GraftIr;

/// Domain separation prefix of the signed message.
pub const AMENDMENT_DOMAIN: &[u8] = b"wiregraft.ir.v2.amendment\n";

/// Checks a signature from a keyed approver. Implementations must be pure.
pub trait AmendmentVerifier {
    fn verify_keyed(&self, signer: &str, message: &[u8], signature: &[u8]) -> bool;
}

/// Verifier that accepts nothing (default for callers with no approver registry).
#[derive(Debug, Clone, Copy, Default)]
pub struct RejectAllAmendments;

impl AmendmentVerifier for RejectAllAmendments {
    fn verify_keyed(&self, _signer: &str, _message: &[u8], _signature: &[u8]) -> bool {
        false
    }
}

/// Keyed approvers with Ed25519 public keys.
#[derive(Debug, Clone, Default)]
pub struct Ed25519Registry {
    keys: BTreeMap<String, VerifyingKey>,
}

impl Ed25519Registry {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn insert(&mut self, signer: &str, public_key: &[u8; 32]) -> Result<(), IrError> {
        let key = VerifyingKey::from_bytes(public_key)
            .map_err(|e| IrError::Amendment(format!("bad public key: {e}")))?;
        self.keys.insert(signer.to_string(), key);
        Ok(())
    }
}

impl AmendmentVerifier for Ed25519Registry {
    fn verify_keyed(&self, signer: &str, message: &[u8], signature: &[u8]) -> bool {
        let Some(key) = self.keys.get(signer) else {
            return false;
        };
        let Ok(raw) = <[u8; 64]>::try_from(signature) else {
            return false;
        };
        key.verify_strict(message, &Signature::from_bytes(&raw)).is_ok()
    }
}

/// The exact bytes a keyed approver signs.
pub fn amendment_message(ir: &GraftIr) -> Result<Vec<u8>, IrError> {
    let Some(amendment) = &ir.schema_amendment else {
        return Err(IrError::Amendment("no schema_amendment".to_string()));
    };
    let to_value = |v: Result<Value, serde_json::Error>| v.map_err(|e| IrError::Amendment(e.to_string()));
    let mut amendment_value = to_value(serde_json::to_value(amendment))?;
    if let Value::Object(m) = &mut amendment_value {
        m.remove("sig");
    }
    let mut root = Map::new();
    root.insert("amendment".to_string(), amendment_value);
    root.insert("route_scope".to_string(), to_value(serde_json::to_value(&ir.route_scope))?);
    root.insert("trigger".to_string(), to_value(serde_json::to_value(&ir.trigger))?);
    let mut message = AMENDMENT_DOMAIN.to_vec();
    message.extend_from_slice(&to_jcs(&Value::Object(root))?);
    Ok(message)
}

/// True when the IR carries an amendment whose signature a keyed approver made.
pub fn verify_amendment(ir: &GraftIr, verifier: &dyn AmendmentVerifier) -> bool {
    let Some(amendment) = &ir.schema_amendment else {
        return false;
    };
    let Ok(sig) = STANDARD.decode(amendment.sig.as_bytes()) else {
        return false;
    };
    let Ok(message) = amendment_message(ir) else {
        return false;
    };
    verifier.verify_keyed(amendment.signer.as_str(), &message, &sig)
}
