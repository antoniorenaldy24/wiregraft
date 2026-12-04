//! Plugin configuration per mode. The certificate binds `plugin_config_sha256.{OFF,OBSERVE,ENFORCE}`;
//! Layer 2 check 4 recomputes it here and the ECDS push sends exactly these bytes.
//!
//! The JSON is what `wg-normalize` and `wg-block` parse in `proxy_on_configure`
//! (`crates/wg-normalize/src/config.rs`, `crates/wg-block/src/config.rs`); `tests/plugin_contract.rs` parses
//! every output with both parsers, so the two sides cannot drift apart:
//!
//! ```json
//! { "wiregraft_plugin_config": 2, "mode": "OFF|OBSERVE|ENFORCE", "expires_at_ns": 1796342400000000000,
//!   "ir": { "...": "the full IR, graft_id included" },
//!   "limits": { "max_body": 262144 },
//!   "fields": [ { "pointer": "/limit", "min": 1, "max": 100, "int64_exact": false } ],
//!   "approvers": { "<schema_amendment.signer>": "<Ed25519 public key, 64 lowercase hex>" } }
//! ```
//! `fields` is written for NORMALIZE grafts (the schema range of every `int_from_lexical` pointer; the IR does
//! not carry it). `approvers` is written for BLOCK grafts with a `schema_amendment` (A2): `wg-block`
//! re-derives the tier itself and needs the signer's public key to accept the amendment. It holds only that
//! signer, so the bytes do not change when unrelated approvers are added to the registry.
//! The verifier must hash the same bytes when it certifies [VERIFY-BUILD].

use graft_ir::{Action, GraftIr};
use serde_json::{json, Map, Value};
use wg_verifier::schema::RouteSchema;

use crate::canon::{canonical, sha256_hex};
use crate::policyfile::Approvers;
use crate::types::Mode;

/// Version 2: full IR, `expires_at_ns`, `fields`, `limits`, `approvers` (the interpreters' format).
pub const CONFIG_VERSION: u64 = 2;
/// The largest configuration either interpreter accepts (`MAX_CONFIG_BYTES` in both `config.rs`).
pub const MAX_PLUGIN_CONFIG_BYTES: usize = 65_536;
const NS_PER_S: u64 = 1_000_000_000;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PluginConfig {
    pub mode: Mode,
    pub bytes: Vec<u8>,
    pub sha256: String,
}

/// Everything besides the IR and the mode that goes into a plugin configuration.
#[derive(Debug, Clone, Copy)]
pub struct PluginContext<'a> {
    /// The route schema the IR was certified against (integer ranges for `fields`).
    pub schema: Option<&'a RouteSchema>,
    /// Keyed approvers: the signer of a BLOCK `schema_amendment` is looked up here.
    pub approvers: &'a Approvers,
    /// Self-expiry (Layer 3), from the certificate's `lifecycle.expires_at`.
    pub expires_at_s: u64,
    /// The profile's `MAX_BODY`.
    pub max_body: usize,
}

/// The range rule of one `int_from_lexical` pointer (`fields[]`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IntRule {
    pub json_pointer: String,
    pub min: i64,
    pub max: i64,
    pub int64_exact: bool,
}

/// Integer range rules for every `int_from_lexical` pointer, from the route schema.
pub fn int_rules(ir: &GraftIr, schema: Option<&RouteSchema>) -> Vec<IntRule> {
    let Some(schema) = schema else { return Vec::new() };
    let v = graft_ir::ir_value(ir).unwrap_or(Value::Null);
    let mut out = Vec::new();
    for t in v.get("transforms").and_then(Value::as_array).map(Vec::as_slice).unwrap_or(&[]) {
        if t.get("op").and_then(Value::as_str) != Some("int_from_lexical") {
            continue;
        }
        let Some(p) = t.get("json_pointer").and_then(Value::as_str) else { continue };
        if let Some(r) = schema.int_rule(p) {
            out.push(IntRule { json_pointer: p.to_string(), min: r.min, max: r.max, int64_exact: r.int64_exact });
        }
    }
    out
}

/// `expires_at_ns` for the interpreters' self-expiry check (`proxy_get_current_time_nanoseconds`).
pub fn expires_at_ns(expires_at_s: u64) -> Result<u64, String> {
    expires_at_s.checked_mul(NS_PER_S).ok_or_else(|| format!("expires_at {expires_at_s} s does not fit in u64 nanoseconds"))
}

/// The `approvers` object for a BLOCK graft with an amendment: its signer and that signer's public key.
fn amendment_approvers(ir: &GraftIr, approvers: &Approvers) -> Result<Option<Map<String, Value>>, String> {
    let Some(a) = ir.schema_amendment.as_ref() else { return Ok(None) };
    let signer = a.signer.as_str();
    let k = approvers
        .keyed
        .iter()
        .find(|k| k.approver_id == signer)
        .ok_or_else(|| format!("the schema_amendment signer {signer} is not a keyed approver"))?;
    let hex: String = k.public_key.to_bytes().iter().map(|b| format!("{b:02x}")).collect();
    let mut m = Map::new();
    m.insert(signer.to_string(), Value::String(hex));
    Ok(Some(m))
}

/// The plugin configuration bytes for `mode`: canonical JSON, so the hash is deterministic.
pub fn plugin_config(ir: &GraftIr, ctx: &PluginContext<'_>, mode: Mode) -> Result<PluginConfig, String> {
    let full_ir = graft_ir::ir_value(ir).map_err(|e| e.to_string())?;
    let mut v = json!({
        "wiregraft_plugin_config": CONFIG_VERSION,
        "mode": mode.as_str(),
        "expires_at_ns": expires_at_ns(ctx.expires_at_s)?,
        "ir": full_ir,
        "limits": {"max_body": ctx.max_body},
    });
    let extra: Option<(&str, Value)> = match ir.action {
        Action::Normalize => {
            let fields: Vec<Value> = int_rules(ir, ctx.schema)
                .into_iter()
                .map(|r| json!({"pointer": r.json_pointer, "min": r.min, "max": r.max, "int64_exact": r.int64_exact}))
                .collect();
            Some(("fields", Value::Array(fields)))
        }
        Action::Block => amendment_approvers(ir, ctx.approvers)?.map(|m| ("approvers", Value::Object(m))),
    };
    if let (Some((k, x)), Value::Object(m)) = (extra, &mut v) {
        m.insert(k.to_string(), x);
    }
    let bytes = canonical(&v)?;
    if bytes.len() > MAX_PLUGIN_CONFIG_BYTES {
        return Err(format!("plugin configuration of {} bytes is over the interpreters' {MAX_PLUGIN_CONFIG_BYTES}-byte limit", bytes.len()));
    }
    Ok(PluginConfig { mode, sha256: sha256_hex(&bytes), bytes })
}

/// All three modes, in the order OFF, OBSERVE, ENFORCE.
pub fn all_modes(ir: &GraftIr, ctx: &PluginContext<'_>) -> Result<[PluginConfig; 3], String> {
    Ok([plugin_config(ir, ctx, Mode::Off)?, plugin_config(ir, ctx, Mode::Observe)?, plugin_config(ir, ctx, Mode::Enforce)?])
}

/// What `wg-passthrough` is configured with when a slot is unloaded (it reads no configuration).
pub fn passthrough_config() -> PluginConfig {
    let bytes = canonical(&json!({"wiregraft_plugin_config": CONFIG_VERSION, "module": "wg-passthrough"})).unwrap_or_default();
    PluginConfig { mode: Mode::Off, sha256: sha256_hex(&bytes), bytes }
}
