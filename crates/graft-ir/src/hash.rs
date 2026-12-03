//! Canonical hashing (REQ-IR-02): `semantic_ir` is the IR without `graft_id`;
//! `semantic_ir_sha256` is SHA-256 over its RFC 8785 serialization.

use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::error::IrError;
use crate::jcs::to_jcs;
use crate::types::GraftIr;
use crate::validate::EMPTY_SHA256_HEX;

fn hex(bytes: &[u8]) -> String {
    let mut s = String::with_capacity(bytes.len().saturating_mul(2));
    for b in bytes {
        for nibble in [b / 16, b % 16] {
            if let Some(c) = char::from_digit(u32::from(nibble), 16) {
                s.push(c);
            }
        }
    }
    s
}

/// SHA-256 of `bytes` as lowercase hex. Empty input is an error: a hash over
/// nothing means a producer lost its payload (REQ-IR-02.4).
pub fn sha256_hex(bytes: &[u8]) -> Result<String, IrError> {
    if bytes.is_empty() {
        return Err(IrError::EmptyHash);
    }
    Ok(hex(&Sha256::digest(bytes)))
}

/// Consumer-side check: reject a record whose digest is the empty-input digest.
pub fn reject_empty_digest(hex_digest: &str) -> Result<(), IrError> {
    if hex_digest.eq_ignore_ascii_case(EMPTY_SHA256_HEX) {
        Err(IrError::EmptyHash)
    } else {
        Ok(())
    }
}

/// The IR as a JSON value (all fields, including `graft_id`).
pub fn ir_value(ir: &GraftIr) -> Result<Value, IrError> {
    serde_json::to_value(ir).map_err(|e| IrError::Canonical(e.to_string()))
}

/// `semantic_ir`: the IR with `graft_id` removed.
pub fn semantic_ir(ir: &GraftIr) -> Result<Value, IrError> {
    let mut v = ir_value(ir)?;
    if let Value::Object(map) = &mut v {
        map.remove("graft_id");
    }
    Ok(v)
}

/// JCS bytes of the full IR.
pub fn canonical_bytes(ir: &GraftIr) -> Result<Vec<u8>, IrError> {
    to_jcs(&ir_value(ir)?)
}

/// JCS bytes of `semantic_ir`.
pub fn semantic_ir_jcs(ir: &GraftIr) -> Result<Vec<u8>, IrError> {
    to_jcs(&semantic_ir(ir)?)
}

/// `semantic_ir_sha256` as lowercase hex.
pub fn semantic_ir_sha256(ir: &GraftIr) -> Result<String, IrError> {
    sha256_hex(&semantic_ir_jcs(ir)?)
}

/// Renewals are counted per `(semantic_ir_sha256, route_scope)` (REQ-IR-02.3).
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct RenewalKey {
    pub semantic_ir_sha256: String,
    pub method: String,
    pub path: String,
}

pub fn renewal_key(ir: &GraftIr) -> Result<RenewalKey, IrError> {
    Ok(RenewalKey {
        semantic_ir_sha256: semantic_ir_sha256(ir)?,
        method: ir.route_scope.method.to_string(),
        path: ir.route_scope.path.as_str().to_string(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn known_digests() {
        assert_eq!(
            sha256_hex(b"abc").unwrap(),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        assert_eq!(sha256_hex(b"").unwrap_err(), IrError::EmptyHash);
        assert_eq!(reject_empty_digest(EMPTY_SHA256_HEX), Err(IrError::EmptyHash));
        assert_eq!(reject_empty_digest(&EMPTY_SHA256_HEX.to_uppercase()), Err(IrError::EmptyHash));
        assert!(reject_empty_digest(&"a".repeat(64)).is_ok());
    }
}
