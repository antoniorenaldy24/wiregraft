//! The five `wiregraft` tools (design §10.6, REQ-K-02). There is no tool for ENFORCE, approval,
//! signing or revocation, and the backend refuses any other `wg-api` path.

use graft_ir::Tier;
use serde_json::{json, Map, Value};
use wg_gate::local::read_ir_file;
use wg_gate::{classify, Classified, Layout};

use crate::backend::{ApiReply, Backend, PATH_ACTIVATE_OBSERVE, PATH_IR_SUGGEST, PATH_STATUS, PATH_TIER, PATH_VERIFY};

pub const IR_SUGGEST: &str = "ir_suggest";
pub const IR_VALIDATE: &str = "ir_validate";
pub const GRAFT_VERIFY: &str = "graft_verify";
pub const GRAFT_ACTIVATE_OBSERVE: &str = "graft_activate_observe";
pub const GRAFT_STATUS: &str = "graft_status";

/// Exactly these tools (REQ-K-02.1).
pub const TOOL_NAMES: [&str; 5] = [IR_SUGGEST, IR_VALIDATE, GRAFT_VERIFY, GRAFT_ACTIVATE_OBSERVE, GRAFT_STATUS];

pub const GRAFT_ID_PATTERN: &str = "^graft-[0-9]{8}-[0-9]{3}$";

/// A protocol-level failure of `tools/call` (JSON-RPC `-32602`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InvalidParams(pub String);

/// The result of one tool call.
#[derive(Debug, Clone, PartialEq)]
pub struct ToolOutcome {
    pub is_error: bool,
    pub value: Value,
}

impl ToolOutcome {
    fn ok(value: Value) -> ToolOutcome {
        ToolOutcome { is_error: false, value }
    }

    fn err(code: &str, detail: impl Into<String>, extra: Value) -> ToolOutcome {
        let mut v = json!({"error": code, "detail": detail.into()});
        if let (Some(m), Value::Object(x)) = (v.as_object_mut(), extra) {
            m.extend(x);
        }
        ToolOutcome { is_error: true, value: v }
    }

    /// MCP `CallToolResult`: the JSON as text (for older clients) and as `structuredContent`.
    pub fn to_result(&self) -> Value {
        let text = serde_json::to_string_pretty(&self.value).unwrap_or_default();
        json!({"content": [{"type": "text", "text": text}], "structuredContent": self.value, "isError": self.is_error})
    }
}

pub struct Ctx<'a> {
    pub backend: &'a mut dyn Backend,
    /// The ops layout; `None` when no ops root was found (tools that read files then fail).
    pub layout: Option<&'a Layout>,
    pub layout_error: Option<&'a str>,
}

fn path_prop() -> Value {
    json!({"type": "string", "description": "Workspace-relative (or absolute) path of an IR JSON file under ops/grafts/ir/ or ops/.kiro/specs/grafts/."})
}

fn graft_id_prop() -> Value {
    json!({"type": "string", "pattern": GRAFT_ID_PATTERN, "description": "Graft id as returned by graft_verify."})
}

