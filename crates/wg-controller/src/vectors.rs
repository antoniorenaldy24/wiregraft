//! Request bodies for canaries (§6.7) and the retire probe (§8.8), built from the route's sample body and
//! the graft's pointers. Deterministic; no request text from traffic is used.

use graft_ir::{Tier, BLOCK_TABLE};
use serde_json::{json, Value};

use crate::types::RouteEntry;

/// Pointers the graft declares (transforms for Normalize, the trigger pointer for Block).
pub fn graft_pointers(ir: &Value) -> Vec<String> {
    let mut out: Vec<String> = ir
        .get("transforms")
        .and_then(Value::as_array)
        .map(|a| a.iter().filter_map(|t| t.get("json_pointer").and_then(Value::as_str).map(str::to_string)).collect())
        .unwrap_or_default();
    if let Some(p) = ir.pointer("/trigger/json_pointer").and_then(Value::as_str) {
        out.push(p.to_string());
    }
    out
}

fn set(doc: &mut Value, pointer: &str, v: Value) {
    let Some(rest) = pointer.strip_prefix('/') else { return };
    let tokens: Vec<String> = rest.split('/').map(|t| t.replace("~1", "/").replace("~0", "~")).collect();
    let mut cur = doc;
    for (i, t) in tokens.iter().enumerate() {
        if !cur.is_object() {
            *cur = json!({});
        }
        let Value::Object(m) = cur else { return };
        if i + 1 == tokens.len() {
            m.insert(t.clone(), v);
            return;
        }
        cur = m.entry(t.clone()).or_insert_with(|| json!({}));
    }
}

/// A value inside the schema's range, close to 25.
pub fn probe_value(route: &RouteEntry, pointer: &str) -> i64 {
    match route.schema.int_rule(pointer) {
        Some(r) => 25i64.clamp(r.min, r.max),
        None => 25,
    }
}

/// The two retire vectors: the field as an integer and as a quoted integer.
pub fn retire_vectors(route: &RouteEntry, pointers: &[String]) -> (Vec<u8>, Vec<u8>) {
    let mut a = route.sample_body.clone();
    let mut b = route.sample_body.clone();
    for p in pointers {
        let n = probe_value(route, p);
        set(&mut a, p, json!(n));
        set(&mut b, p, json!(n.to_string()));
    }
    (serde_json::to_vec(&a).unwrap_or_default(), serde_json::to_vec(&b).unwrap_or_default())
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CanaryBodies {
    pub healthy: Vec<u8>,
    pub drift: Vec<u8>,
    pub drift_headers: Vec<(String, String)>,
    pub near_miss: Vec<u8>,
    pub trigger_status: Option<u16>,
}

pub fn trigger_status(ir: &Value) -> Option<u16> {
    let kind = ir.pointer("/trigger/kind").and_then(Value::as_str)?;
    BLOCK_TABLE
        .iter()
        .find(|e| serde_json::to_value(e.kind).ok().and_then(|k| k.as_str().map(|x| x == kind)).unwrap_or(false))
        .map(|e| e.status)
}

pub fn canary_bodies(route: &RouteEntry, ir: &Value, tier: Tier) -> CanaryBodies {
    let pointers = graft_pointers(ir);
    let (healthy, drift_int) = retire_vectors(route, &pointers);
    if tier != Tier::Block {
        let mut near = route.sample_body.clone();
        for p in &pointers {
            // A leading zero is not a canonical integer: the graft must leave it alone.
            set(&mut near, p, json!(format!("0{}", probe_value(route, p))));
        }
        return CanaryBodies {
            healthy,
            drift: drift_int,
            drift_headers: Vec::new(),
            near_miss: serde_json::to_vec(&near).unwrap_or_default(),
            trigger_status: None,
        };
    }
    let limit = ir.pointer("/trigger/limit").and_then(Value::as_u64).unwrap_or(1);
    let mut drift_headers = Vec::new();
    let (drift, near_miss) = match ir.pointer("/trigger/kind").and_then(Value::as_str).unwrap_or("") {
        "invalid_utf8" => (b"{\"a\":\"\xff\"}".to_vec(), "{\"a\":\"\u{e9}\"}".as_bytes().to_vec()),
        "json_syntax_error" => (b"{\"a\":".to_vec(), b"{\"a\": 1}".to_vec()),
        "string_contains_nul" => {
            let p = pointers.first().cloned().unwrap_or_default();
            let mut d = route.sample_body.clone();
            set(&mut d, &p, json!("a\u{0}b"));
            let mut n = route.sample_body.clone();
            set(&mut n, &p, json!("a\\u0000b"));
            (serde_json::to_vec(&d).unwrap_or_default(), serde_json::to_vec(&n).unwrap_or_default())
        }
        "json_depth_exceeds" => {
            let l = usize::try_from(limit).unwrap_or(1).min(4096);
            (format!("{}1{}", "[".repeat(l + 1), "]".repeat(l + 1)).into_bytes(), format!("{}1{}", "[".repeat(l), "]".repeat(l)).into_bytes())
        }
        "body_exceeds" => {
            let l = usize::try_from(limit).unwrap_or(1).min(1 << 20);
            let mut d = healthy.clone();
            d.resize(l + 1, b' ');
            let mut n = healthy.clone();
            if n.len() < l {
                n.resize(l, b' ');
            }
            (d, n)
        }
        "unsupported_content_encoding" => {
            drift_headers.push(("content-encoding".into(), "gzip".into()));
            (healthy.clone(), healthy.clone())
        }
        _ => (healthy.clone(), healthy.clone()),
    };
    CanaryBodies { healthy, drift, drift_headers, near_miss, trigger_status: trigger_status(ir) }
}
