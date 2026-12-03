//! Validator for `schemas/graft-ir.v2.json` (REQ-IR-01.1, REQ-C-03).
//!
//! Hand-written because typify cannot generate `if/then`. Every keyword in the
//! canonical schema is mirrored here, and `tests/schema_diff.rs` checks this
//! validator against the untouched schema with a general-purpose validator.
//! Unknown fields are rejected. `contentEncoding` is an annotation (2020-12);
//! the signature bytes are checked where the amendment is verified.

use serde_json::{Map, Value};

use crate::error::IrError;

pub const IR_VERSION: &str = "wiregraft.ir.v2";
/// SHA-256 of the empty input (rejected everywhere, REQ-IR-02.4).
pub const EMPTY_SHA256_HEX: &str = "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855";
/// Pointer depth limit D_ptr.
pub const D_PTR: usize = 8;

const ROOT_REQUIRED: [&str; 8] = [
    "ir_version",
    "graft_id",
    "route_scope",
    "openapi_spec_sha256",
    "media_types",
    "action",
    "transforms",
    "policy",
];
const ROOT_ALLOWED: [&str; 10] = [
    "ir_version",
    "graft_id",
    "route_scope",
    "openapi_spec_sha256",
    "media_types",
    "action",
    "transforms",
    "policy",
    "trigger",
    "schema_amendment",
];
const METHODS: [&str; 5] = ["GET", "POST", "PUT", "PATCH", "DELETE"];
const OPS: [&str; 2] = ["int_from_lexical", "bool_from_lexical"];
const GROUPS: [&str; 2] = ["A1_SYNTAX", "A2_CONTRACT"];
const KINDS: [&str; 6] = [
    "invalid_utf8",
    "json_syntax_error",
    "string_contains_nul",
    "json_depth_exceeds",
    "body_exceeds",
    "unsupported_content_encoding",
];

fn fail<T>(path: &str, msg: &str) -> Result<T, IrError> {
    Err(IrError::Schema(format!("{path}: {msg}")))
}

fn obj<'a>(v: &'a Value, path: &str) -> Result<&'a Map<String, Value>, IrError> {
    match v {
        Value::Object(m) => Ok(m),
        _ => fail(path, "expected an object"),
    }
}

fn arr<'a>(v: &'a Value, path: &str) -> Result<&'a Vec<Value>, IrError> {
    match v {
        Value::Array(a) => Ok(a),
        _ => fail(path, "expected an array"),
    }
}

fn string<'a>(v: &'a Value, path: &str) -> Result<&'a str, IrError> {
    match v {
        Value::String(s) => Ok(s),
        _ => fail(path, "expected a string"),
    }
}

fn one_of<'a>(v: &'a Value, path: &str, options: &[&str]) -> Result<&'a str, IrError> {
    let s = string(v, path)?;
    if options.contains(&s) {
        Ok(s)
    } else {
        fail(path, "value is not in the allowed set")
    }
}

fn req<'a>(m: &'a Map<String, Value>, key: &str, path: &str) -> Result<&'a Value, IrError> {
    m.get(key)
        .ok_or_else(|| IrError::Schema(format!("{path}: missing required property {key}")))
}

fn props(m: &Map<String, Value>, path: &str, required: &[&str], allowed: &[&str]) -> Result<(), IrError> {
    for k in required {
        if !m.contains_key(*k) {
            return fail(path, &format!("missing required property {k}"));
        }
    }
    for k in m.keys() {
        if !allowed.contains(&k.as_str()) {
            return fail(path, &format!("unknown property {k}"));
        }
    }
    Ok(())
}

/// JSON-Schema `integer` within `[min, max]` (a float with zero fraction counts).
fn int_in(v: &Value, path: &str, min: i64, max: i64) -> Result<(), IrError> {
    let Value::Number(n) = v else {
        return fail(path, "expected an integer");
    };
    let Some(f) = n.as_f64() else {
        return fail(path, "expected an integer");
    };
    if !f.is_finite() || f.fract() != 0.0 {
        return fail(path, "expected an integer");
    }
    if f < min as f64 || f > max as f64 {
        return fail(path, "integer out of range");
    }
    Ok(())
}

