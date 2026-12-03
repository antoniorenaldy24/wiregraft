//! Plugin configuration (REQ-N-01.1 shape, shared with wg-normalize):
//!
//! ```json
//! { "mode": "OFF|OBSERVE|ENFORCE", "expires_at_ns": 1234,
//!   "ir": { "...": "graft IR wiregraft.ir.v2, action BLOCK" },
//!   "approvers": { "keyed-approver": "<64 hex chars: Ed25519 public key>" },
//!   "requires_body": true,
//!   "limits": { "max_body": 262144, "max_buffered_streams": 256, "max_per_source": 16 },
//!   "idempotency_fingerprint_after_parse": false,
//!   "failure_statuses": [400, 422, 500] }
//! ```
//! The module re-derives the tier from the IR with `graft_ir::tier` (I-5): it only accepts an IR whose tier is
//! BLOCK. A1 triggers need nothing else. A2 triggers need a `schema_amendment` signed by one of `approvers`.
//! `policy.overflow = REJECT_503` in the certified IR is the signed override that lets the module reply 503
//! instead of bypassing when a body is over the limit (REQ-A-06.2).

use std::rc::Rc;

use graft_ir::{NoSchema, Tier, TierContext, TriggerKind};
use serde_json::{Map, Value};
use tokenizer::Config as TokConfig;

pub const MAX_BODY: usize = 262_144;
pub const MAX_BUFFERED_STREAMS: u32 = 256;
pub const MAX_PER_SOURCE: u32 = 16;
pub const MAX_CONFIG_BYTES: usize = 65_536;
pub const DEFAULT_FAILURE_STATUSES: [u16; 3] = [400, 422, 500];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Off,
    Observe,
    Enforce,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limits {
    pub max_body: usize,
    pub max_buffered_streams: u32,
    pub max_per_source: u32,
}

impl Default for Limits {
    fn default() -> Self {
        Limits { max_body: MAX_BODY, max_buffered_streams: MAX_BUFFERED_STREAMS, max_per_source: MAX_PER_SOURCE }
    }
}

/// The one trigger of a Block graft (design §5.4), with its parameters.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Trigger {
    /// A1: the raw body is not valid UTF-8. 400.
    InvalidUtf8,
    /// A1: not strict RFC 8259 JSON (any syntax class except depth), including an empty body when one is required. 400.
    JsonSyntaxError,
    /// A2: the decoded string at this pointer contains U+0000. 400.
    StringContainsNul(String),
    /// A2: nesting deeper than `n`. 400.
    JsonDepthExceeds(u32),
    /// A2: body longer than `n` bytes. 413.
    BodyExceeds(usize),
    /// A2: any `content-encoding`. 415.
    UnsupportedContentEncoding,
}

impl Trigger {
    /// HTTP status of the local reply. Never 422.
    pub fn status(&self) -> u16 {
        match self {
            Trigger::BodyExceeds(_) => 413,
            Trigger::UnsupportedContentEncoding => 415,
            _ => 400,
        }
    }

    /// Stable machine detail for the reply and the log.
    pub fn detail(&self) -> &'static str {
        match self {
            Trigger::InvalidUtf8 => "invalid_utf8",
            Trigger::JsonSyntaxError => "json_syntax_error",
            Trigger::StringContainsNul(_) => "string_contains_nul",
            Trigger::JsonDepthExceeds(_) => "json_depth_exceeds",
            Trigger::BodyExceeds(_) => "body_exceeds",
            Trigger::UnsupportedContentEncoding => "unsupported_content_encoding",
        }
    }

    /// A2 triggers are contract-tightening (REQ-A-02).
    pub fn is_a2(&self) -> bool {
        !matches!(self, Trigger::InvalidUtf8 | Trigger::JsonSyntaxError)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConfigError {
    TooLarge,
    Json(String),
    Field(&'static str),
    Ir(String),
    NotBlock,
    /// `tier()` did not return BLOCK for this IR and approver set.
    TierRefused(Tier),
    Trigger(String),
}

impl std::fmt::Display for ConfigError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ConfigError::TooLarge => write!(f, "plugin configuration is too large"),
            ConfigError::Json(m) => write!(f, "plugin configuration is not valid JSON: {m}"),
            ConfigError::Field(name) => write!(f, "bad or missing configuration field: {name}"),
            ConfigError::Ir(m) => write!(f, "invalid IR: {m}"),
            ConfigError::NotBlock => write!(f, "the IR action is not BLOCK"),
            ConfigError::TierRefused(t) => write!(f, "tier() is {}, not BLOCK (an A2 trigger needs an amendment signed by a configured approver)", t.as_str()),
            ConfigError::Trigger(m) => write!(f, "trigger: {m}"),
        }
    }
}