/// `tools/list`.
pub fn definitions() -> Value {
    json!([
        {
            "name": IR_SUGGEST,
            "title": "Suggest a graft IR",
            "description": "Candidate graft IR for the latest incident, built by wg-controller from typed features only, with the tier computed by tier() (never by a model). Write the returned `ir` unchanged to `suggested_ir_path` before using the other tools.",
            "inputSchema": {"type": "object", "properties": {"route_id": {"type": "string", "pattern": "^[A-Za-z0-9_-]{1,64}$", "description": "Limit to one route (optional)."}}, "additionalProperties": false},
            "annotations": {"readOnlyHint": true, "destructiveHint": false, "idempotentHint": false, "openWorldHint": false}
        },
        {
            "name": IR_VALIDATE,
            "title": "Validate an IR",
            "description": "Schema check and tier() of an IR (file or inline), run locally with the same graft-ir crate the gate and the controller use. Give exactly one of `ir_path` or `ir`.",
            "inputSchema": {"type": "object", "properties": {"ir_path": path_prop(), "ir": {"type": "object", "description": "The IR as a JSON object."}}, "additionalProperties": false},
            "annotations": {"readOnlyHint": true, "destructiveHint": false, "idempotentHint": true, "openWorldHint": false}
        },
        {
            "name": GRAFT_VERIFY,
            "title": "Request certification",
            "description": "Ask wg-controller for a verifier certificate for an IR (file or inline). Returns the graft id and certificate hash, or the verifier's finding. Give exactly one of `ir_path` or `ir`.",
            "inputSchema": {"type": "object", "properties": {"ir_path": path_prop(), "ir": {"type": "object", "description": "The IR as a JSON object."}}, "additionalProperties": false},
            "annotations": {"readOnlyHint": false, "destructiveHint": false, "idempotentHint": true, "openWorldHint": false}
        },
        {
            "name": GRAFT_ACTIVATE_OBSERVE,
            "title": "Request a dry run (observe only)",
            "description": "Request A1: load a certified graft in OBSERVE mode (it never changes traffic). Refused locally for a REFUSE tier, and when the IR file does not match the registered graft. Never enforces; enforcement needs a human approval outside this workspace.",
            "inputSchema": {"type": "object", "properties": {"ir_path": path_prop(), "graft_id": graft_id_prop(), "expected_tier": {"type": "string", "enum": ["NORMALIZE", "BLOCK"], "description": "The tier you expect; a mismatch is refused."}}, "required": ["ir_path"], "additionalProperties": false},
            "annotations": {"readOnlyHint": false, "destructiveHint": false, "idempotentHint": false, "openWorldHint": false}
        },
        {
            "name": GRAFT_STATUS,
            "title": "Graft status",
            "description": "State, mode, tier, dry-run counts and the ledger tail of one graft.",
            "inputSchema": {"type": "object", "properties": {"graft_id": graft_id_prop()}, "required": ["graft_id"], "additionalProperties": false},
            "annotations": {"readOnlyHint": true, "destructiveHint": false, "idempotentHint": true, "openWorldHint": false}
        }
    ])
}

fn object<'v>(args: &'v Value, allowed: &[&str]) -> Result<&'v Map<String, Value>, InvalidParams> {
    let m = args.as_object().ok_or_else(|| InvalidParams("arguments must be an object".into()))?;
    if let Some(k) = m.keys().find(|k| !allowed.contains(&k.as_str())) {
        return Err(InvalidParams(format!("unknown argument {k:?}")));
    }
    Ok(m)
}

fn opt_str<'v>(m: &'v Map<String, Value>, k: &str) -> Result<Option<&'v str>, InvalidParams> {
    match m.get(k) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s)) => Ok(Some(s.as_str())),
        Some(_) => Err(InvalidParams(format!("{k} must be a string"))),
    }
}

pub fn valid_graft_id(s: &str) -> bool {
    let b = s.as_bytes();
    b.len() == 18 && s.starts_with("graft-") && b.get(14) == Some(&b'-') && b.iter().enumerate().all(|(i, c)| i < 6 || i == 14 || c.is_ascii_digit())
}

fn graft_id_arg(m: &Map<String, Value>, required: bool) -> Result<Option<String>, InvalidParams> {
    match opt_str(m, "graft_id")? {
        Some(g) if valid_graft_id(g) => Ok(Some(g.to_string())),
        Some(_) => Err(InvalidParams(format!("graft_id must match {GRAFT_ID_PATTERN}"))),
        None if required => Err(InvalidParams("graft_id is required".into())),
        None => Ok(None),
    }
}

fn api_error(r: &ApiReply) -> ToolOutcome {
    let code = r.body.get("error").and_then(Value::as_str).unwrap_or("WG_API_ERROR").to_string();
    let detail = r.body.get("detail").and_then(Value::as_str).unwrap_or("").to_string();
    ToolOutcome::err(&code, detail, json!({"http_status": r.status, "wg_api": r.body}))
}

