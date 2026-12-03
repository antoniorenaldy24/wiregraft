//! Request intake (REQ-V-03, design §4.2 steps 1 to 4): validate the IR, recompute `tier()`, select
//! the interpreter certificate and check it is valid and not revoked.
//!
//! `semantic_ir` travels as a JSON string holding the JCS text. Duplicate keys and canonical form can
//! only be judged on the raw text, so the verifier parses that text itself and requires it to be its own
//! RFC 8785 serialization. `requested_by` is not a request field: it arrives out of band from `wg-api`
//! (`ApiIdentity`), and a request that carries one is refused.

use graft_ir::{
    from_value, parse_strict, reject_empty_digest, semantic_ir_sha256, sha256_hex, to_jcs, tier, Ed25519Registry, GraftIr,
    Tier, TierContext,
};
use serde::Deserialize;
use serde_json::Value;

use crate::error::VerifyError;
use crate::interp::{is_hex64, InterpreterRegistry, Selected};
use crate::policy::Revocations;
use crate::schema::RouteSchema;

/// Largest request the verifier reads from the controller.
pub const MAX_REQUEST_BYTES: usize = 64 * 1024;

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawScope {
    method: String,
    path: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawRequest {
    graft_id: String,
    semantic_ir: String,
    route_scope: RawScope,
    openapi_spec_sha256: String,
    envoy_effective_config_sha256: String,
    /// The tier the controller believes; compared with the recomputed one (I-5).
    #[serde(default)]
    tier: Option<String>,
}

/// The authenticated identity `wg-api` derived from the D1 token. Never read from the request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApiIdentity {
    requested_by: String,
}

impl ApiIdentity {
    pub fn from_api(requested_by: &str) -> Result<ApiIdentity, VerifyError> {
        if requested_by.is_empty() || requested_by.len() > 128 || requested_by.chars().any(char::is_control) {
            return Err(VerifyError::BadRequest("requested_by from wg-api is empty, too long or has control characters".into()));
        }
        Ok(ApiIdentity { requested_by: requested_by.to_string() })
    }

    pub fn requested_by(&self) -> &str {
        &self.requested_by
    }
}

/// Everything intake consults besides the request.
pub struct IntakeEnv<'a> {
    /// The OpenAPI document whose SHA-256 the request names.
    pub spec: &'a [u8],
    /// Keyed approvers, for A2 amendment signatures.
    pub approvers: &'a Ed25519Registry,
    pub interpreters: &'a InterpreterRegistry,
    pub revocations: &'a Revocations,
    /// Optional pin on the module hash the controller is about to push.
    pub pinned_module_sha256: Option<&'a str>,
}

/// A request that passed intake.
#[derive(Debug, Clone)]
pub struct Admitted {
    pub graft_id: String,
    pub ir: GraftIr,
    pub tier: Tier,
    pub semantic_ir_sha256: String,
    pub requested_by: String,
    pub schema: RouteSchema,
    pub interpreter: Selected,
    pub openapi_spec_sha256: String,
    pub envoy_effective_config_sha256: String,
}

fn module_for(tier: Tier) -> Option<&'static str> {
    match tier {
        Tier::Normalize => Some("wg-normalize"),
        Tier::Block => Some("wg-block"),
        Tier::Refuse => None,
    }
}