#[derive(Debug, Clone)]
pub struct ModuleConfig {
    pub mode: Mode,
    pub graft_id: String,
    pub expires_at_ns: Option<u64>,
    pub method: String,
    pub path: String,
    pub media_types: Vec<String>,
    /// `None` only in mode OFF without an IR.
    pub trigger: Option<Trigger>,
    pub requires_body: bool,
    /// The certified IR allows a 503 for an over-size body instead of a bypass.
    pub reject_503_on_overflow: bool,
    /// Shared with OBSERVE streams. Declares no pointers: only the syntax verdict is used.
    pub tokenizer: Rc<TokConfig>,
    pub limits: Limits,
    pub idempotency_post_parse: bool,
    pub failure_statuses: Vec<u16>,
}

fn opt_u64(obj: &Map<String, Value>, key: &'static str) -> Result<Option<u64>, ConfigError> {
    match obj.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => v.as_u64().map(Some).ok_or(ConfigError::Field(key)),
    }
}

fn opt_bool(obj: &Map<String, Value>, key: &'static str, default: bool) -> Result<bool, ConfigError> {
    match obj.get(key) {
        None | Some(Value::Null) => Ok(default),
        Some(Value::Bool(b)) => Ok(*b),
        Some(_) => Err(ConfigError::Field(key)),
    }
}

fn hex_key(text: &str) -> Option<[u8; 32]> {
    if text.len() != 64 || !text.is_ascii() {
        return None;
    }
    let mut out = [0u8; 32];
    for (i, slot) in out.iter_mut().enumerate() {
        let pair = text.get(i.checked_mul(2)?..i.checked_mul(2)?.checked_add(2)?)?;
        *slot = u8::from_str_radix(pair, 16).ok()?;
    }
    Some(out)
}

impl ModuleConfig {
    pub fn off() -> Self {
        ModuleConfig {
            mode: Mode::Off,
            graft_id: String::new(),
            expires_at_ns: None,
            method: String::new(),
            path: String::new(),
            media_types: Vec::new(),
            trigger: None,
            requires_body: true,
            reject_503_on_overflow: false,
            tokenizer: Rc::new(TokConfig::default()),
            limits: Limits::default(),
            idempotency_post_parse: false,
            failure_statuses: DEFAULT_FAILURE_STATUSES.to_vec(),
        }
    }

