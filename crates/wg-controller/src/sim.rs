//! A simulated Envoy (admin, ECDS, canaries) and backend (retire probe) for host tests and `make demo`
//! without Docker. It models what the controller observes: pushes take effect after a delay, every worker
//! bumps `wg.on_configure`, `/config_dump` shows the applied version, canaries answer according to the
//! applied mode, counters can reset, the runtime guard can be flipped.
//!
//! It is a model. Readiness deltas, stat names and config_dump shape on a real Envoy are `[VERIFY-BUILD]`.

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use serde_json::{json, Value};

use crate::canary::{CanaryClient, CanaryKind, CanaryResponse, CanaryTarget};
use crate::controller::RetireProbe;
use crate::ecds::{resource_name, EcdsResource, EcdsSink};
use crate::envoy::{EnvoyAdmin, StatNames, RUNTIME_GUARD};
use crate::types::Mode;
use graft_ir::Tier;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Behavior {
    /// Answer as a correct graft would.
    Model,
    Fail,
    /// The canary could not be sent (timeout, connection refused).
    Unreachable,
}

#[derive(Debug, Clone)]
pub struct SimEnvoy {
    pub now_ms: u64,
    pub workers: u64,
    pub ready_delay_ms: u64,
    pub never_ready: bool,
    pub fail_push: bool,
    pub admin_down: bool,
    pub names: StatNames,
    pub stats: BTreeMap<String, u64>,
    pub runtime: BTreeMap<String, String>,
    pub base_config_dump: Value,
    pub applied: Option<EcdsResource>,
    pending: VecDeque<(u64, EcdsResource)>,
    pub pushes: Vec<(u64, EcdsResource)>,
    /// One-shot behaviors per canary kind, consumed in order; `Model` when empty.
    pub canary_script: BTreeMap<CanaryKind, VecDeque<Behavior>>,
    /// Persistent behavior per canary kind (after the script is used up).
    pub canary_default: BTreeMap<CanaryKind, Behavior>,
    pub canaries: Vec<(u64, CanaryKind, Mode)>,
    pub backend_fixed: bool,
    /// One-shot answers for retire probes, one per probe call, before `backend_fixed` applies.
    pub probe_script: VecDeque<bool>,
    pub probes: Vec<(String, String, Vec<u8>)>,
    pub runtime_modifications: Vec<(String, String)>,
    /// Runtime keys whose `/runtime_modify` fails (to test a half-applied weight flip).
    pub runtime_modify_fail: BTreeSet<String>,
    /// The graft IR's media types, in IR order (selects the healthy counter in `observe_traffic`).
    pub media_types: Vec<String>,
}

impl SimEnvoy {
    pub fn new(now_ms: u64) -> SimEnvoy {
        let names = StatNames::default();
        let mut stats = BTreeMap::new();
        for n in names.counters() {
            stats.insert(n.to_string(), 0);
        }
        stats.insert(names.uptime.clone(), 1);
        SimEnvoy {
            now_ms,
            workers: 2,
            ready_delay_ms: 30,
            never_ready: false,
            fail_push: false,
            admin_down: false,
            names,
            stats,
            runtime: BTreeMap::new(),
            base_config_dump: base_config_dump(),
            applied: None,
            pending: VecDeque::new(),
            pushes: Vec::new(),
            canary_script: BTreeMap::new(),
            canary_default: BTreeMap::new(),
            canaries: Vec::new(),
            backend_fixed: false,
            probe_script: VecDeque::new(),
            probes: Vec::new(),
            runtime_modifications: Vec::new(),
            runtime_modify_fail: BTreeSet::new(),
            media_types: vec!["application/json".to_string()],
        }
    }

    pub fn set_now(&mut self, now_ms: u64) {
        let dt = now_ms.saturating_sub(self.now_ms);
        self.now_ms = now_ms;
        if let Some(u) = self.stats.get_mut(&self.names.uptime) {
            *u = u.saturating_add(dt / 1000);
        }
        while self.pending.front().is_some_and(|(due, _)| *due <= now_ms) {
            if let Some((_, r)) = self.pending.pop_front() {
                if let Some(c) = self.stats.get_mut(&self.names.on_configure) {
                    *c = c.saturating_add(self.workers);
                }
                self.applied = Some(r);
            }
        }
    }

    pub fn bump(&mut self, name: &str, by: u64) {
        let e = self.stats.entry(name.to_string()).or_insert(0);
        *e = e.saturating_add(by);
    }

    /// Envoy restarted: every counter starts again at 0 and uptime drops.
    pub fn restart(&mut self) {
        for v in self.stats.values_mut() {
            *v = 0;
        }
        self.stats.insert(self.names.uptime.clone(), 0);
    }

