//! Layer 2 (design §8.2, REQ-T-01, task 2): checks 1–11 in order; the first failure is returned with its
//! listed status and code. Layer 2 is the authoritative gate; Layer 1 (the Kiro hook) is advisory.

use std::collections::{BTreeMap, BTreeSet};

use graft_ir::{tier, GraftIr, Tier, TierContext};
use serde_json::Value;
use wg_verifier::dsse::Envelope;

use crate::approval::{is_sandbox_audience, room_number, Approval, ApproverClass, NonceStore};
use crate::certs::{verify_graft_cert, verify_interpreter_cert, InterpreterFault, InterpreterThresholds, VerifiedCert, VerifiedInterpreter, VerifierAllowlist};
use crate::ecds::WasmModule;
use crate::error::{gate as g, Reject};
use crate::plugin::{plugin_config, PluginConfig, PluginContext};
use crate::policyfile::{audience_matches, Approvers, Revocations};
use crate::profile::{Profile, ProfileName};
use crate::promotion::SignedRecord;
use crate::types::{Identity, IdentityKind, Mode, RouteEntry, AUTO_DEMO_APPROVER_ID};

/// An active sandbox room: its session and pairing code.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RoomState {
    pub room_session: String,
    pub pairing_code: String,
    pub audience: String,
    pub last_activity_ms: u64,
}

/// Allowed clock skew for approval timestamps in the future.
pub const MAX_FUTURE_SKEW_S: u64 = 60;

pub struct GateRequest<'a> {
    pub mode: Mode,
    pub cert: &'a Envelope,
    /// The IR to activate (with `graft_id`).
    pub ir: &'a GraftIr,
    pub approval: &'a Approval,
    /// Identity of the approver as `wg-api` or the controller established it.
    pub approver: &'a Identity,
    /// Identity that requested the graft (server-set).
    pub requester: &'a Identity,
    /// The controller's own promotion record for this certificate, if one was signed.
    pub promotion: Option<&'a SignedRecord>,
    /// The sandbox room the graft belongs to, if any.
    pub graft_room: Option<&'a str>,
}

pub struct GateEnv<'a> {
    pub now_s: u64,
    pub profile: &'a Profile,
    pub audience: &'a str,
    pub allow: &'a VerifierAllowlist,
    pub revocations: &'a Revocations,
    pub approvers: &'a Approvers,
    pub routes: &'a [RouteEntry],
    /// slot id → graft currently holding it (loaded in any mode or activating).
    pub slots: &'a BTreeMap<String, String>,
    pub nonces: &'a NonceStore,
    /// Certificate SHA-256s of the pre-certified sandbox catalog.
    pub catalog: &'a BTreeSet<String>,
    pub rooms: &'a BTreeMap<String, RoomState>,
    pub interpreter_certs: &'a [Envelope],
    pub modules: &'a [WasmModule],
    pub thresholds: &'a InterpreterThresholds,
    /// `/runtime` and `/config_dump` as read from the live Envoy just now.
    pub runtime: &'a Result<Value, String>,
    pub config_dump: &'a Result<Value, String>,
}

/// Everything a passed gate hands to the push.
#[derive(Debug, Clone)]
pub struct GatePass {
    pub cert: VerifiedCert,
    pub interpreter: VerifiedInterpreter,
    pub route: RouteEntry,
    pub plugin: PluginConfig,
    pub module: WasmModule,
    pub tier: Tier,
}

fn module_for(t: Tier) -> &'static str {
    match t {
        Tier::Normalize => "wg-normalize",
        Tier::Block => "wg-block",
        Tier::Refuse => "",
    }
}

/// Check 3 on its own: only NORMALIZE and BLOCK are activatable.
pub fn check_activatable(t: Tier) -> Result<(), Reject> {
    match t {
        Tier::Normalize | Tier::Block => Ok(()),
        Tier::Refuse => Err(g::tier_c("tier REFUSE (Class C) is never activatable; draft an upstream fix instead")),
    }
}

