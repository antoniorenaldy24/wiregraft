//! Plugin configuration (REQ-N-01.1). JSON, produced by the controller from a certified IR:
//!
//! ```json
//! { "mode": "OFF|OBSERVE|ENFORCE", "expires_at_ns": 1234,
//!   "ir": { "...": "graft IR wiregraft.ir.v2, action NORMALIZE" },
//!   "fields": [ { "pointer": "/limit", "min": 0, "max": 100, "int64_exact": false } ],
//!   "limits": { "max_body": 262144, "max_buffered_streams": 256, "max_per_source": 16 },
//!   "idempotency_fingerprint_after_parse": false,
//!   "failure_statuses": [400, 422, 500] }
//! ```
//! `ir` is required unless `mode` is `OFF`. `fields` carries the schema range per transform pointer
//! (the IR does not). Unknown keys are ignored here; the IR itself is validated strictly by `graft-ir`.

use std::rc::Rc;

use serde_json::{Map, Value};
use tokenizer::{Config as TokConfig, IntRule, Op};

/// Demo `MAX_BODY` (design Â§7.3, Â§9.1).
pub const MAX_BODY: usize = 262_144;
pub const MAX_BUFFERED_STREAMS: u32 = 256;
pub const MAX_PER_SOURCE: u32 = 16;
/// Largest plugin configuration accepted.
pub const MAX_CONFIG_BYTES: usize = 65_536;
/// Upstream statuses that count as "the request was failing" (set F) when the configuration gives none [VERIFY-BUILD].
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

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConfigError {
    TooLarge,
    Json(String),
    Field(&'static str),
    Ir(String),
    NotNormalize,
    Tokenizer(String),
}

impl std::fmt::Display for ConfigError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ConfigError::TooLarge => write!(f, "plugin configuration is too large"),
            ConfigError::Json(m) => write!(f, "plugin configuration is not valid JSON: {m}"),
            ConfigError::Field(name) => write!(f, "bad or missing configuration field: {name}"),
            ConfigError::Ir(m) => write!(f, "invalid IR: {m}"),
            ConfigError::NotNormalize => write!(f, "the IR action is not NORMALIZE"),
            ConfigError::Tokenizer(m) => write!(f, "tokenizer configuration: {m}"),
        }
    }
}

#[derive(Debug, Clone)]
pub struct ModuleConfig {
    pub mode: Mode,
    pub graft_id: String,
    /// Self-expiry (REQ-S-03). `None` means the controller's timer is the only expiry.
    pub expires_at_ns: Option<u64>,
    pub method: String,
    pub path: String,
    pub media_types: Vec<String>,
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

fn opt_bool(obj: &Map<String, Value>, key: &'static str) -> Result<bool, ConfigError> {
    match obj.get(key) {
        None | Some(Value::Null) => Ok(false),
        Some(Value::Bool(b)) => Ok(*b),
        Some(_) => Err(ConfigError::Field(key)),
    }
}

impl ModuleConfig {
    /// A configuration that never touches traffic.
    pub fn off() -> Self {
        ModuleConfig {
            mode: Mode::Off,
            graft_id: String::new(),
            expires_at_ns: None,
            method: String::new(),
            path: String::new(),
            media_types: Vec::new(),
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
        let expires_at_ns = opt_u64(obj, "expires_at_ns")?;
        let mut cfg = ModuleConfig::off();
        cfg.mode = mode;
        cfg.expires_at_ns = expires_at_ns;
        cfg.idempotency_post_parse = opt_bool(obj, "idempotency_fingerprint_after_parse")?;

        if let Some(limits) = obj.get("limits") {
            let l = limits.as_object().ok_or(ConfigError::Field("limits"))?;
            let pick = |key: &'static str, default: u64, cap: u64| -> Result<u64, ConfigError> {
                Ok(opt_u64(l, key)?.unwrap_or(default).min(cap))
            };
            cfg.limits = Limits {
                max_body: usize::try_from(pick("max_body", MAX_BODY as u64, 16 * 1024 * 1024)?).map_err(|_| ConfigError::Field("limits.max_body"))?,
                max_buffered_streams: u32::try_from(pick("max_buffered_streams", u64::from(MAX_BUFFERED_STREAMS), 1_000_000)?)
                    .map_err(|_| ConfigError::Field("limits.max_buffered_streams"))?,
                max_per_source: u32::try_from(pick("max_per_source", u64::from(MAX_PER_SOURCE), 1_000_000)?)
                    .map_err(|_| ConfigError::Field("limits.max_per_source"))?,
            };
        }
        if let Some(f) = obj.get("failure_statuses") {
            let list = f.as_array().ok_or(ConfigError::Field("failure_statuses"))?;
            cfg.failure_statuses = list
                .iter()
                .map(|s| s.as_u64().and_then(|n| u16::try_from(n).ok()).ok_or(ConfigError::Field("failure_statuses")))
                .collect::<Result<Vec<u16>, ConfigError>>()?;
        }

        let Some(ir_value) = obj.get("ir") else {
            return if mode == Mode::Off { Ok(cfg) } else { Err(ConfigError::Field("ir")) };
        };
        let ir = graft_ir::from_value(ir_value).map_err(|e| ConfigError::Ir(e.to_string()))?;
        if ir.action != graft_ir::Action::Normalize {
            return Err(ConfigError::NotNormalize);
        }
        cfg.graft_id = ir.graft_id.to_string();
        cfg.method = ir.route_scope.method.to_string();
        cfg.path = ir.route_scope.path.as_str().to_string();
        cfg.media_types = ir.media_types.iter().map(|m| m.as_str().to_string()).collect();

        // Per-pointer schema ranges.
        let mut rules: Vec<(String, IntRule)> = Vec::new();
        if let Some(fields) = obj.get("fields") {
            for field in fields.as_array().ok_or(ConfigError::Field("fields"))? {
                let f = field.as_object().ok_or(ConfigError::Field("fields[]"))?;
                let pointer = f.get("pointer").and_then(Value::as_str).ok_or(ConfigError::Field("fields[].pointer"))?;
                let mut rule = IntRule::default();
                if let Some(v) = f.get("min") {
                    rule.min = v.as_i64().ok_or(ConfigError::Field("fields[].min"))?;
                }
                if let Some(v) = f.get("max") {
                    rule.max = v.as_i64().ok_or(ConfigError::Field("fields[].max"))?;
                }
                rule.int64_exact = opt_bool(f, "int64_exact")?;
                rules.push((pointer.to_string(), rule));
            }
        }
        if rules.iter().any(|(p, _)| !ir.transforms.iter().any(|t| t.json_pointer.as_str() == p)) {
            return Err(ConfigError::Field("fields[].pointer matches no transform"));
        }

        let max_spans = usize::try_from(ir.policy.max_spans.get()).map_err(|_| ConfigError::Field("ir.policy.max_spans"))?;
        let mut tok = TokConfig::new(max_spans).map_err(|e| ConfigError::Tokenizer(format!("{e:?}")))?;
        for t in &ir.transforms {
            let pointer = t.json_pointer.as_str();
            let op = match t.op {
                graft_ir::TransformOp::IntFromLexical => {
                    Op::Int(rules.iter().find(|(p, _)| p == pointer).map_or_else(IntRule::default, |(_, r)| *r))
                }
                graft_ir::TransformOp::BoolFromLexical => Op::Bool,
            };
            tok.add(pointer, op).map_err(|e| ConfigError::Tokenizer(format!("{pointer}: {e:?}")))?;
        }
        cfg.tokenizer = Rc::new(tok);
        Ok(cfg)
    }
}
