//! Route schema: the supported JSON Schema / OpenAPI subset of the generators (REQ-V-01, §6.1.3).
//!
//! Generators must over-approximate the valid space, so anything outside the subset makes the verifier
//! refuse with `UNSUPPORTED_SCHEMA_KEYWORD` listing every offending keyword. Refusing is the safe answer:
//! a schema with `oneOf` or `pattern` would otherwise be sampled as if it did not have them.

use std::collections::{BTreeMap, BTreeSet};

use graft_ir::{JsonType, RouteScope, SchemaOracle};
use serde_json::Value;
use tokenizer::IntRule;

use crate::error::VerifyError;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ty {
    Object,
    Array,
    String,
    Integer,
    Number,
    Boolean,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Node {
    pub ty: Ty,
    pub nullable: bool,
    pub read_only: bool,
    pub enum_values: Option<Vec<Value>>,
    pub format: Option<String>,
    pub imin: Option<i64>,
    pub imax: Option<i64>,
    pub fmin: Option<f64>,
    pub fmax: Option<f64>,
    pub min_len: Option<usize>,
    pub max_len: Option<usize>,
    pub min_items: Option<usize>,
    pub max_items: Option<usize>,
    pub props: BTreeMap<String, Node>,
    pub required: BTreeSet<String>,
    pub additional: bool,
    pub items: Option<Box<Node>>,
}

impl Node {
    fn blank(ty: Ty) -> Node {
        Node {
            ty,
            nullable: false,
            read_only: false,
            enum_values: None,
            format: None,
            imin: None,
            imax: None,
            fmin: None,
            fmax: None,
            min_len: None,
            max_len: None,
            min_items: None,
            max_items: None,
            props: BTreeMap::new(),
            required: BTreeSet::new(),
            additional: true,
            items: None,
        }
    }

    /// Inclusive integer bounds after `minimum`, `maximum` and `format`.
    pub fn int_bounds(&self) -> (i64, i64) {
        let (flo, fhi) = match self.format.as_deref() {
            Some("int32") => (i64::from(i32::MIN), i64::from(i32::MAX)),
            _ => (i64::MIN, i64::MAX),
        };
        (self.imin.unwrap_or(flo).max(flo), self.imax.unwrap_or(fhi).min(fhi))
    }
}

const ANNOTATIONS: &[&str] =
    &["description", "title", "example", "examples", "default", "readOnly", "writeOnly", "deprecated", "nullable"];
const COMMON: &[&str] = &["type", "enum", "format"];

fn format_ok(ty: Ty, f: &str) -> bool {
    match ty {
        Ty::Integer => matches!(f, "int32" | "int64"),
        Ty::Number => matches!(f, "float" | "double"),
        Ty::String => matches!(f, "date-time" | "uuid" | "date"),
        _ => false,
    }
}

fn scan_keys(obj: &serde_json::Map<String, Value>, type_keys: &[&str], bad: &mut BTreeSet<String>) {
    for k in obj.keys() {
        let known = ANNOTATIONS.contains(&k.as_str()) || COMMON.contains(&k.as_str()) || type_keys.contains(&k.as_str());
        if !known && !k.starts_with("x-") {
            bad.insert(k.clone());
        }
    }
}

fn parse_node(v: &Value, bad: &mut BTreeSet<String>) -> Option<Node> {
    let obj = match v.as_object() {
        Some(o) => o,
        None => {
            bad.insert("schema:not-an-object".into());
            return None;
        }
    };
    let ty = match obj.get("type") {
        Some(Value::String(t)) => match t.as_str() {
            "object" => Ty::Object,
            "array" => Ty::Array,
            "string" => Ty::String,
            "integer" => Ty::Integer,
            "number" => Ty::Number,
            "boolean" => Ty::Boolean,
            other => {
                bad.insert(format!("type:{other}"));
                scan_keys(obj, &[], bad);
                return None;
            }
        },
        Some(_) => {
            bad.insert("type:array".into());
            scan_keys(obj, &[], bad);
            return None;
        }
        None => {
            bad.insert("type:absent".into());
            scan_keys(obj, &[], bad);
            return None;
        }
    };
    let mut n = Node::blank(ty);
    let type_keys: &[&str] = match ty {
        Ty::Integer | Ty::Number => &["minimum", "maximum"],
        Ty::String => &["minLength", "maxLength"],
        Ty::Array => &["items", "minItems", "maxItems"],
        Ty::Object => &["properties", "required", "additionalProperties"],
        Ty::Boolean => &[],
    };
    scan_keys(obj, type_keys, bad);
    n.nullable = obj.get("nullable").and_then(Value::as_bool).unwrap_or(false);
    n.read_only = obj.get("readOnly").and_then(Value::as_bool).unwrap_or(false);
    if let Some(Value::Array(e)) = obj.get("enum") {
        n.enum_values = Some(e.clone());
    } else if obj.contains_key("enum") {
        bad.insert("enum:not-an-array".into());
    }
    if let Some(f) = obj.get("format") {
        match f.as_str() {
            Some(s) if format_ok(ty, s) => n.format = Some(s.to_string()),
            Some(s) => {
                bad.insert(format!("format:{s}"));
            }
            None => {
                bad.insert("format:not-a-string".into());
            }
        }
    }
    let int_of = |k: &str, bad: &mut BTreeSet<String>| -> Option<i64> {
        let x = obj.get(k)?;
        let r = x.as_i64().or_else(|| x.as_f64().filter(|f| f.fract() == 0.0 && f.abs() < 9.0e15).map(|f| f as i64));
        if r.is_none() {
            bad.insert(format!("{k}:non-integer"));
        }
        r
    };
    let usize_of = |k: &str, bad: &mut BTreeSet<String>| -> Option<usize> {
        let x = obj.get(k)?;
        let r = x.as_u64().and_then(|u| usize::try_from(u).ok());
        if r.is_none() {
            bad.insert(format!("{k}:invalid"));
        }
        r
    };
    match ty {
        Ty::Integer => {
            n.imin = int_of("minimum", bad);
            n.imax = int_of("maximum", bad);
        }
        Ty::Number => {
            n.fmin = obj.get("minimum").and_then(Value::as_f64);
            n.fmax = obj.get("maximum").and_then(Value::as_f64);
        }
        Ty::String => {
            n.min_len = usize_of("minLength", bad);
            n.max_len = usize_of("maxLength", bad);
        }
        Ty::Array => {
            n.min_items = usize_of("minItems", bad);
            n.max_items = usize_of("maxItems", bad);
            match obj.get("items") {
                Some(i) => n.items = parse_node(i, bad).map(Box::new),
                None => {
                    bad.insert("items:absent".into());
                }
            }
        }
        Ty::Object => {
            if let Some(p) = obj.get("properties") {
                match p.as_object() {
                    Some(props) => {
                        for (k, pv) in props {
                            if let Some(child) = parse_node(pv, bad) {
                                n.props.insert(k.clone(), child);
                            }
                        }
                    }
                    None => {
                        bad.insert("properties:not-an-object".into());
                    }
                }
            }
            if let Some(r) = obj.get("required") {
                match r.as_array() {
                    Some(a) => n.required = a.iter().filter_map(|x| x.as_str().map(str::to_string)).collect(),
                    None => {
                        bad.insert("required:not-an-array".into());
                    }
                }
            }
            match obj.get("additionalProperties") {
                None => {}
                Some(Value::Bool(b)) => n.additional = *b,
                Some(_) => {
                    bad.insert("additionalProperties:schema".into());
                }
            }
        }
        Ty::Boolean => {}
    }
    Some(n)
}

/// Parse a schema value; every unsupported keyword is collected before refusing.
pub fn parse_schema(v: &Value) -> Result<Node, VerifyError> {
    let mut bad = BTreeSet::new();
    let node = parse_node(v, &mut bad);
    match (node, bad.is_empty()) {
        (Some(n), true) => Ok(n),
        _ => Err(VerifyError::UnsupportedSchemaKeyword(bad.into_iter().collect())),
    }
}

/// Does `value` satisfy `node`? Used to check generator output and `Accepted` responses (I-14).
pub fn validates(node: &Node, value: &Value) -> bool {
    if value.is_null() {
        return node.nullable;
    }
    if let Some(e) = &node.enum_values {
        if !e.contains(value) {
            return false;
        }
    }
    match (node.ty, value) {
        (Ty::Boolean, Value::Bool(_)) => true,
        (Ty::Integer, Value::Number(n)) => match n.as_i64() {
            Some(i) => {
                let (lo, hi) = node.int_bounds();
                i >= lo && i <= hi
            }
            None => false,
        },
        (Ty::Number, Value::Number(n)) => match n.as_f64() {
            Some(f) => node.fmin.is_none_or(|m| f >= m) && node.fmax.is_none_or(|m| f <= m),
            None => false,
        },
        (Ty::String, Value::String(s)) => {
            let len = s.chars().count();
            node.min_len.is_none_or(|m| len >= m) && node.max_len.is_none_or(|m| len <= m)
        }
        (Ty::Array, Value::Array(a)) => {
            node.min_items.is_none_or(|m| a.len() >= m)
                && node.max_items.is_none_or(|m| a.len() <= m)
                && node.items.as_ref().is_none_or(|i| a.iter().all(|x| validates(i, x)))
        }
        (Ty::Object, Value::Object(o)) => {
            node.required.iter().all(|r| o.contains_key(r))
                && o.iter().all(|(k, x)| match node.props.get(k) {
                    Some(child) => validates(child, x),
                    None => node.additional,
                })
        }
        _ => false,
    }
}

fn decode_token(t: &str) -> String {
    t.replace("~1", "/").replace("~0", "~")
}

/// The route's request and success schemas, extracted from an OpenAPI document.
#[derive(Debug, Clone)]
pub struct RouteSchema {
    pub method: String,
    pub path: String,
    /// Media types the spec declares for the request body.
    pub media_types: Vec<String>,
    pub request: Node,
    /// The first 2xx JSON response schema, when one is declared.
    pub success: Option<Node>,
}

impl RouteSchema {
    /// `spec` is the OpenAPI document as JSON (YAML is not read here). The caller has already checked
    /// that `sha256(spec) == openapi_spec_sha256`.
    pub fn from_spec(spec: &[u8], method: &str, path: &str) -> Result<RouteSchema, VerifyError> {
        let doc = graft_ir::parse_strict(spec).map_err(|e| VerifyError::BadRequest(format!("openapi spec: {e}")));
        // Specs are larger than IRs; fall back to plain serde_json when the IR limits reject it.
        let doc: Value = match doc {
            Ok(v) => v,
            Err(_) => serde_json::from_slice(spec).map_err(|e| VerifyError::BadRequest(format!("openapi spec: {e}")))?,
        };
        let op = doc
            .get("paths")
            .and_then(|p| p.get(path))
            .and_then(|p| p.get(method.to_ascii_lowercase()))
            .ok_or(VerifyError::ScopeMismatch("the route is not in the OpenAPI spec"))?;
        let content = op
            .get("requestBody")
            .and_then(|b| b.get("content"))
            .and_then(Value::as_object)
            .ok_or(VerifyError::ScopeMismatch("the route has no request body in the OpenAPI spec"))?;
        let mut media_types = Vec::new();
        let mut request = None;
        let mut bad: BTreeSet<String> = BTreeSet::new();
        for (mt, body) in content {
            let essence = mt.split(';').next().unwrap_or("").trim().to_ascii_lowercase();
            if !(essence == "application/json" || essence.ends_with("+json")) {
                continue;
            }
            media_types.push(essence);
            match body.get("schema") {
                Some(s) => {
                    let mut local = BTreeSet::new();
                    let node = parse_node(s, &mut local);
                    bad.extend(local);
                    if request.is_none() {
                        request = node;
                    }
                }
                None => {
                    bad.insert("schema:absent".into());
                }
            }
        }
        let mut success = None;
        if let Some(Value::Object(resps)) = op.get("responses") {
            for (code, r) in resps {
                if code.starts_with('2') {
                    if let Some(s) = r.get("content").and_then(|c| c.get("application/json")).and_then(|c| c.get("schema")) {
                        let mut local = BTreeSet::new();
                        let node = parse_node(s, &mut local);
                        bad.extend(local);
                        if success.is_none() {
                            success = node;
                        }
                    }
                }
            }
        }
        if !bad.is_empty() {
            return Err(VerifyError::UnsupportedSchemaKeyword(bad.into_iter().collect()));
        }
        let request = request.ok_or(VerifyError::ScopeMismatch("the route has no JSON request schema"))?;
        media_types.sort();
        media_types.dedup();
        Ok(RouteSchema { method: method.to_string(), path: path.to_string(), media_types, request, success })
    }

    pub fn node_at(&self, pointer: &str) -> Option<&Node> {
        let rest = pointer.strip_prefix('/')?;
        let mut cur = &self.request;
        for tok in rest.split('/') {
            let tok = decode_token(tok);
            cur = cur.props.get(&tok)?;
        }
        Some(cur)
    }

    /// The `int_from_lexical` range rule at a pointer, from the schema.
    pub fn int_rule(&self, pointer: &str) -> Option<IntRule> {
        let n = self.node_at(pointer)?;
        if n.ty != Ty::Integer {
            return None;
        }
        let (min, max) = n.int_bounds();
        Some(IntRule { min, max, int64_exact: false })
    }

    /// Names of response properties that vary between two runs by design (`readOnly`, date-time, uuid).
    pub fn volatile_response_keys(&self) -> BTreeSet<String> {
        fn walk(n: &Node, out: &mut BTreeSet<String>) {
            for (k, c) in &n.props {
                if c.read_only || matches!(c.format.as_deref(), Some("date-time") | Some("uuid")) {
                    out.insert(k.clone());
                }
                walk(c, out);
            }
            if let Some(i) = &n.items {
                walk(i, out);
            }
        }
        let mut out = BTreeSet::new();
        if let Some(s) = &self.success {
            walk(s, &mut out);
        }
        walk(&self.request, &mut out);
        out
    }
}

impl SchemaOracle for RouteSchema {
    fn json_type_at(&self, route: &RouteScope, json_pointer: &str) -> Option<JsonType> {
        if route.method.to_string() != self.method || route.path.as_str() != self.path {
            return None;
        }
        let n = self.node_at(json_pointer)?;
        Some(match n.ty {
            Ty::Integer => JsonType::Integer,
            Ty::Number => JsonType::Number,
            Ty::String => JsonType::String,
            Ty::Boolean => JsonType::Boolean,
            Ty::Object => JsonType::Object,
            Ty::Array => JsonType::Array,
        })
    }
}
