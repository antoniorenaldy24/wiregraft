//! The Envoy admin interface as the controller uses it (over a Unix socket in the container, §4.1):
//! stats, `/config_dump`, `/runtime` and `/runtime_modify`.

use std::collections::BTreeMap;

use serde_json::Value;

/// The runtime guard that must not be false (§7.1, check 8).
pub const RUNTIME_GUARD: &str = "envoy.reloadable_features.filter_manager_forward_added_data_on_continue";

pub trait EnvoyAdmin {
    /// Counter and gauge values by name (`/stats?format=json`).
    fn stats(&mut self) -> Result<BTreeMap<String, u64>, String>;
    fn config_dump(&mut self) -> Result<Value, String>;
    fn runtime(&mut self) -> Result<Value, String>;
    fn runtime_modify(&mut self, key: &str, value: &str) -> Result<(), String>;
}

/// `/stats?format=json` → name → value. Histograms and non-integer values are skipped.
pub fn parse_stats_json(v: &Value) -> BTreeMap<String, u64> {
    let mut out = BTreeMap::new();
    for s in v.get("stats").and_then(Value::as_array).map(Vec::as_slice).unwrap_or(&[]) {
        if let (Some(name), Some(value)) = (s.get("name").and_then(Value::as_str), s.get("value").and_then(Value::as_u64)) {
            out.insert(name.to_string(), value);
        }
    }
    out
}

/// Check 8: the guard is absent (Envoy default true) or not `false`.
pub fn runtime_guard_ok(runtime: &Value) -> Result<(), String> {
    let entry = runtime.get("entries").and_then(|e| e.get(RUNTIME_GUARD));
    match entry.and_then(|e| e.get("final_value")).and_then(Value::as_str) {
        Some(v) if v.trim().eq_ignore_ascii_case("false") => Err(format!("{RUNTIME_GUARD} is false")),
        _ => Ok(()),
    }
}

fn is_ecds_dump(v: &Value) -> bool {
    v.get("@type").and_then(Value::as_str).is_some_and(|t| t.ends_with("EcdsConfigDump"))
}

fn strip_volatile(v: &Value) -> Value {
    match v {
        Value::Object(m) => {
            let mut out = serde_json::Map::new();
            for (k, x) in m {
                if matches!(k.as_str(), "last_updated" | "version_info") {
                    continue;
                }
                out.insert(k.clone(), strip_volatile(x));
            }
            Value::Object(out)
        }
        Value::Array(a) => Value::Array(a.iter().filter(|x| !is_ecds_dump(x)).map(strip_volatile).collect()),
        other => other.clone(),
    }
}

/// `envoy_effective_config_sha256`: the canonical hash of `/config_dump` without the ECDS graft slot
/// (it changes with every push) and without `version_info`/`last_updated` timestamps.
/// `[VERIFY-BUILD: confirm the volatile field list against a live config_dump in GO-14]`.
pub fn effective_config_sha256(config_dump: &Value) -> Result<String, String> {
    crate::canon::canonical_sha256(&strip_volatile(config_dump))
}

/// Does the ECDS part of the config dump show `version_info` for the slot resource?
pub fn config_dump_has_version(config_dump: &Value, resource_name: &str, version_info: &str) -> bool {
    fn walk(v: &Value, name: &str, ver: &str, inside_ecds: bool, depth: u32) -> bool {
        if depth > 64 {
            return false;
        }
        match v {
            Value::Object(m) => {
                let ecds = inside_ecds || is_ecds_dump(v);
                if ecds && m.get("version_info").and_then(Value::as_str) == Some(ver) {
                    let text = serde_json::to_string(v).unwrap_or_default();
                    if text.contains(&format!("\"{name}\"")) {
                        return true;
                    }
                }
                m.values().any(|x| walk(x, name, ver, ecds, depth + 1))
            }
            Value::Array(a) => a.iter().any(|x| walk(x, name, ver, inside_ecds, depth + 1)),
            _ => false,
        }
    }
    walk(config_dump, resource_name, version_info, false, 0)
}

/// Stat names the controller reads. The defaults follow Envoy's `wasmcustom.` prefix for metrics a Wasm
/// plugin defines `[VERIFY-BUILD: match the names wg-normalize/wg-block define, GO-14 S14]`.
#[derive(Debug, Clone)]
pub struct StatNames {
    pub on_configure: String,
    pub decisions: String,
    pub upstream_rq: String,
    pub requests_seen: String,
    pub would_act_decided: String,
    pub vetoes: String,
    pub accepted_not_acted: String,
    pub undetermined: String,
    pub aborted: String,
    /// Envoy-generated 5xx on the guarded route, marked `x-wiregraft-local`.
    pub local_5xx: String,
    /// VM traps, reloads and FAIL_OPEN skips.
    pub vm_failures: String,
    pub acted: String,
    pub acted_upstream_rejected: String,
    /// Process uptime: a decrease means Envoy restarted and every counter reset.
    pub uptime: String,
}

impl Default for StatNames {
    fn default() -> Self {
        let w = |n: &str| format!("wasmcustom.wg.{n}");
        StatNames {
            on_configure: w("on_configure"),
            decisions: w("decisions"),
            upstream_rq: "cluster.backend.upstream_rq_total".into(),
            requests_seen: w("observe.requests_seen"),
            would_act_decided: w("observe.would_act_decided"),
            vetoes: w("observe.vetoes"),
            accepted_not_acted: w("observe.accepted_not_acted"),
            undetermined: w("observe.undetermined"),
            aborted: w("observe.aborted"),
            local_5xx: w("local_5xx"),
            vm_failures: w("vm_failures"),
            acted: w("acted"),
            acted_upstream_rejected: w("acted_upstream_rejected"),
            uptime: "server.uptime".into(),
        }
    }
}

impl StatNames {
    /// Healthy requests per scope: `wasmcustom.wg.observe.healthy.<METHOD>.<media type>`.
    pub fn healthy(&self, method: &str, media_type: &str) -> String {
        format!("wasmcustom.wg.observe.healthy.{method}.{media_type}")
    }

    /// Counters latched and reset-corrected (everything except the uptime gauge).
    pub fn counters(&self) -> Vec<&str> {
        vec![
            &self.on_configure,
            &self.decisions,
            &self.upstream_rq,
            &self.requests_seen,
            &self.would_act_decided,
            &self.vetoes,
            &self.accepted_not_acted,
            &self.undetermined,
            &self.aborted,
            &self.local_5xx,
            &self.vm_failures,
            &self.acted,
            &self.acted_upstream_rejected,
        ]
    }
}