    pub fn set_guard(&mut self, value: &str) {
        self.runtime.insert(RUNTIME_GUARD.to_string(), value.to_string());
    }

    pub fn script(&mut self, kind: CanaryKind, b: Behavior, times: usize) {
        let q = self.canary_script.entry(kind).or_default();
        for _ in 0..times {
            q.push_back(b);
        }
    }

    /// Simulate one dry-run second of traffic: `n` requests of which `act` the graft would act on. `media` is
    /// looked up in `media_types` (the IR's list) to pick the `wg.healthy_mt_*` counter, as the interpreter does.
    pub fn observe_traffic(&mut self, _method: &str, media: &str, n: u64, act: u64, vetoes: u64, undetermined: u64) {
        let names = self.names.clone();
        self.bump(&names.requests_seen, n);
        self.bump(&names.would_act_decided, act);
        self.bump(&names.vetoes, vetoes);
        self.bump(&names.undetermined, undetermined);
        let healthy = n.saturating_sub(act).saturating_sub(undetermined);
        self.bump(&names.accepted_not_acted, healthy);
        let declared: Vec<&str> = self.media_types.iter().map(String::as_str).collect();
        if let Some(h) = names.healthy_for(&declared, media) {
            self.bump(&h, healthy);
        }
        self.bump(&names.decisions, n);
        // Upstream requests follow the retire weights of the route (all to backend_buggy before a flip).
        let (buggy, fixed) = self.retire_split("items_post");
        let to_fixed = n.saturating_mul(fixed).checked_div(buggy.saturating_add(fixed)).unwrap_or(0);
        self.bump(&names.upstream_rq, n.saturating_sub(to_fixed));
        self.bump(&names.upstream_rq_fixed, to_fixed);
    }

    /// Client traffic of one second as Envoy's KPI virtual clusters count it: requests and 2xx answers of the
    /// affected and the unaffected cohort.
    pub fn cohort_traffic(&mut self, affected: u64, affected_2xx: u64, unaffected: u64, unaffected_2xx: u64) {
        let names = self.names.clone();
        self.bump(&names.kpi_affected_total, affected);
        self.bump(&names.kpi_affected_2xx, affected_2xx);
        self.bump(&names.kpi_unaffected_total, unaffected);
        self.bump(&names.kpi_unaffected_2xx, unaffected_2xx);
    }

    /// The `(backend_buggy, backend_fixed)` weights of a route's weighted clusters, as Envoy reads them from
    /// the runtime keys `wg.retire.<route_id>.<cluster>` (template defaults 100 and 0).
    pub fn retire_split(&self, route_id: &str) -> (u64, u64) {
        let w = |cluster: &str, default: u64| {
            self.runtime.get(&format!("wg.retire.{route_id}.{cluster}")).and_then(|v| v.trim().parse::<u64>().ok()).unwrap_or(default)
        };
        (w(crate::envoy::CLUSTER_BUGGY, 100), w(crate::envoy::CLUSTER_FIXED, 0))
    }

    pub fn config_dump_value(&self) -> Value {
        let mut v = self.base_config_dump.clone();
        if let (Some(r), Some(Value::Array(configs))) = (&self.applied, v.get_mut("configs")) {
            configs.push(json!({
                "@type": "type.googleapis.com/envoy.admin.v3.EcdsConfigDump",
                "ecds_filters": [{
                    "version_info": r.version_info,
                    "ecds_filter": r.typed_extension_config(),
                    "last_updated": "2026-12-03T00:00:00Z",
                }],
            }));
        }
        v
    }

    pub fn applied_mode(&self) -> Option<Mode> {
        self.applied.as_ref().map(|r| r.mode)
    }
}

/// A static config dump: listener, route with weighted clusters and the tap. Stands in for the template.
pub fn base_config_dump() -> Value {
    json!({"configs": [
        {"@type": "type.googleapis.com/envoy.admin.v3.BootstrapConfigDump", "bootstrap": {"node": {"id": "envoy-live", "cluster": "sandbox-room-1"}}},
        {"@type": "type.googleapis.com/envoy.admin.v3.ListenersConfigDump", "static_listeners": [{"listener": {"name": "ingress_http", "address": {"socket_address": {"address": "0.0.0.0", "port_value": 8080}}}, "last_updated": "2026-12-01T00:00:00Z"}]},
        {"@type": "type.googleapis.com/envoy.admin.v3.RoutesConfigDump", "static_route_configs": [{"route_config": {"name": "local", "virtual_hosts": [{"name": "api", "domains": ["*"], "routes": [{"match": {"path": "/api/v1/items"}, "route": {"weighted_clusters": {"runtime_key_prefix": "wg.retire.items_post", "clusters": [{"name": "backend_buggy", "weight": 100}, {"name": "backend_fixed", "weight": 0}]}}}]}]}}]},
    ]})
}

