//! The local `tier()` run: the same `graft_ir::tier` with the same oracles wg-controller uses
//! (`RouteSchema` from the OpenAPI document whose SHA-256 the IR names, keyed approvers from
//! `policy/approvers.toml` minus `policy/revocations.toml`). Anything missing is REFUSE, with a reason.

use std::io::Read;
use std::path::Path;

use graft_ir::{tier, Action, GraftIr, NoSchema, Tier, TierContext, TriggerGroup, MAX_IR_BYTES};
use serde_json::Value;
use wg_controller::policyfile::{Approvers, Revocations};
use wg_verifier::schema::RouteSchema;

use crate::gate::Block;
use crate::layout::{Layout, OPENAPI_DIR};

/// OpenAPI documents larger than this are skipped.
pub const MAX_SPEC_BYTES: u64 = 4 << 20;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SchemaSource {
    /// `openapi/<file>` had the IR's `openapi_spec_sha256` and the route.
    Local(String),
    /// No usable route schema (the reason).
    Missing(String),
}

#[derive(Debug, Clone)]
pub struct Classified {
    pub tier: Tier,
    /// Why the tier is REFUSE (None otherwise).
    pub reason: Option<String>,
    /// `IrError::code()` when the IR did not load.
    pub load_error: Option<&'static str>,
    pub ir: Option<GraftIr>,
    pub graft_id: Option<String>,
    pub semantic_ir_sha256: Option<String>,
    pub behavior_sentence: Option<String>,
    pub schema: SchemaSource,
    /// Policy files that were missing or did not parse (both mean "no keyed approvers").
    pub notes: Vec<String>,
}

impl Classified {
    pub fn to_json(&self) -> Value {
        serde_json::json!({
            "tier": self.tier.as_str(),
            "tier_source": "local tier() (graft-ir)",
            "reason": self.reason,
            "load_error": self.load_error,
            "graft_id": self.graft_id,
            "semantic_ir_sha256": self.semantic_ir_sha256,
            "behavior_sentence": self.behavior_sentence,
            "schema": match &self.schema {
                SchemaSource::Local(f) => serde_json::json!({"source": format!("{OPENAPI_DIR}/{f}")}),
                SchemaSource::Missing(r) => serde_json::json!({"source": null, "missing": r}),
            },
            "notes": self.notes,
        })
    }
}

/// Read at most `MAX_IR_BYTES + 1` bytes (the loader reports anything longer as `IR_TOO_LARGE`).
pub fn read_ir_file(path: &Path) -> Result<Vec<u8>, Block> {
    let f = std::fs::File::open(path).map_err(|e| Block::new("IR_UNREADABLE", format!("cannot open the IR file: {}", e.kind())))?;
    let mut buf = Vec::new();
    f.take(u64::try_from(MAX_IR_BYTES).unwrap_or(u64::MAX).saturating_add(1))
        .read_to_end(&mut buf)
        .map_err(|e| Block::new("IR_UNREADABLE", format!("cannot read the IR file: {}", e.kind())))?;
    Ok(buf)
}

/// The JSON file in `dir` whose bytes hash to `sha` (file names sorted; symlinks and large files skipped).
pub fn find_spec(dir: &Path, sha: &str) -> Option<(String, Vec<u8>)> {
    let mut names: Vec<String> = std::fs::read_dir(dir)
        .ok()?
        .filter_map(Result::ok)
        .filter(|e| e.file_type().is_ok_and(|t| t.is_file()))
        .filter(|e| e.metadata().is_ok_and(|m| m.len() <= MAX_SPEC_BYTES))
        .filter_map(|e| e.file_name().to_str().map(str::to_string))
        .filter(|n| n.ends_with(".json"))
        .collect();
    names.sort();
    names.into_iter().find_map(|n| {
        let bytes = std::fs::read(dir.join(&n)).ok()?;
        (graft_ir::sha256_hex(&bytes).ok()?.eq_ignore_ascii_case(sha)).then_some((n, bytes))
    })
}