fn str_len_in(v: &Value, path: &str, min: usize, max: usize) -> Result<(), IrError> {
    let n = string(v, path)?.chars().count();
    if n < min || n > max {
        return fail(path, "string length out of range");
    }
    Ok(())
}

/// Split an RFC 6901 pointer matching `^(/([^/~]|~[01])+){1,8}$`.
pub(crate) fn pointer_tokens(s: &str) -> Option<Vec<&str>> {
    let rest = s.strip_prefix('/')?;
    let tokens: Vec<&str> = rest.split('/').collect();
    if tokens.is_empty() || tokens.len() > D_PTR {
        return None;
    }
    for t in &tokens {
        if t.is_empty() {
            return None;
        }
        let mut chars = t.chars();
        while let Some(c) = chars.next() {
            if c == '~' && !matches!(chars.next(), Some('0' | '1')) {
                return None;
            }
        }
    }
    Some(tokens)
}

fn pointer(v: &Value, path: &str) -> Result<(), IrError> {
    let s = string(v, path)?;
    match pointer_tokens(s) {
        Some(_) => Ok(()),
        None => fail(path, "not an RFC 6901 pointer of depth 1..8"),
    }
}

fn is_lower_hex(s: &str) -> bool {
    s.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

fn graft_id_ok(s: &str) -> bool {
    // ^graft-[0-9]{8}-[0-9]{3}$
    let Some(rest) = s.strip_prefix("graft-") else {
        return false;
    };
    let Some((date, seq)) = rest.split_once('-') else {
        return false;
    };
    date.len() == 8
        && seq.len() == 3
        && date.bytes().all(|b| b.is_ascii_digit())
        && seq.bytes().all(|b| b.is_ascii_digit())
}

fn media_type_ok(s: &str) -> bool {
    // ^[a-z0-9.+-]+/[a-z0-9.+-]+$
    let part = |p: &str| {
        !p.is_empty()
            && p.bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'.' | b'+' | b'-'))
    };
    match s.split_once('/') {
        Some((a, b)) => part(a) && part(b),
        None => false,
    }
}

fn route_scope(v: &Value, path: &str) -> Result<(), IrError> {
    let m = obj(v, path)?;
    props(m, path, &["method", "path"], &["method", "path"])?;
    one_of(req(m, "method", path)?, &format!("{path}.method"), &METHODS)?;
    let p = format!("{path}.path");
    let s = string(req(m, "path", path)?, &p)?;
    // ^/[^?#*]*$ and maxLength 256
    if !s.starts_with('/') || s.contains(['?', '#', '*']) {
        return fail(&p, "must be an exact path without query, fragment or wildcard");
    }
    str_len_in(&Value::String(s.to_string()), &p, 0, 256)
}

fn transforms(v: &Value, path: &str) -> Result<usize, IrError> {
    let items = arr(v, path)?;
    if items.len() > 4 {
        return fail(path, "at most 4 transforms");
    }
    for (i, item) in items.iter().enumerate() {
        let p = format!("{path}[{i}]");
        let m = obj(item, &p)?;
        props(m, &p, &["op", "json_pointer"], &["op", "json_pointer"])?;
        one_of(req(m, "op", &p)?, &format!("{p}.op"), &OPS)?;
        pointer(req(m, "json_pointer", &p)?, &format!("{p}.json_pointer"))?;
    }
    Ok(items.len())
}

