//! Plugin configuration per mode. The certificate binds `plugin_config_sha256.{OFF,OBSERVE,ENFORCE}`;
//! Layer 2 check 4 recomputes it here and the ECDS push sends exactly these bytes.
//!
//! `[VERIFY-BUILD]`: the field names must match what `wg-normalize` and `wg-block` parse in
//! `proxy_on_configure`, and the verifier must hash the same bytes when it certifies. Both are checked in a
//! GO-14 run; this crate was built without reading the interpreter sources.

use graft_ir::GraftIr;
use serde_json::{json, Value};

use crate::canon::{canonical, sha256_hex};
use crate::types::Mode;

pub const CONFIG_VERSION: u64 = 1;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PluginConfig {
    pub mode: Mode,
    pub bytes: Vec<u8>,
    pub sha256: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IntRule {
    pub json_pointer: String,
    pub min: i64,
    pub max: i64,
}

/// Integer range rules for every `int_from_lexical` pointer, from the route schema.
pub fn int_rules(ir: &GraftIr, schema: Option<&wg_verifier::schema::RouteSchema>) -> Vec<IntRule> {
    let Some(schema) = schema else { return Vec::new() };
    let v = graft_ir::ir_value(ir).unwrap_or(Value::Null);
    let mut out = Vec::new();
    for t in v.get("transforms").and_then(Value::as_array).map(Vec::as_slice).unwrap_or(&[]) {
        if t.get("op").and_then(Value::as_str) != Some("int_from_lexical") {
            continue;
        }
        let Some(p) = t.get("json_pointer").and_then(Value::as_str) else { continue };
        if let Some(r) = schema.int_rule(p) {
            out.push(IntRule { json_pointer: p.to_string(), min: r.min, max: r.max });
        }
    }
    out
}

/// The plugin configuration bytes for `mode`. Deterministic: canonical JSON of the semantic IR, the mode,
/// the self-expiry time (Layer 3) and the schema ranges.
pub fn plugin_config(ir: &GraftIr, schema: Option<&wg_verifier::schema::RouteSchema>, mode: Mode, expires_at_s: u64, max_body: usize) -> Result<PluginConfig, String> {
    let semantic = graft_ir::semantic_ir(ir).map_err(|e| e.to_string())?;
    let graft_id = graft_ir::ir_value(ir).ok().and_then(|v| v.get("graft_id").and_then(Value::as_str).map(str::to_string)).unwrap_or_default();
    let rules: Vec<Value> = int_rules(ir, schema).into_iter().map(|r| json!({"json_pointer": r.json_pointer, "min": r.min, "max": r.max})).collect();
    let v = json!({
        "wiregraft_plugin_config": CONFIG_VERSION,
        "graft_id": graft_id,
        "mode": mode.as_str(),
        "expires_at": expires_at_s,
        "max_body": max_body,
        "ir": semantic,
        "int_rules": rules,
    });
    let bytes = canonical(&v)?;
    Ok(PluginConfig { mode, sha256: sha256_hex(&bytes), bytes })
}

/// All three modes, in the order OFF, OBSERVE, ENFORCE.
pub fn all_modes(ir: &GraftIr, schema: Option<&wg_verifier::schema::RouteSchema>, expires_at_s: u64, max_body: usize) -> Result<[PluginConfig; 3], String> {
    Ok([
        plugin_config(ir, schema, Mode::Off, expires_at_s, max_body)?,
        plugin_config(ir, schema, Mode::Observe, expires_at_s, max_body)?,
        plugin_config(ir, schema, Mode::Enforce, expires_at_s, max_body)?,
    ])
}

/// What `wg-passthrough` is configured with when a slot is unloaded.
pub fn passthrough_config() -> PluginConfig {
    let bytes = canonical(&json!({"wiregraft_plugin_config": CONFIG_VERSION, "module": "wg-passthrough"})).unwrap_or_default();
    PluginConfig { mode: Mode::Off, sha256: sha256_hex(&bytes), bytes }
}