impl EnvoyAdmin for SimEnvoy {
    fn stats(&mut self) -> Result<BTreeMap<String, u64>, String> {
        if self.admin_down {
            return Err("admin socket unreachable".into());
        }
        let now = self.now_ms;
        self.set_now(now);
        Ok(self.stats.clone())
    }

    fn config_dump(&mut self) -> Result<Value, String> {
        if self.admin_down {
            return Err("admin socket unreachable".into());
        }
        let now = self.now_ms;
        self.set_now(now);
        Ok(self.config_dump_value())
    }

    fn runtime(&mut self) -> Result<Value, String> {
        if self.admin_down {
            return Err("admin socket unreachable".into());
        }
        let entries: serde_json::Map<String, Value> = self.runtime.iter().map(|(k, v)| (k.clone(), json!({"final_value": v, "layer_values": [v]}))).collect();
        Ok(json!({"layers": ["static", "admin"], "entries": entries}))
    }

    fn runtime_modify(&mut self, key: &str, value: &str) -> Result<(), String> {
        if self.admin_down {
            return Err("admin socket unreachable".into());
        }
        if self.runtime_modify_fail.contains(key) {
            return Err(format!("runtime_modify {key} refused"));
        }
        self.runtime.insert(key.to_string(), value.to_string());
        self.runtime_modifications.push((key.to_string(), value.to_string()));
        Ok(())
    }
}

impl EcdsSink for SimEnvoy {
    fn push(&mut self, r: &EcdsResource) -> Result<(), String> {
        if self.fail_push {
            return Err("ECDS push refused".into());
        }
        if r.version_info.is_empty() || resource_name(&r.slot_id).is_empty() {
            return Err("bad resource".into());
        }
        self.pushes.push((self.now_ms, r.clone()));
        if !self.never_ready {
            self.pending.push_back((self.now_ms.saturating_add(self.ready_delay_ms), r.clone()));
        }
        Ok(())
    }
}

impl CanaryClient for SimEnvoy {
    fn send(&mut self, kind: CanaryKind, t: &CanaryTarget) -> Result<CanaryResponse, String> {
        let b = self
            .canary_script
            .get_mut(&kind)
            .and_then(VecDeque::pop_front)
            .unwrap_or_else(|| self.canary_default.get(&kind).copied().unwrap_or(Behavior::Model));
        let mode = self.applied_mode().unwrap_or(Mode::Off);
        self.canaries.push((self.now_ms, kind, mode));
        let good = match (kind, t.tier, mode) {
            (CanaryKind::Drift, Tier::Normalize, Mode::Enforce) => CanaryResponse { status: 201, matches_reference: false, accepted: true, local_reply: false },
            (CanaryKind::Drift, Tier::Block, Mode::Enforce) => CanaryResponse { status: t.trigger_status.unwrap_or(400), matches_reference: false, accepted: false, local_reply: true },
            (CanaryKind::Drift, _, _) => CanaryResponse { status: 422, matches_reference: true, accepted: false, local_reply: false },
            _ => CanaryResponse { status: 201, matches_reference: true, accepted: true, local_reply: false },
        };
        match b {
            Behavior::Model => Ok(good),
            Behavior::Unreachable => Err("canary timed out".into()),
            Behavior::Fail => Ok(match kind {
                CanaryKind::Drift if t.tier == Tier::Normalize && mode == Mode::Enforce => CanaryResponse { status: 422, matches_reference: false, accepted: false, local_reply: false },
                CanaryKind::Drift => CanaryResponse { status: 201, matches_reference: false, accepted: true, local_reply: false },
                _ => CanaryResponse { status: 500, matches_reference: false, accepted: false, local_reply: false },
            }),
        }
    }
}

impl RetireProbe for SimEnvoy {
    fn probe_direct(&mut self, method: &str, path: &str, _media_type: &str, body: &[u8]) -> Result<bool, String> {
        self.probes.push((method.to_string(), path.to_string(), body.to_vec()));
        if let Some(b) = self.probe_script.pop_front() {
            return Ok(b);
        }
        // The unfixed backend rejects a quoted integer; the fixed one accepts both.
        Ok(self.backend_fixed || !has_quoted_int(&String::from_utf8_lossy(body)))
    }
}

/// Does the JSON text contain `:"<digits>"`?
pub fn has_quoted_int(s: &str) -> bool {
    s.match_indices(":\"").any(|(i, _)| {
        let rest = s.get(i + 2..).unwrap_or("");
        let digits = rest.bytes().take_while(|b| b.is_ascii_digit() || *b == b'-').count();
        digits > 0 && rest.as_bytes().get(digits) == Some(&b'"')
    })
}