fn call_api(ctx: &mut Ctx<'_>, path: &str, body: &Value) -> Result<ApiReply, ToolOutcome> {
    ctx.backend.post(path, body).map_err(|e| ToolOutcome::err("WG_API_UNREACHABLE", e, json!({})))
}

/// The IR bytes from `ir_path` (confined like the hook gate) or from an inline `ir` object.
fn ir_bytes(ctx: &Ctx<'_>, m: &Map<String, Value>) -> Result<Result<Vec<u8>, ToolOutcome>, InvalidParams> {
    let path = opt_str(m, "ir_path")?;
    let inline = match m.get("ir") {
        None | Some(Value::Null) => None,
        Some(v @ Value::Object(_)) => Some(v),
        Some(_) => return Err(InvalidParams("ir must be a JSON object".into())),
    };
    match (path, inline) {
        (Some(_), Some(_)) | (None, None) => Err(InvalidParams("give exactly one of ir_path or ir".into())),
        (None, Some(v)) => Ok(serde_json::to_vec(v).map_err(|e| ToolOutcome::err("BAD_IR", e.to_string(), json!({})))),
        (Some(p), None) => Ok(read_path(ctx, p)),
    }
}

fn read_path(ctx: &Ctx<'_>, p: &str) -> Result<Vec<u8>, ToolOutcome> {
    let Some(layout) = ctx.layout else {
        return Err(ToolOutcome::err("NO_OPS_ROOT", ctx.layout_error.unwrap_or("no ops root; start wg-mcp with --ops-root"), json!({})));
    };
    let file = layout.confine(p).map_err(|b| ToolOutcome::err(b.code, b.detail, json!({})))?;
    read_ir_file(file.path()).map_err(|b| ToolOutcome::err(b.code, b.detail, json!({})))
}

fn local(ctx: &Ctx<'_>, bytes: &[u8]) -> Classified {
    match ctx.layout {
        Some(l) => classify(bytes, l),
        None => {
            // No ops root: no local specs and no keyed approvers (REFUSE wherever those are needed).
            let none = std::path::Path::new("");
            wg_gate::local::classify_with(bytes, none, none)
        }
    }
}

fn ir_suggest(ctx: &mut Ctx<'_>, args: &Value) -> Result<ToolOutcome, InvalidParams> {
    let m = object(args, &["route_id"])?;
    let mut body = json!({});
    if let Some(r) = opt_str(m, "route_id")? {
        if r.is_empty() || r.len() > 64 || !r.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-') {
            return Err(InvalidParams("route_id must match ^[A-Za-z0-9_-]{1,64}$".into()));
        }
        body["route_id"] = json!(r);
    }
    let r = match call_api(ctx, PATH_IR_SUGGEST, &body) {
        Ok(r) => r,
        Err(o) => return Ok(o),
    };
    if r.status != 200 {
        return Ok(api_error(&r));
    }
    let mut v = r.body.clone();
    if let Some(gid) = v.pointer("/ir/graft_id").and_then(Value::as_str).filter(|g| valid_graft_id(g)) {
        let path = format!("grafts/ir/{gid}.json");
        v["suggested_ir_path"] = json!(path);
    }
    if let Some(ir) = r.body.get("ir") {
        let c = local(ctx, &serde_json::to_vec(ir).unwrap_or_default());
        v["local_tier"] = json!(c.tier.as_str());
    }
    v["note"] = json!("The tier is computed by tier(), a pure function; report it verbatim. Never activate a REFUSE IR.");
    Ok(ToolOutcome::ok(v))
}