/// The amendment registry without revoked approvers.
pub fn amendment_registry(approvers: &Approvers, revoked: &Revocations) -> graft_ir::Ed25519Registry {
    let mut a = approvers.clone();
    a.keyed.retain(|k| !revoked.approvers.contains(&k.approver_id) && !revoked.key_ids.contains(&k.keyid));
    a.amendment_registry()
}

/// Is a `sandbox_demo` approval aimed at a target inside the demo scope? Only then is the pairing code
/// looked up at check 6; anything else is refused by check 11 with `DEMO_APPROVAL_OUT_OF_SCOPE`.
fn sandbox_in_scope(env: &GateEnv<'_>) -> bool {
    env.profile.name == ProfileName::Demo && is_sandbox_audience(env.audience)
}

pub fn run(req: &GateRequest<'_>, env: &GateEnv<'_>) -> Result<GatePass, Reject> {
    // 1. Certificate.
    let cert = verify_graft_cert(req.cert, env.allow, env.revocations, env.now_s).map_err(g::cert_invalid)?;
    if cert.audience != env.audience {
        return Err(g::cert_invalid(format!("the certificate is for audience {}, this controller drives {}", cert.audience, env.audience)));
    }

    // 2. tier() re-derived from the IR, with the route schema and the keyed approvers.
    let irv = graft_ir::ir_value(req.ir).map_err(|e| g::tier_mismatch(e.to_string()))?;
    let s = |p: &str| irv.pointer(p).and_then(Value::as_str).unwrap_or("").to_string();
    let (method, path) = (s("/route_scope/method"), s("/route_scope/path"));
    let route = env.routes.iter().find(|r| r.matches(&method, &path));
    let amendments = amendment_registry(env.approvers, env.revocations);
    let derived = match route {
        Some(r) => tier(req.ir, &TierContext { schema: &r.schema, amendments: &amendments }),
        None => tier(req.ir, &TierContext { schema: &graft_ir::NoSchema, amendments: &amendments }),
    };
    if derived != cert.tier {
        return Err(g::tier_mismatch(format!("tier() re-derived {}, the certificate says {}", derived.as_str(), cert.tier.as_str())));
    }

    // 3. Only NORMALIZE and BLOCK.
    check_activatable(derived)?;

    // 4. The plugin configuration for the requested mode is exactly what the certificate covers.
    let sem = graft_ir::semantic_ir_sha256(req.ir).map_err(|e| g::config_mismatch(e.to_string()))?;
    if sem != cert.semantic_ir_sha256 || s("/graft_id") != cert.graft_id {
        return Err(g::config_mismatch("the certificate covers a different IR"));
    }
    let ctx = PluginContext { schema: route.map(|r| &r.schema), approvers: env.approvers, expires_at_s: cert.expires_at_s, max_body: env.profile.max_body };
    let plugin = plugin_config(req.ir, &ctx, req.mode).map_err(g::config_mismatch)?;
    if plugin.sha256 != cert.plugin_config_sha256(req.mode) {
        return Err(g::config_mismatch(format!(
            "plugin config for {} hashes to {}, the certificate binds {}",
            req.mode.as_str(),
            plugin.sha256,
            cert.plugin_config_sha256(req.mode)
        )));
    }

    // 5. Approval phase matches the mode; A2 needs the controller's promotion record.
    req.approval.check_phase(req.mode).map_err(g::approval_phase)?;
    if req.mode == Mode::Enforce {
        let rec = req.promotion.ok_or_else(|| g::approval_phase("no promotion record exists for this certificate; A2 cannot exist before it"))?;
        let rec_cert = rec.payload.get("cert_sha256").and_then(Value::as_str).unwrap_or("");
        if rec_cert != cert.cert_sha256 || req.approval.promotion_record_sha256.as_deref() != Some(rec.sha256.as_str()) {
            return Err(g::approval_phase("the A2 approval does not bind this certificate's promotion record"));
        }
    }

    // 6. Approval valid: shape, class rules, bindings, TTL, nonce, approver ≠ requester.
    check_approval(req, env, &cert)?;

    // 7. Route guardable and slot free.
    let route = route.ok_or_else(|| g::route_not_guardable(format!("{method} {path} is not in the route table")))?;
    if !route.guardable || route.method != cert.method || route.path != cert.path {
        return Err(g::route_not_guardable(format!("{method} {path} has no filter slot and tap")));
    }
    if let Some(holder) = env.slots.get(&route.slot_id) {
        if holder != &cert.graft_id {
            return Err(g::slot_busy(format!("slot {} is held by {holder}", route.slot_id)));
        }
    }

    // 8. Runtime guard.
    match env.runtime {
        Ok(rt) => crate::envoy::runtime_guard_ok(rt).map_err(g::runtime_guard)?,
        Err(e) => return Err(g::runtime_guard(format!("cannot read /runtime: {e}"))),
    }

    // 9. Live effective config equals the certificate's.
    let live = match env.config_dump {
        Ok(d) => crate::envoy::effective_config_sha256(d).map_err(g::effective_config_drift)?,
        Err(e) => return Err(g::effective_config_drift(format!("cannot read /config_dump: {e}"))),
    };
    if live != cert.envoy_effective_config_sha256 {
        return Err(g::effective_config_drift(format!("live effective config {live}, certificate {}", cert.envoy_effective_config_sha256)));
    }

    // 10. Interpreter certificate, module store, revocation.
    if env.revocations.digest(&cert.module_sha256) || env.revocations.digest(&cert.interpreter_cert_sha256) {
        return Err(g::interpreter_revoked(format!("module {} is revoked", cert.module_sha256)));
    }
    let icert = env
        .interpreter_certs
        .iter()
        .find(|e| e.payload_bytes().ok().map(|b| crate::canon::sha256_hex(&b)).as_deref() == Some(cert.interpreter_cert_sha256.as_str()))
        .ok_or_else(|| g::interpreter_cert_invalid("no interpreter certificate with the certified hash"))?;
    let interpreter = verify_interpreter_cert(icert, env.allow, env.revocations, &cert.module_sha256, env.thresholds).map_err(|f| match f {
        InterpreterFault::Revoked(m) => g::interpreter_revoked(m),
        InterpreterFault::Invalid(m) => g::interpreter_cert_invalid(m),
    })?;
    if interpreter.module_name != module_for(derived) || interpreter.abi_path != cert.abi_path {
        return Err(g::interpreter_cert_invalid(format!("{} cannot run a {} graft", interpreter.module_name, derived.as_str())));
    }
    let module = env
        .modules
        .iter()
        .find(|m| m.sha256 == cert.module_sha256 && m.name == interpreter.module_name)
        .cloned()
        .ok_or_else(|| g::interpreter_cert_invalid("the certified module is not in the module store"))?;

    // 11. Demo approval scope.
    check_demo_scope(req.approval, env, &cert)?;

    Ok(GatePass { cert, interpreter, route: route.clone(), plugin, module, tier: derived })
}