    pub fn parse(bytes: &[u8]) -> Result<ModuleConfig, ConfigError> {
        if bytes.len() > MAX_CONFIG_BYTES {
            return Err(ConfigError::TooLarge);
        }
        let value: Value = serde_json::from_slice(bytes).map_err(|e| ConfigError::Json(e.to_string()))?;
        let obj = value.as_object().ok_or(ConfigError::Field("(root)"))?;
        let mode = match obj.get("mode").and_then(Value::as_str) {
            Some("OFF") => Mode::Off,
            Some("OBSERVE") => Mode::Observe,
            Some("ENFORCE") => Mode::Enforce,
            _ => return Err(ConfigError::Field("mode")),
        };
        let mut cfg = ModuleConfig::off();
        cfg.mode = mode;
        cfg.expires_at_ns = opt_u64(obj, "expires_at_ns")?;
        cfg.requires_body = opt_bool(obj, "requires_body", true)?;
        cfg.idempotency_post_parse = opt_bool(obj, "idempotency_fingerprint_after_parse", false)?;

        if let Some(limits) = obj.get("limits") {
            let l = limits.as_object().ok_or(ConfigError::Field("limits"))?;
            let pick = |key: &'static str, default: u64, cap: u64| -> Result<u64, ConfigError> { Ok(opt_u64(l, key)?.unwrap_or(default).min(cap)) };
            cfg.limits = Limits {
                max_body: usize::try_from(pick("max_body", MAX_BODY as u64, 16 * 1024 * 1024)?).map_err(|_| ConfigError::Field("limits.max_body"))?,
                max_buffered_streams: u32::try_from(pick("max_buffered_streams", u64::from(MAX_BUFFERED_STREAMS), 1_000_000)?)
                    .map_err(|_| ConfigError::Field("limits.max_buffered_streams"))?,
                max_per_source: u32::try_from(pick("max_per_source", u64::from(MAX_PER_SOURCE), 1_000_000)?)
                    .map_err(|_| ConfigError::Field("limits.max_per_source"))?,
            };
        }
        if let Some(f) = obj.get("failure_statuses") {
            cfg.failure_statuses = f
                .as_array()
                .ok_or(ConfigError::Field("failure_statuses"))?
                .iter()
                .map(|s| s.as_u64().and_then(|n| u16::try_from(n).ok()).ok_or(ConfigError::Field("failure_statuses")))
                .collect::<Result<Vec<u16>, ConfigError>>()?;
        }

        let Some(ir_value) = obj.get("ir") else {
            return if mode == Mode::Off { Ok(cfg) } else { Err(ConfigError::Field("ir")) };
        };
        let ir = graft_ir::from_value(ir_value).map_err(|e| ConfigError::Ir(e.to_string()))?;
        if ir.action != graft_ir::Action::Block {
            return Err(ConfigError::NotBlock);
        }

        // I-5: re-derive the tier here. Approvers are the keyed signers this module trusts for A2 amendments.
        let mut registry = graft_ir::Ed25519Registry::new();
        if let Some(approvers) = obj.get("approvers") {
            for (id, key) in approvers.as_object().ok_or(ConfigError::Field("approvers"))? {
                let bytes = key.as_str().and_then(hex_key).ok_or(ConfigError::Field("approvers[] (64 hex characters)"))?;
                registry.insert(id, &bytes).map_err(|e| ConfigError::Ir(e.to_string()))?;
            }
        }
        let tier = graft_ir::tier(&ir, &TierContext { schema: &NoSchema, amendments: &registry });
        if tier != Tier::Block {
            return Err(ConfigError::TierRefused(tier));
        }

        let trig = ir.trigger.as_ref().ok_or(ConfigError::Trigger("missing".into()))?;
        let pointer = trig.json_pointer.as_ref().map(|p| p.as_str().to_string());
        let limit = trig.limit.map(|l| l.get());
        cfg.trigger = Some(match trig.kind {
            TriggerKind::InvalidUtf8 => Trigger::InvalidUtf8,
            TriggerKind::JsonSyntaxError => Trigger::JsonSyntaxError,
            TriggerKind::StringContainsNul => Trigger::StringContainsNul(pointer.ok_or(ConfigError::Trigger("json_pointer".into()))?),
            TriggerKind::JsonDepthExceeds => {
                let n = limit.and_then(|n| u32::try_from(n).ok()).ok_or(ConfigError::Trigger("limit".into()))?;
                Trigger::JsonDepthExceeds(n)
            }
            TriggerKind::BodyExceeds => {
                let n = limit.and_then(|n| usize::try_from(n).ok()).ok_or(ConfigError::Trigger("limit".into()))?;
                if n > cfg.limits.max_body {
                    return Err(ConfigError::Trigger(format!("body_exceeds limit {n} is above limits.max_body {}: it could never be observed", cfg.limits.max_body)));
                }
                Trigger::BodyExceeds(n)
            }
            TriggerKind::UnsupportedContentEncoding => Trigger::UnsupportedContentEncoding,
        });
        cfg.reject_503_on_overflow = ir.policy.overflow == graft_ir::PolicyOverflow::Reject503;
        cfg.graft_id = ir.graft_id.to_string();
        cfg.method = ir.route_scope.method.to_string();
        cfg.path = ir.route_scope.path.as_str().to_string();
        cfg.media_types = ir.media_types.iter().map(|m| m.as_str().to_string()).collect();
        Ok(cfg)
    }
}
