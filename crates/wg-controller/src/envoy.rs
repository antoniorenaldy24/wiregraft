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
                // `node.extensions` is the binary's extension registry, listed in an order that differs between
                // two processes of the same image (seen on the GO-14 pin, 1.39.1). It is not configuration, and
                // the certificate pins the image itself (`runtime.envoy_image_digest`).
                if k == "node" {
                    if let Value::Object(node) = x {
                        let kept: serde_json::Map<String, Value> = node.iter().filter(|(nk, _)| nk.as_str() != "extensions").map(|(nk, nv)| (nk.clone(), nv.clone())).collect();
                        out.insert(k.clone(), strip_volatile(&Value::Object(kept)));
                        continue;
                    }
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

/// Prefix Envoy gives the metrics a Wasm plugin defines (GO-14 S10 shows `wasmcustom.go14.calls`).
pub const WASM_CUSTOM_PREFIX: &str = "wasmcustom.";
/// Prefix of a signal no component emits yet: the name never matches a real stat, so it reads 0.
pub const UNSOURCED_PREFIX: &str = "unsourced.";

/// The upstream clusters of the guarded route (`deploy/envoy.yaml.tmpl`, weighted at retire).
pub const CLUSTER_BUGGY: &str = "backend_buggy";
pub const CLUSTER_FIXED: &str = "backend_fixed";

/// The virtual host of the guarded route and its KPI virtual clusters (`deploy/envoy.yaml.tmpl`). Virtual
/// clusters only produce stats; they never change routing. `wg_canary` matches first, so the controller's own
/// canaries are in neither cohort.
pub const VHOST: &str = "app";
pub const VCLUSTER_AFFECTED: &str = "wg_affected";
pub const VCLUSTER_UNAFFECTED: &str = "wg_unaffected";
pub const VCLUSTER_CANARY: &str = "wg_canary";

/// `vhost.<vhost>.vcluster.<vcluster>.<stat>`, Envoy's name for a virtual-cluster stat.
pub fn vcluster_stat(vcluster: &str, stat: &str) -> String {
    format!("vhost.{VHOST}.vcluster.{vcluster}.{stat}")
}

/// `wasmcustom.wg.healthy_mt_{a,b,c,d}`: one per IR media type, as `wg.healthy_mt_*` in the interpreters.
const HEALTHY_SUFFIX: [&str; 4] = ["a", "b", "c", "d"];

/// Stat names the controller reads. Three sources, checked by `tests/plugin_contract.rs`:
/// - `wasmcustom.wg.*`: metrics `wg-normalize` and `wg-block` define (`metrics::ALL` in both crates);
/// - `cluster.<name>.*` and `server.uptime`: Envoy's own stats for the clusters in `deploy/envoy.yaml.tmpl`;
/// - `unsourced.*`: signals nothing emits yet `[VERIFY-BUILD: GO-14 S13]`. A Wasm VM cannot count its own
///   traps, and an Envoy-generated 5xx is not visible to the interpreter, so `local_5xx` and `vm_failures`
///   need an Envoy-side source; until one is configured they read 0 and the breaker relies on canaries and
///   on the coverage signal.
#[derive(Debug, Clone)]
pub struct StatNames {
    pub on_configure: String,
    pub decisions: String,
    /// Upstream requests of the guarded route: the sum over both weighted clusters (the split changes at retire).
    pub upstream_rq: String,
    pub upstream_rq_fixed: String,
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
    /// KPI cohorts (ui-console design §14.4): upstream requests and 2xx answers per virtual cluster. They feed
    /// the `kpi` field of events only, never a gate, so they are not in `counters()`.
    pub kpi_affected_total: String,
    pub kpi_affected_2xx: String,
    pub kpi_unaffected_total: String,
    pub kpi_unaffected_2xx: String,
}

impl Default for StatNames {
    fn default() -> Self {
        let w = |n: &str| format!("{WASM_CUSTOM_PREFIX}wg.{n}");
        let unsourced = |n: &str| format!("{UNSOURCED_PREFIX}wg.{n}");
        StatNames {
            on_configure: w("on_configure"),
            decisions: w("decisions"),
            upstream_rq: format!("cluster.{CLUSTER_BUGGY}.upstream_rq_total"),
            upstream_rq_fixed: format!("cluster.{CLUSTER_FIXED}.upstream_rq_total"),
            requests_seen: w("requests_seen"),
            // `wg.would_act` counts OBSERVE streams that were decided and would act (finalize, decided branch).
            would_act_decided: w("would_act"),
            vetoes: w("vetoes"),
            accepted_not_acted: w("accepted_not_acted"),
            undetermined: w("undetermined"),
            aborted: w("aborted"),
            local_5xx: unsourced("local_5xx"),
            vm_failures: unsourced("vm_failures"),
            acted: w("acted"),
            acted_upstream_rejected: w("acted_upstream_rejected"),
            uptime: "server.uptime".into(),
            kpi_affected_total: vcluster_stat(VCLUSTER_AFFECTED, "upstream_rq_total"),
            kpi_affected_2xx: vcluster_stat(VCLUSTER_AFFECTED, "upstream_rq_2xx"),
            kpi_unaffected_total: vcluster_stat(VCLUSTER_UNAFFECTED, "upstream_rq_total"),
            kpi_unaffected_2xx: vcluster_stat(VCLUSTER_UNAFFECTED, "upstream_rq_2xx"),
        }
    }
}

impl StatNames {
    /// Healthy (accepted, not acted) dry-run requests of the IR's media type number `index`.
    pub fn healthy(&self, index: usize) -> Option<String> {
        HEALTHY_SUFFIX.get(index).map(|s| format!("{WASM_CUSTOM_PREFIX}wg.healthy_mt_{s}"))
    }

    /// The healthy counter of `media_type` for a graft whose IR declares `ir_media_types` (in IR order, the
    /// order the interpreter matched against). `None` if the IR does not declare it.
    pub fn healthy_for(&self, ir_media_types: &[&str], media_type: &str) -> Option<String> {
        ir_media_types.iter().position(|m| m.eq_ignore_ascii_case(media_type)).and_then(|i| self.healthy(i))
    }

    /// Every healthy counter name.
    pub fn healthy_all(&self) -> Vec<String> {
        (0..HEALTHY_SUFFIX.len()).filter_map(|i| self.healthy(i)).collect()
    }

    /// Counters latched and reset-corrected (everything except the uptime gauge).
    pub fn counters(&self) -> Vec<&str> {
        vec![
            &self.on_configure,
            &self.decisions,
            &self.upstream_rq,
            &self.upstream_rq_fixed,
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

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn dump(extensions: Value, cluster: &str) -> Value {
        json!({"configs": [
            {"@type": "type.googleapis.com/envoy.admin.v3.BootstrapConfigDump", "bootstrap": {"node": {"id": "wiregraft-envoy", "cluster": "wiregraft", "extensions": extensions, "user_agent_name": "envoy"}}, "last_updated": "2026-12-04T05:51:43Z"},
            {"@type": "type.googleapis.com/envoy.admin.v3.ClustersConfigDump", "static_clusters": [{"cluster": {"name": cluster}, "last_updated": "2026-12-04T05:51:44Z"}]},
        ]})
    }

    #[test]
    fn the_extension_registry_order_does_not_change_the_effective_config() {
        let a = dump(json!([{"name": "auto", "category": "envoy.thrift_proxy.transports"}, {"name": "envoy.router", "category": "envoy.filters.http"}]), "backend_buggy");
        let b = dump(json!([{"name": "envoy.router", "category": "envoy.filters.http"}, {"name": "auto", "category": "envoy.thrift_proxy.transports"}]), "backend_buggy");
        assert_eq!(effective_config_sha256(&a).ok(), effective_config_sha256(&b).ok());
        // Everything else in the node and the configuration still counts.
        let other_cluster = dump(json!([]), "backend_other");
        assert_ne!(effective_config_sha256(&a).ok(), effective_config_sha256(&other_cluster).ok());
        let mut other_node = a.clone();
        other_node["configs"][0]["bootstrap"]["node"]["id"] = json!("someone-else");
        assert_ne!(effective_config_sha256(&a).ok(), effective_config_sha256(&other_node).ok());
    }
}
