//! Strict loader and canonical serializer (REQ-IR-01, REQ-IR-02).

use serde_json::Value;

use crate::error::IrError;
use crate::hash::canonical_bytes;
use crate::json::parse_strict;
use crate::types::GraftIr;
use crate::validate::validate;

/// Validate a parsed value, then build the typed IR (`deny_unknown_fields`).
///
/// The IR is stricter than JSON Schema in one place: numbers must be written as integers.
/// The schema calls `2.0` an integer; the typed IR rejects it (`IR_SCHEMA`), so a float
/// lexeme is never loaded and `tier()` answers REFUSE for it.
pub fn from_value(v: &Value) -> Result<GraftIr, IrError> {
    validate(v)?;
    serde_json::from_value::<GraftIr>(v.clone()).map_err(|e| IrError::Schema(e.to_string()))
}

/// Strict load: size and depth limits, duplicate keys, schema, `ir_version`.
pub fn load(bytes: &[u8]) -> Result<GraftIr, IrError> {
    from_value(&parse_strict(bytes)?)
}

/// Serialize the IR in RFC 8785 form.
pub fn to_canonical_json(ir: &GraftIr) -> Result<Vec<u8>, IrError> {
    canonical_bytes(ir)
}

/// Load, then re-serialize canonically. Idempotent: `canonicalize(canonicalize(x)) == canonicalize(x)`.
pub fn canonicalize(bytes: &[u8]) -> Result<Vec<u8>, IrError> {
    to_canonical_json(&load(bytes)?)
}