/// The amendment registry: keyed approvers minus revoked approvers and key ids, as wg-controller.
pub fn amendments(policy_dir: &Path, notes: &mut Vec<String>) -> graft_ir::Ed25519Registry {
    let approvers = match std::fs::read_to_string(policy_dir.join("approvers.toml")) {
        Ok(t) => Approvers::parse(&t).unwrap_or_else(|e| {
            notes.push(format!("policy/approvers.toml does not parse ({e}); no keyed approvers"));
            Approvers::default()
        }),
        Err(_) => {
            notes.push("no policy/approvers.toml; no keyed approvers".into());
            Approvers::default()
        }
    };
    let revocations = match std::fs::read_to_string(policy_dir.join("revocations.toml")) {
        Ok(t) => match Revocations::parse(&t) {
            Ok(r) => r,
            Err(e) => {
                // Fail closed: an unreadable revocation list leaves no keyed approver.
                notes.push(format!("policy/revocations.toml does not parse ({e}); no keyed approvers"));
                return graft_ir::Ed25519Registry::new();
            }
        },
        Err(_) => Revocations::default(),
    };
    wg_controller::gate::amendment_registry(&approvers, &revocations)
}

fn refuse(reason: String, load_error: Option<&'static str>, schema: SchemaSource, notes: Vec<String>) -> Classified {
    Classified { tier: Tier::Refuse, reason: Some(reason), load_error, ir: None, graft_id: None, semantic_ir_sha256: None, behavior_sentence: None, schema, notes }
}

/// Classify IR bytes with the specs in `openapi_dir` and the policy files in `policy_dir`.
pub fn classify_with(bytes: &[u8], openapi_dir: &Path, policy_dir: &Path) -> Classified {
    let mut notes = Vec::new();
    let ir = match graft_ir::load(bytes) {
        Ok(ir) => ir,
        Err(e) => {
            let msg = format!("the IR does not load ({}: {e}); tier() is REFUSE for anything that does not load", e.code());
            return refuse(msg, Some(e.code()), SchemaSource::Missing("IR did not load".into()), notes);
        }
    };
    let v = graft_ir::ir_value(&ir).unwrap_or(Value::Null);
    let s = |p: &str| v.pointer(p).and_then(Value::as_str).unwrap_or("").to_string();
    let (method, path, spec_sha) = (s("/route_scope/method"), s("/route_scope/path"), s("/openapi_spec_sha256"));
    let schema = match find_spec(openapi_dir, &spec_sha) {
        None => Err(SchemaSource::Missing(format!("no {OPENAPI_DIR}/*.json with sha256 {spec_sha}"))),
        Some((file, spec)) => match RouteSchema::from_spec(&spec, &method, &path) {
            Ok(rs) => Ok((file, rs)),
            Err(e) => Err(SchemaSource::Missing(format!("{OPENAPI_DIR}/{file} has no usable {method} {path}: {e}"))),
        },
    };
    let registry = amendments(policy_dir, &mut notes);
    let (t, source) = match &schema {
        Ok((file, rs)) => (tier(&ir, &TierContext { schema: rs, amendments: &registry }), SchemaSource::Local(file.clone())),
        Err(missing) => (tier(&ir, &TierContext { schema: &NoSchema, amendments: &registry }), missing.clone()),
    };
    let reason = (t == Tier::Refuse).then(|| match (&ir.action, &source) {
        (Action::Normalize, SchemaSource::Missing(why)) => format!("Normalize needs the route schema and there is none locally ({why})"),
        (Action::Block, _) if ir.trigger.as_ref().is_some_and(|tr| tr.group == TriggerGroup::A2Contract) => {
            "an A2 trigger needs a schema amendment signed by a keyed approver in policy/approvers.toml (not revoked) and a matching table row".into()
        }
        _ => "no tier table row matches this IR (§5.2)".into(),
    });
    Classified {
        tier: t,
        reason,
        load_error: None,
        graft_id: v.get("graft_id").and_then(Value::as_str).map(str::to_string),
        semantic_ir_sha256: graft_ir::semantic_ir_sha256(&ir).ok(),
        behavior_sentence: Some(graft_ir::behavior_sentence(&ir)),
        ir: Some(ir),
        schema: source,
        notes,
    }
}

pub fn classify(bytes: &[u8], layout: &Layout) -> Classified {
    classify_with(bytes, &layout.openapi_dir(), &layout.policy_dir)
}
