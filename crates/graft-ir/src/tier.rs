//! `tier(ir)`: pure, total, deterministic (REQ-C-01; design §5.2).
//!
//! No I/O, clock, randomness or global state. Anything the tables do not
//! match is REFUSE. No model is involved.
//!
//! Inputs outside the IR itself are passed in explicitly: the schema type at a
//! pointer (`SchemaOracle`) and the approver registry (`AmendmentVerifier`).
//! Both are pure lookups supplied by the caller. A missing answer is REFUSE.

use std::collections::{BTreeMap, BTreeSet};

use serde::Serialize;
use serde_json::Value;

use crate::amendment::{verify_amendment, AmendmentVerifier, RejectAllAmendments};
use crate::json::parse_strict;
use crate::loader::from_value;
use crate::tables::{block_entry, normalize_entry, JsonType};
use crate::types::{
    Action, GraftIr, PolicyContentEncoding, PolicyOverflow, PolicySignedRequests, RouteScope, TriggerGroup,
};
use crate::validate::{pointer_tokens, validate, D_PTR};

/// Number of transforms a Normalize IR may carry.
pub const MAX_TRANSFORMS: usize = 4;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
pub enum Tier {
    #[serde(rename = "NORMALIZE")]
    Normalize,
    #[serde(rename = "BLOCK")]
    Block,
    #[serde(rename = "REFUSE")]
    Refuse,
}

impl Tier {
    pub fn as_str(self) -> &'static str {
        match self {
            Tier::Normalize => "NORMALIZE",
            Tier::Block => "BLOCK",
            Tier::Refuse => "REFUSE",
        }
    }
}

/// Reports the declared schema type at a pointer of a route's request body.
pub trait SchemaOracle {
    fn json_type_at(&self, route: &RouteScope, json_pointer: &str) -> Option<JsonType>;
}

/// Oracle that knows nothing: every Normalize IR becomes REFUSE.
#[derive(Debug, Clone, Copy, Default)]
pub struct NoSchema;

impl SchemaOracle for NoSchema {
    fn json_type_at(&self, _route: &RouteScope, _json_pointer: &str) -> Option<JsonType> {
        None
    }
}

/// Table-backed oracle keyed by `(method, path, pointer)`.
#[derive(Debug, Clone, Default)]
pub struct StaticSchema {
    entries: BTreeMap<(String, String, String), JsonType>,
}

impl StaticSchema {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn insert(&mut self, method: &str, path: &str, json_pointer: &str, ty: JsonType) {
        self.entries
            .insert((method.to_string(), path.to_string(), json_pointer.to_string()), ty);
    }
}

impl SchemaOracle for StaticSchema {
    fn json_type_at(&self, route: &RouteScope, json_pointer: &str) -> Option<JsonType> {
        let key = (
            route.method.to_string(),
            route.path.as_str().to_string(),
            json_pointer.to_string(),
        );
        self.entries.get(&key).copied()
    }
}

/// Everything `tier` consults besides the IR.
#[derive(Clone, Copy)]
pub struct TierContext<'a> {
    pub schema: &'a dyn SchemaOracle,
    pub amendments: &'a dyn AmendmentVerifier,
}

static NO_SCHEMA: NoSchema = NoSchema;
static REJECT_ALL: RejectAllAmendments = RejectAllAmendments;

impl TierContext<'static> {
    /// Context that refuses everything that needs outside knowledge.
    pub fn deny_all() -> Self {
        TierContext { schema: &NO_SCHEMA, amendments: &REJECT_ALL }
    }
}

/// A pointer tier() will act on: depth 1..=D_ptr, no array index, no wildcard.
fn pointer_matchable(pointer: &str) -> bool {
    let Some(tokens) = pointer_tokens(pointer) else {
        return false;
    };
    tokens.len() <= D_PTR
        && tokens.iter().all(|t| {
            !t.is_empty() && !t.contains('*') && *t != "-" && !t.bytes().all(|b| b.is_ascii_digit())
        })
}

fn normalize_ok(ir: &GraftIr, ctx: &TierContext<'_>) -> bool {
    let p = &ir.policy;
    if p.overflow != PolicyOverflow::Passthrough
        || p.content_encoding != PolicyContentEncoding::Passthrough
        || p.signed_requests != PolicySignedRequests::Passthrough
    {
        return false;
    }
    if ir.trigger.is_some() || ir.schema_amendment.is_some() {
        return false;
    }
    if !(1..=MAX_TRANSFORMS).contains(&ir.transforms.len()) {
        return false;
    }
    let mut seen: BTreeSet<&str> = BTreeSet::new();
    for t in &ir.transforms {
        let Some(entry) = normalize_entry(t.op) else {
            return false;
        };
        let pointer = t.json_pointer.as_str();
        if !pointer_matchable(pointer) || !seen.insert(pointer) {
            return false;
        }
        if ctx.schema.json_type_at(&ir.route_scope, pointer) != Some(entry.required_type) {
            return false;
        }
    }
    true
}

fn block_ok(ir: &GraftIr, ctx: &TierContext<'_>) -> bool {
    if !ir.transforms.is_empty() {
        return false;
    }
    let Some(trigger) = &ir.trigger else {
        return false;
    };
    let Some(entry) = block_entry(trigger.kind) else {
        return false;
    };
    if entry.group != trigger.group
        || entry.needs_pointer != trigger.json_pointer.is_some()
        || entry.needs_limit != trigger.limit.is_some()
    {
        return false;
    }
    if let Some(pointer) = &trigger.json_pointer {
        if !pointer_matchable(pointer.as_str()) {
            return false;
        }
    }
    match trigger.group {
        // A1 rejects syntactically broken input and needs no amendment. An amendment on
        // an A1 trigger matches no table row, so it is REFUSE.
        TriggerGroup::A1Syntax => ir.schema_amendment.is_none(),
        TriggerGroup::A2Contract => ir.schema_amendment.is_some() && verify_amendment(ir, ctx.amendments),
    }
}

/// Classify a typed IR. Pure and total.
pub fn tier(ir: &GraftIr, ctx: &TierContext<'_>) -> Tier {
    // valid_schema(ir): a hand-built IR must satisfy the schema too.
    match serde_json::to_value(ir) {
        Ok(v) if validate(&v).is_ok() => {}
        _ => return Tier::Refuse,
    }
    let accepted = match ir.action {
        Action::Normalize => normalize_ok(ir, ctx).then_some(Tier::Normalize),
        Action::Block => block_ok(ir, ctx).then_some(Tier::Block),
    };
    accepted.unwrap_or(Tier::Refuse)
}

/// Classify an already parsed JSON value. Any load failure is REFUSE.
pub fn tier_value(v: &Value, ctx: &TierContext<'_>) -> Tier {
    match from_value(v) {
        Ok(ir) => tier(&ir, ctx),
        Err(_) => Tier::Refuse,
    }
}

/// Classify raw bytes (what `wg-api /tier` and `wg-gate` receive). Any load failure is REFUSE.
pub fn tier_bytes(bytes: &[u8], ctx: &TierContext<'_>) -> Tier {
    match parse_strict(bytes) {
        Ok(v) => tier_value(&v, ctx),
        Err(_) => Tier::Refuse,
    }
}