/// Returns the trigger's group string.
fn trigger<'a>(v: &'a Value, path: &str) -> Result<&'a str, IrError> {
    let m = obj(v, path)?;
    props(m, path, &["group", "kind"], &["group", "kind", "json_pointer", "limit"])?;
    let group = one_of(req(m, "group", path)?, &format!("{path}.group"), &GROUPS)?;
    let kind = one_of(req(m, "kind", path)?, &format!("{path}.kind"), &KINDS)?;
    if let Some(p) = m.get("json_pointer") {
        pointer(p, &format!("{path}.json_pointer"))?;
    }
    if let Some(l) = m.get("limit") {
        int_in(l, &format!("{path}.limit"), 1, 16_777_216)?;
    }
    // allOf (if/then)
    let a1 = matches!(kind, "invalid_utf8" | "json_syntax_error");
    if a1 && group != "A1_SYNTAX" {
        return fail(path, "A1 kinds require group A1_SYNTAX");
    }
    if !a1 && group != "A2_CONTRACT" {
        return fail(path, "A2 kinds require group A2_CONTRACT");
    }
    if kind == "string_contains_nul" && !m.contains_key("json_pointer") {
        return fail(path, "string_contains_nul requires json_pointer");
    }
    if matches!(kind, "json_depth_exceeds" | "body_exceeds") && !m.contains_key("limit") {
        return fail(path, "this kind requires limit");
    }
    Ok(group)
}

fn amendment(v: &Value, path: &str) -> Result<(), IrError> {
    let m = obj(v, path)?;
    let keys = ["description", "rule", "rejected_examples", "signer", "sig"];
    props(m, path, &keys, &keys)?;
    str_len_in(req(m, "description", path)?, &format!("{path}.description"), 1, 500)?;
    str_len_in(req(m, "rule", path)?, &format!("{path}.rule"), 1, 500)?;
    let ex_path = format!("{path}.rejected_examples");
    let examples = arr(req(m, "rejected_examples", path)?, &ex_path)?;
    if examples.is_empty() || examples.len() > 16 {
        return fail(&ex_path, "1..16 examples required");
    }
    for (i, e) in examples.iter().enumerate() {
        str_len_in(e, &format!("{ex_path}[{i}]"), 0, 2048)?;
    }
    str_len_in(req(m, "signer", path)?, &format!("{path}.signer"), 1, usize::MAX)?;
    string(req(m, "sig", path)?, &format!("{path}.sig"))?;
    Ok(())
}

fn policy(v: &Value, path: &str) -> Result<&'static str, IrError> {
    let m = obj(v, path)?;
    let keys = ["overflow", "content_encoding", "signed_requests", "max_spans", "ttl_seconds"];
    props(m, path, &keys, &keys)?;
    let overflow = one_of(req(m, "overflow", path)?, &format!("{path}.overflow"), &["PASSTHROUGH", "REJECT_503"])?;
    one_of(req(m, "content_encoding", path)?, &format!("{path}.content_encoding"), &["PASSTHROUGH"])?;
    one_of(req(m, "signed_requests", path)?, &format!("{path}.signed_requests"), &["PASSTHROUGH"])?;
    int_in(req(m, "max_spans", path)?, &format!("{path}.max_spans"), 1, 64)?;
    int_in(req(m, "ttl_seconds", path)?, &format!("{path}.ttl_seconds"), 60, 86_400)?;
    Ok(if overflow == "PASSTHROUGH" { "PASSTHROUGH" } else { "REJECT_503" })
}