fn check_approval(req: &GateRequest<'_>, env: &GateEnv<'_>, cert: &VerifiedCert) -> Result<(), Reject> {
    let a = req.approval;
    a.check_shape().map_err(g::approval_invalid)?;
    if a.cert_sha256 != cert.cert_sha256 {
        return Err(g::approval_invalid("the approval binds another certificate"));
    }
    if a.plugin_config_sha256 != cert.plugin_config_sha256(req.mode) {
        return Err(g::approval_invalid("the approval binds another plugin configuration"));
    }
    if a.audience != env.audience {
        return Err(g::approval_invalid(format!("the approval is for audience {}, not {}", a.audience, env.audience)));
    }
    let ts = crate::time::parse_utc(&a.ts).ok_or_else(|| g::approval_invalid("ts"))?;
    if ts > env.now_s.saturating_add(MAX_FUTURE_SKEW_S) {
        return Err(g::approval_invalid("the approval is dated in the future"));
    }
    if env.now_s.saturating_sub(ts) > env.profile.approval_ttl_s {
        return Err(g::approval_invalid("the approval is older than its TTL"));
    }
    if env.nonces.is_used(&a.nonce) {
        return Err(g::approval_invalid("the approval nonce was already used"));
    }
    // The approver identity: from the keyed registry, the API's session, or policy. Never the body alone.
    let approver: Identity = match a.approver_class {
        ApproverClass::Keyed => {
            let sig = a.signature.as_ref().ok_or_else(|| g::approval_invalid("no signature"))?;
            let k = env.approvers.by_keyid(&sig.keyid).ok_or_else(|| g::approval_invalid(format!("keyid {} is not in the approver registry", sig.keyid)))?;
            if !env.approvers.classes.contains("keyed") {
                return Err(g::approval_invalid("keyed approvals are not enabled"));
            }
            if env.revocations.approvers.contains(&k.approver_id) || env.revocations.key_ids.contains(&k.keyid) {
                return Err(g::approval_invalid(format!("approver {} is revoked", k.approver_id)));
            }
            if k.approver_id != a.approver_id {
                return Err(g::approval_invalid("approver_id does not belong to the signing key"));
            }
            if !k.audiences.iter().any(|p| audience_matches(p, env.audience)) {
                return Err(g::approval_invalid(format!("approver {} may not approve for {}", k.approver_id, env.audience)));
            }
            a.verify_signature(&k.public_key).map_err(g::approval_invalid)?;
            Identity::new(IdentityKind::Keyed, &k.approver_id)
        }
        ApproverClass::SandboxDemo => {
            if req.approver.kind != IdentityKind::DemoSession || req.approver.id != a.approver_id {
                return Err(g::approval_invalid("a sandbox_demo approval must come from the demo session wg-api authenticated"));
            }
            if sandbox_in_scope(env) {
                let session = a.room_session.as_deref().unwrap_or("");
                let room = env.rooms.get(session).ok_or_else(|| g::approval_invalid("unknown or closed room session"))?;
                if room.audience != env.audience || room_number(session) != room_number(env.audience) {
                    return Err(g::approval_invalid("the room session belongs to another audience"));
                }
                if a.pairing_code.as_deref() != Some(room.pairing_code.as_str()) {
                    return Err(g::approval_invalid("wrong pairing code"));
                }
                if req.graft_room.is_some_and(|r| r != session) {
                    return Err(g::approval_invalid("the approval is paired with another room session"));
                }
            }
            req.approver.clone()
        }
        ApproverClass::AutoDemo => {
            if a.approver_id != AUTO_DEMO_APPROVER_ID {
                return Err(g::approval_invalid(format!("an auto_demo approval has approver_id {AUTO_DEMO_APPROVER_ID}")));
            }
            Identity::auto_demo()
        }
    };
    if &approver == req.requester {
        return Err(g::approval_invalid("approver and requester are the same identity"));
    }
    Ok(())
}