pub fn admit(raw: &[u8], identity: &ApiIdentity, env: &IntakeEnv<'_>) -> Result<Admitted, VerifyError> {
    if raw.len() > MAX_REQUEST_BYTES {
        return Err(VerifyError::BadRequest("request too large".into()));
    }
    let req: RawRequest = serde_json::from_slice(raw).map_err(|e| VerifyError::BadRequest(e.to_string()))?;

    // Digests first: a producer that lost its payload hashes the empty input (REQ-IR-02.4).
    for (name, h) in [("openapi_spec_sha256", &req.openapi_spec_sha256), ("envoy_effective_config_sha256", &req.envoy_effective_config_sha256)] {
        reject_empty_digest(h).map_err(|_| VerifyError::BadDigest("empty-input digest"))?;
        if !is_hex64(h) {
            return Err(VerifyError::BadRequest(format!("{name} is not lowercase hex SHA-256")));
        }
    }

    // Schema, `deny_unknown_fields`, duplicate keys, size and depth limits (REQ-IR-01).
    let text = req.semantic_ir.as_bytes();
    let mut value = parse_strict(text).map_err(|e| VerifyError::IrInvalid(format!("{}: {e}", e.code())))?;
    // RFC 8785 canonical form: the text must be its own canonical serialization.
    let canon = to_jcs(&value).map_err(|e| VerifyError::IrInvalid(e.to_string()))?;
    if canon != text {
        return Err(VerifyError::IrNotCanonical);
    }
    match &mut value {
        Value::Object(m) => {
            if m.contains_key("graft_id") {
                return Err(VerifyError::IrInvalid("semantic_ir must not contain graft_id (REQ-IR-02)".into()));
            }
            m.insert("graft_id".into(), Value::String(req.graft_id.clone()));
        }
        _ => return Err(VerifyError::IrInvalid("semantic_ir is not an object".into())),
    }
    let ir = from_value(&value).map_err(|e| VerifyError::IrInvalid(format!("{}: {e}", e.code())))?;
    let sha = semantic_ir_sha256(&ir).map_err(|e| VerifyError::IrInvalid(e.to_string()))?;
    if sha256_hex(text).ok().as_deref() != Some(sha.as_str()) {
        return Err(VerifyError::IrNotCanonical);
    }

    // The request's own scope and spec hash must agree with the IR.
    let v = graft_ir::ir_value(&ir).map_err(|e| VerifyError::IrInvalid(e.to_string()))?;
    let scope = |p: &str| v.pointer(p).and_then(Value::as_str).unwrap_or("").to_string();
    if scope("/route_scope/method") != req.route_scope.method || scope("/route_scope/path") != req.route_scope.path {
        return Err(VerifyError::ScopeMismatch("request route_scope differs from the IR"));
    }
    if scope("/openapi_spec_sha256") != req.openapi_spec_sha256 {
        return Err(VerifyError::ScopeMismatch("request openapi_spec_sha256 differs from the IR"));
    }
    if sha256_hex(env.spec).ok().as_deref() != Some(req.openapi_spec_sha256.as_str()) {
        return Err(VerifyError::ScopeMismatch("the OpenAPI spec bytes do not hash to openapi_spec_sha256"));
    }

    // Route schema (refuses unsupported keywords, REQ-V-01), then media types.
    let schema = RouteSchema::from_spec(env.spec, &req.route_scope.method, &req.route_scope.path)?;
    let ir_media: Vec<String> = v.get("media_types").and_then(Value::as_array).map(|a| a.iter().filter_map(|m| m.as_str().map(str::to_string)).collect()).unwrap_or_default();
    if !ir_media.iter().all(|m| schema.media_types.contains(m)) {
        return Err(VerifyError::ScopeMismatch("the IR names a media type the spec does not declare for this route"));
    }

    // I-5: the verifier derives the tier itself; a claimed tier is only compared.
    let computed = tier(&ir, &TierContext { schema: &schema, amendments: env.approvers });
    let module = module_for(computed).ok_or(VerifyError::TierRefused)?;
    if let Some(claimed) = &req.tier {
        if claimed != computed.as_str() {
            return Err(VerifyError::TierMismatch { claimed: claimed.clone(), computed });
        }
    }

    // Interpreter certificate: valid DSSE from the verifier key, not revoked.
    let interpreter = env.interpreters.select(module, env.pinned_module_sha256, env.revocations)?.clone();

    Ok(Admitted {
        graft_id: req.graft_id,
        ir,
        tier: computed,
        semantic_ir_sha256: sha,
        requested_by: identity.requested_by().to_string(),
        schema,
        interpreter,
        openapi_spec_sha256: req.openapi_spec_sha256,
        envoy_effective_config_sha256: req.envoy_effective_config_sha256,
    })
}