/// Validate a parsed IR value against the canonical schema.
pub fn validate(v: &Value) -> Result<(), IrError> {
    let root = obj(v, "$")?;
    props(root, "$", &ROOT_REQUIRED, &ROOT_ALLOWED)?;

    match req(root, "ir_version", "$")? {
        Value::String(s) if s == IR_VERSION => {}
        Value::String(_) => return Err(IrError::UnsupportedVersion),
        _ => return fail("$.ir_version", "expected a string"),
    }
    let graft_id = string(req(root, "graft_id", "$")?, "$.graft_id")?;
    if !graft_id_ok(graft_id) {
        return fail("$.graft_id", "does not match ^graft-[0-9]{8}-[0-9]{3}$");
    }
    route_scope(req(root, "route_scope", "$")?, "$.route_scope")?;

    let sha = string(req(root, "openapi_spec_sha256", "$")?, "$.openapi_spec_sha256")?;
    if sha.len() != 64 || !is_lower_hex(sha) {
        return fail("$.openapi_spec_sha256", "must be 64 lowercase hex characters");
    }
    if sha == EMPTY_SHA256_HEX {
        return fail("$.openapi_spec_sha256", "SHA-256 of the empty input is rejected");
    }

    let media = arr(req(root, "media_types", "$")?, "$.media_types")?;
    if media.is_empty() || media.len() > 4 {
        return fail("$.media_types", "1..4 media types required");
    }
    for (i, mt) in media.iter().enumerate() {
        let p = format!("$.media_types[{i}]");
        if !media_type_ok(string(mt, &p)?) {
            return fail(&p, "not a lowercase media type");
        }
        if media.iter().take(i).any(|prev| prev == mt) {
            return fail("$.media_types", "items must be unique");
        }
    }

    let action = one_of(req(root, "action", "$")?, "$.action", &["NORMALIZE", "BLOCK"])?;
    let n_transforms = transforms(req(root, "transforms", "$")?, "$.transforms")?;

    let trigger_group = match root.get("trigger") {
        Some(t) => Some(trigger(t, "$.trigger")?),
        None => None,
    };
    if let Some(a) = root.get("schema_amendment") {
        amendment(a, "$.schema_amendment")?;
    }
    let overflow = policy(req(root, "policy", "$")?, "$.policy")?;

    // root allOf (if/then)
    if action == "NORMALIZE" {
        if n_transforms == 0 {
            return fail("$.transforms", "NORMALIZE requires at least one transform");
        }
        if overflow != "PASSTHROUGH" {
            return fail("$.policy.overflow", "NORMALIZE requires overflow PASSTHROUGH");
        }
        if root.contains_key("trigger") || root.contains_key("schema_amendment") {
            return fail("$", "NORMALIZE must not carry trigger or schema_amendment");
        }
    } else {
        if trigger_group.is_none() {
            return fail("$.trigger", "BLOCK requires a trigger");
        }
        if n_transforms != 0 {
            return fail("$.transforms", "BLOCK requires transforms = []");
        }
        if trigger_group == Some("A2_CONTRACT") && !root.contains_key("schema_amendment") {
            return fail("$.schema_amendment", "A2 triggers require a schema_amendment");
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn base() -> Value {
        json!({
            "ir_version": "wiregraft.ir.v2",
            "graft_id": "graft-20261202-001",
            "route_scope": {"method": "POST", "path": "/api/v1/items"},
            "openapi_spec_sha256": "a".repeat(64),
            "media_types": ["application/json"],
            "action": "NORMALIZE",
            "transforms": [{"op": "int_from_lexical", "json_pointer": "/limit"}],
            "policy": {"overflow": "PASSTHROUGH", "content_encoding": "PASSTHROUGH",
                       "signed_requests": "PASSTHROUGH", "max_spans": 16, "ttl_seconds": 86400}
        })
    }

    #[test]
    fn accepts_the_design_example() {
        assert!(validate(&base()).is_ok());
    }

    #[test]
    fn rejects_version_and_unknown_fields() {
        let mut v = base();
        v["ir_version"] = json!("wiregraft.ir.v1");
        assert_eq!(validate(&v), Err(IrError::UnsupportedVersion));
        let mut v = base();
        v["extra"] = json!(1);
        assert!(validate(&v).is_err());
        let mut v = base();
        v["policy"]["extra"] = json!(1);
        assert!(validate(&v).is_err());
    }

    #[test]
    fn rejects_empty_input_hash() {
        let mut v = base();
        v["openapi_spec_sha256"] = json!(EMPTY_SHA256_HEX);
        assert!(validate(&v).is_err());
    }

    #[test]
    fn pointer_shapes() {
        assert!(pointer_tokens("/a").is_some());
        assert!(pointer_tokens("/a~0b/c~1d").is_some());
        assert!(pointer_tokens("").is_none());
        assert!(pointer_tokens("/").is_none());
        assert!(pointer_tokens("/a/").is_none());
        assert!(pointer_tokens("/a~2").is_none());
        assert!(pointer_tokens("/a~").is_none());
        assert!(pointer_tokens("/1/2/3/4/5/6/7/8").is_some());
        assert!(pointer_tokens("/1/2/3/4/5/6/7/8/9").is_none());
    }
}