fn check_demo_scope(a: &Approval, env: &GateEnv<'_>, cert: &VerifiedCert) -> Result<(), Reject> {
    match a.approver_class {
        ApproverClass::Keyed => Ok(()),
        ApproverClass::SandboxDemo => {
            if !env.approvers.classes.contains("sandbox_demo") {
                return Err(g::demo_out_of_scope("sandbox_demo approvals are not enabled in this deployment"));
            }
            if env.profile.name != ProfileName::Demo {
                return Err(g::demo_out_of_scope("a sandbox_demo approval is never valid under the production profile"));
            }
            if !is_sandbox_audience(env.audience) || !is_sandbox_audience(&a.audience) {
                return Err(g::demo_out_of_scope(format!("a sandbox_demo approval is only valid for sandbox-room-*, not {}", env.audience)));
            }
            if a.catalog_only != Some(true) || !env.catalog.contains(&cert.cert_sha256) {
                return Err(g::demo_out_of_scope("a sandbox_demo approval is only valid for grafts from the pre-certified catalog"));
            }
            Ok(())
        }
        ApproverClass::AutoDemo => {
            if !env.approvers.classes.contains("auto_demo") {
                return Err(g::demo_out_of_scope("auto_demo approvals are not enabled in this deployment"));
            }
            if a.phase != crate::approval::Phase::EnterObserve {
                return Err(g::demo_out_of_scope("an auto_demo approval is never valid for A2"));
            }
            if env.profile.name != ProfileName::Demo {
                return Err(g::demo_out_of_scope("an auto_demo approval is valid only under the demo profile"));
            }
            Ok(())
        }
    }
}