fn ir_validate(ctx: &mut Ctx<'_>, args: &Value) -> Result<ToolOutcome, InvalidParams> {
    let m = object(args, &["ir_path", "ir"])?;
    let bytes = match ir_bytes(ctx, m)? {
        Ok(b) => b,
        Err(o) => return Ok(o),
    };
    let c = local(ctx, &bytes);
    let mut v = c.to_json();
    v["valid"] = json!(c.load_error.is_none());
    // Without a local route schema, ask the stateless /tier of wg-api (public data) for comparison.
    // The activation gate still uses the local answer.
    if c.load_error.is_none() && matches!(c.schema, wg_gate::SchemaSource::Missing(_)) {
        let ir: Value = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
        v["wg_api_tier"] = match ctx.backend.post(PATH_TIER, &ir) {
            Ok(r) if r.status == 200 => r.body,
            Ok(r) => json!({"http_status": r.status, "body": r.body}),
            Err(e) => json!({"unavailable": e}),
        };
        v["note"] = json!("The activation gate uses the local tier. Put the OpenAPI document (JSON) the IR names under ops/openapi/ to get a local schema.");
    }
    Ok(ToolOutcome::ok(v))
}

fn graft_verify(ctx: &mut Ctx<'_>, args: &Value) -> Result<ToolOutcome, InvalidParams> {
    let m = object(args, &["ir_path", "ir"])?;
    let bytes = match ir_bytes(ctx, m)? {
        Ok(b) => b,
        Err(o) => return Ok(o),
    };
    let ir = match graft_ir::load(&bytes) {
        Ok(ir) => ir,
        Err(e) => return Ok(ToolOutcome::err(e.code(), e.to_string(), json!({"tier": "REFUSE"}))),
    };
    let value = match graft_ir::ir_value(&ir) {
        Ok(v) => v,
        Err(e) => return Ok(ToolOutcome::err(e.code(), e.to_string(), json!({}))),
    };
    let r = match call_api(ctx, PATH_VERIFY, &json!({"ir": value})) {
        Ok(r) => r,
        Err(o) => return Ok(o),
    };
    if r.status != 200 {
        return Ok(api_error(&r));
    }
    let mut v = r.body.clone();
    v["note"] = json!("Label Recorded: a cached catalog certificate. Label Live: certified now.");
    Ok(ToolOutcome::ok(v))
}

fn graft_activate_observe(ctx: &mut Ctx<'_>, args: &Value) -> Result<ToolOutcome, InvalidParams> {
    let m = object(args, &["ir_path", "graft_id", "expected_tier"])?;
    let path = opt_str(m, "ir_path")?.ok_or_else(|| InvalidParams("ir_path is required".into()))?;
    let expected = match opt_str(m, "expected_tier")? {
        None => None,
        Some(t @ ("NORMALIZE" | "BLOCK")) => Some(t),
        Some(_) => return Err(InvalidParams("expected_tier must be NORMALIZE or BLOCK".into())),
    };
    let wanted_gid = graft_id_arg(m, false)?;
    let bytes = match read_path(ctx, path) {
        Ok(b) => b,
        Err(o) => return Ok(o),
    };
    let c = local(ctx, &bytes);
    if c.tier == Tier::Refuse {
        return Ok(ToolOutcome::err("TIER_C_NOT_ACTIVATABLE", format!("tier() = REFUSE: {}", c.reason.clone().unwrap_or_default()), json!({"tier": "REFUSE", "next": "Explain why (this change alters business meaning or is not in the catalog) and draft an upstream issue or PR."})));
    }
    if let Some(e) = expected {
        if e != c.tier.as_str() {
            return Ok(ToolOutcome::err("TIER_MISMATCH", format!("expected_tier {e} but tier() = {}", c.tier.as_str()), json!({"tier": c.tier.as_str()})));
        }
    }
    let Some(gid) = wanted_gid.or_else(|| c.graft_id.clone()) else {
        return Ok(ToolOutcome::err("NO_GRAFT_ID", "the IR has no graft_id and none was given", json!({})));
    };
    let status = match call_api(ctx, PATH_STATUS, &json!({"graft_id": gid})) {
        Ok(r) => r,
        Err(o) => return Ok(o),
    };
    if status.status != 200 {
        let mut o = api_error(&status);
        o.value["next"] = json!("Certify the IR first with graft_verify and use the graft_id it returns.");
        return Ok(o);
    }
    let registered = status.body.get("semantic_ir_sha256").and_then(Value::as_str);
    if registered.is_none() || registered != c.semantic_ir_sha256.as_deref() {
        return Ok(ToolOutcome::err(
            "IR_MISMATCH",
            format!("{gid} was certified for another IR than {path}"),
            json!({"local_semantic_ir_sha256": c.semantic_ir_sha256, "registered_semantic_ir_sha256": registered}),
        ));
    }
    if status.body.get("tier").and_then(Value::as_str) != Some(c.tier.as_str()) {
        return Ok(ToolOutcome::err("TIER_MISMATCH", format!("the certificate says {} but tier() = {}", status.body.get("tier").and_then(Value::as_str).unwrap_or("?"), c.tier.as_str()), json!({})));
    }
    let r = match call_api(ctx, PATH_ACTIVATE_OBSERVE, &json!({"graft_id": gid})) {
        Ok(r) => r,
        Err(o) => return Ok(o),
    };
    if !(200..300).contains(&r.status) {
        return Ok(api_error(&r));
    }
    Ok(ToolOutcome::ok(json!({
        "graft_id": gid,
        "requested": "OBSERVE",
        "tier": c.tier.as_str(),
        "wg_api": r.body,
        "note": "Observe only: the dry run never changes traffic. It shows no harm, not efficacy. Enforcement needs a human approval in the Operating Room or the Crew app.",
    })))
}

fn graft_status(ctx: &mut Ctx<'_>, args: &Value) -> Result<ToolOutcome, InvalidParams> {
    let m = object(args, &["graft_id"])?;
    let gid = graft_id_arg(m, true)?.unwrap_or_default();
    let r = match call_api(ctx, PATH_STATUS, &json!({"graft_id": gid})) {
        Ok(r) => r,
        Err(o) => return Ok(o),
    };
    if r.status != 200 {
        return Ok(api_error(&r));
    }
    Ok(ToolOutcome::ok(r.body))
}

/// `tools/call`. `Err` is an unknown tool or arguments that do not fit the input schema.
pub fn call(name: &str, args: &Value, ctx: &mut Ctx<'_>) -> Result<ToolOutcome, InvalidParams> {
    let args = if args.is_null() { &Value::Object(Map::new()) } else { args };
    match name {
        IR_SUGGEST => ir_suggest(ctx, args),
        IR_VALIDATE => ir_validate(ctx, args),
        GRAFT_VERIFY => graft_verify(ctx, args),
        GRAFT_ACTIVATE_OBSERVE => graft_activate_observe(ctx, args),
        GRAFT_STATUS => graft_status(ctx, args),
        other => Err(InvalidParams(format!("unknown tool {other:?}"))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exactly_five_tools_and_none_that_enforce_approve_sign_or_revoke() {
        let defs = definitions();
        let names: Vec<&str> = defs.as_array().unwrap().iter().map(|d| d["name"].as_str().unwrap()).collect();
        assert_eq!(names, TOOL_NAMES.to_vec());
        for d in defs.as_array().unwrap() {
            let n = d["name"].as_str().unwrap();
            for bad in ["enforce", "approve", "sign", "revoke"] {
                assert!(!n.contains(bad), "{n}");
            }
            assert_eq!(d["inputSchema"]["type"], "object");
            assert_eq!(d["inputSchema"]["additionalProperties"], false);
        }
    }

    #[test]
    fn graft_ids() {
        assert!(valid_graft_id("graft-20261203-001"));
        for bad in ["graft-2026120-001", "graft-20261203-01", "graft-20261203_001", "Graft-20261203-001", "graft-2026120a-001", "graft-20261203-0011"] {
            assert!(!valid_graft_id(bad), "{bad}");
        }
    }
}
