//! The controller state machine (D3a): registration, activation with WORKERS_READY and rollback,
//! ungraft/unload, ADS reconnect, timers, stats, promotion, canaries and breaker, revocation watcher,
//! rooms, retire probe, tap ring and incident engine (tasks 3–8, 12, 13).
//!
//! Every effect on Envoy goes through `Plane` (admin, ECDS, canary client, retire probe) and every
//! method takes `now_ms`, so the whole machine runs on a host without Docker against `sim::SimEnvoy`.

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use graft_ir::{GraftIr, Tier};
use serde_json::{json, Value};
use wg_verifier::dsse::Envelope;

use crate::approval::{is_sandbox_audience, room_number, Approval, ApproverClass, NonceStore, Phase};
use crate::canary::{judge, Action, Breaker, CanaryClient, CanaryKind, CanaryTarget, TrioResult};
use crate::certs::{verify_graft_cert, InterpreterThresholds, VerifiedCert, VerifierAllowlist};
use crate::ecds::{self, EcdsResource, EcdsSink, WasmModule};
use crate::envoy::{config_dump_has_version, EnvoyAdmin, StatNames};
use crate::error::{gate as g, other, Reject};
use crate::events::{ActivationState, ActivationView, BreakerView, Event, EventLog, EventType, Label};
use crate::gate::{self, GateEnv, GatePass, GateRequest, RoomState};
use crate::incident::{candidate, graft_id as new_graft_id, EngineParams, Incident, IncidentEngine};
use crate::kpi::{Kpi, KpiTotals, KpiWindow};
use crate::ledger::{Ledger, Transition};
use crate::plugin::{passthrough_config, plugin_config, PluginContext};
use crate::policyfile::{Approvers, Revocations};
use crate::profile::{failure_policy, profile, FailurePolicy, Profile, ProfileName};
use crate::promotion::{self, Decision, SignedRecord, WindowCounts};
use crate::rpc::{Op, RpcRequest, RpcResponse};
use crate::stats::Scraper;
use crate::tap::{RawRing, TapReceiver};
use crate::time::utc_ms;
use crate::types::{Identity, IdentityKind, Mode, RouteEntry, AUTO_DEMO_APPROVER_ID};
use crate::vectors::{canary_bodies, graft_pointers, retire_vectors};

/// Sends a request straight to the fixed backend, not through the graft (§8.8).
pub trait RetireProbe {
    fn probe_direct(&mut self, method: &str, path: &str, media_type: &str, body: &[u8]) -> Result<bool, String>;
}

/// Everything the controller does to the data plane.
pub trait Plane: EnvoyAdmin + EcdsSink + CanaryClient + RetireProbe {}
impl<T: EnvoyAdmin + EcdsSink + CanaryClient + RetireProbe> Plane for T {}

/// D2 over its Unix socket.
pub trait VerifierClient {
    fn certify(&mut self, request: &Value) -> Result<Envelope, String>;
}

/// A pre-certified sandbox graft.
#[derive(Debug, Clone)]
pub struct CatalogEntry {
    /// The full IR, `graft_id` included.
    pub ir: Value,
    pub cert: Envelope,
}

#[derive(Debug, Clone)]
pub struct ControllerConfig {
    pub profile: ProfileName,
    /// The Envoy cluster this controller drives (`audience.envoy_cluster` of its certificates).
    pub audience: String,
    pub routes: Vec<RouteEntry>,
    pub verifier_keys: VerifierAllowlist,
    pub approvers: Approvers,
    pub revocations: Revocations,
    /// Module store: interpreters by hash. `wg-passthrough` must be present.
    pub modules: Vec<WasmModule>,
    pub interpreter_certs: Vec<Envelope>,
    pub interpreter_thresholds: InterpreterThresholds,
    pub catalog: Vec<CatalogEntry>,
    pub stat_names: StatNames,
    /// `wg.on_configure` increase that means every worker configured (GO-14 S7).
    pub on_configure_delta: u64,
    pub ready_timeout_ms: u64,
    pub retire_probe_interval_ms: u64,
    pub retire_k: u32,
    pub retire_canary_ms: u64,
    pub room_idle_ms: u64,
    pub ring_ttl_ms: u64,
    pub ring_max_entries: usize,
    pub ring_max_bytes: usize,
    pub engine: EngineParams,
    /// Alert when `acted_upstream_rejected / acted` reaches this (alert only).
    pub rejected_after_act_alert_per_mille: u64,
}

impl ControllerConfig {
    pub fn new(profile: ProfileName, audience: &str) -> ControllerConfig {
        ControllerConfig {
            profile,
            audience: audience.to_string(),
            routes: Vec::new(),
            verifier_keys: VerifierAllowlist::default(),
            approvers: Approvers::default(),
            revocations: Revocations::default(),
            modules: Vec::new(),
            interpreter_certs: Vec::new(),
            interpreter_thresholds: InterpreterThresholds::default(),
            catalog: Vec::new(),
            stat_names: StatNames::default(),
            on_configure_delta: 2,
            ready_timeout_ms: 2_000,
            retire_probe_interval_ms: 1_000,
            retire_k: 3,
            retire_canary_ms: 10_000,
            room_idle_ms: 15 * 60 * 1000,
            ring_ttl_ms: 15 * 60 * 1000,
            ring_max_entries: 2_000,
            ring_max_bytes: 64 << 20,
            engine: EngineParams::default(),
            rejected_after_act_alert_per_mille: 200,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum UnloadReason {
    Retired,
    Expired,
    Revoked,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GraftState {
    Certified,
    Observing,
    Enforcing,
    /// Ungrafted: the same module is loaded with `mode: OFF`.
    Off,
    Unloaded(UnloadReason),
}

impl GraftState {
    pub fn as_str(self) -> &'static str {
        match self {
            GraftState::Certified => "certified",
            GraftState::Observing => "observing",
            GraftState::Enforcing => "enforcing",
            GraftState::Off => "off",
            GraftState::Unloaded(UnloadReason::Retired) => "retired",
            GraftState::Unloaded(UnloadReason::Expired) => "expired",
            GraftState::Unloaded(UnloadReason::Revoked) => "revoked",
        }
    }

    pub fn loaded(self) -> bool {
        matches!(self, GraftState::Observing | GraftState::Enforcing | GraftState::Off)
    }
}

#[derive(Debug, Clone)]
pub struct ObserveWindow {
    pub start_ms: u64,
    pub baseline: BTreeMap<String, u64>,
    pub last_tick_ms: u64,
    pub last_note: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RetirePhase {
    Probing,
    Flipped,
}

#[derive(Debug, Clone)]
pub struct RetireState {
    pub phase: RetirePhase,
    pub consecutive: u32,
    pub last_probe_ms: Option<u64>,
    pub flipped_at_ms: Option<u64>,
    pub last_canary_ms: Option<u64>,
}

#[derive(Debug, Clone)]
pub struct GraftRecord {
    pub graft_id: String,
    pub ir: GraftIr,
    pub ir_value: Value,
    pub tier: Tier,
    pub cert: VerifiedCert,
    pub cert_env: Envelope,
    pub requested_by: Identity,
    pub room_session: Option<String>,
    pub catalog: bool,
    pub state: GraftState,
    pub mode: Mode,
    pub window: Option<ObserveWindow>,
    pub promotion: Option<SignedRecord>,
    pub vetoed: bool,
    pub breaker: Breaker,
    pub last_trio_ms: Option<u64>,
    pub approvers_used: BTreeSet<String>,
    pub a2_pending: BTreeSet<Identity>,
    pub interp_keyid: Option<String>,
    pub retire: Option<RetireState>,
    pub last_error: Option<String>,
    local_5xx: VecDeque<(u64, u64)>,
    last_cov: Option<(u64, u64, u64)>,
}

#[derive(Debug, Clone)]
pub struct Activation {
    pub graft_id: String,
    pub target: Mode,
    pub state: ActivationState,
    pub started_ms: u64,
    pub baseline_on_configure: u64,
    pub version_info: String,
    pub previous: Option<EcdsResource>,
    pub k: u64,
    pub n: u64,
    pub trio_due_ms: u64,
}

#[derive(Debug, Clone)]
pub struct SlotState {
    pub slot_id: String,
    /// The graft whose module is loaded (any mode). `None`: passthrough or nothing pushed yet.
    pub graft_id: Option<String>,
    pub current: Option<EcdsResource>,
    pub generation: u64,
    pub recovery_gen: u32,
    pub activation: Option<Activation>,
    pub last_repush_ms: Option<u64>,
}

/// One push the controller made, for status views and tests.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PushLog {
    pub at_ms: u64,
    pub resource: EcdsResource,
    pub why: &'static str,
}

pub struct Controller {
    cfg: ControllerConfig,
    profile: &'static Profile,
    ledger: Ledger,
    events: EventLog,
    grafts: BTreeMap<String, GraftRecord>,
    slots: BTreeMap<String, SlotState>,
    nonces: NonceStore,
    scraper: Scraper,
    rooms: BTreeMap<String, RoomState>,
    tap: TapReceiver,
    engine: IncidentEngine,
    incidents: Vec<Incident>,
    alerts: VecDeque<(u64, String)>,
    suspects: BTreeSet<String>,
    pushes: Vec<PushLog>,
    graft_counter: u64,
    last_scrape_values: BTreeMap<String, u64>,
    /// Two-cohort KPI samples, one per scrape (display data for events only).
    kpi: KpiWindow,
}

const MAX_ALERTS: usize = 200;
const MAX_PUSH_LOG: usize = 10_000;

/// Defense in depth for check 10: under `production` the interpreter thresholds are never below the defaults
/// (≥ 2 fuzzing CPU-hours; I-4, I-15 and I-16 required), whichever path built the configuration.
/// `live::apply_demo_fuzz_threshold` already refuses a relaxed value outside the `demo` profile.
fn check_production_thresholds(t: &InterpreterThresholds) -> Result<(), String> {
    let floor = InterpreterThresholds::default();
    let h = t.min_fuzz_cpu_hours;
    if !(h.is_finite() && h >= floor.min_fuzz_cpu_hours) {
        return Err(format!("production profile: min_fuzz_cpu_hours is {h}, it must be at least {}", floor.min_fuzz_cpu_hours));
    }
    if let Some(p) = floor.required_properties.iter().find(|p| !t.required_properties.contains(p)) {
        return Err(format!("production profile: interpreter property {p} must be required"));
    }
    Ok(())
}

fn label_for(catalog: bool) -> Label {
    if catalog {
        Label::Recorded
    } else {
        Label::Live
    }
}

impl Controller {
    pub fn new(cfg: ControllerConfig, ledger: Ledger) -> Result<Controller, String> {
        ledger.key().check_distinct(&cfg.verifier_keys)?;
        if !cfg.modules.iter().any(|m| m.name == "wg-passthrough") {
            return Err("the module store has no wg-passthrough".into());
        }
        if cfg.profile == ProfileName::Production {
            check_production_thresholds(&cfg.interpreter_thresholds)?;
        }
        let mut slots = BTreeMap::new();
        for r in &cfg.routes {
            slots.entry(r.slot_id.clone()).or_insert_with(|| SlotState {
                slot_id: r.slot_id.clone(),
                graft_id: None,
                current: None,
                generation: 0,
                recovery_gen: 0,
                activation: None,
                last_repush_ms: None,
            });
        }
        let ring = RawRing::new(cfg.ring_ttl_ms, cfg.ring_max_entries, cfg.ring_max_bytes);
        Ok(Controller {
            profile: profile(cfg.profile),
            engine: IncidentEngine::new(cfg.engine.clone()),
            cfg,
            ledger,
            events: EventLog::default(),
            grafts: BTreeMap::new(),
            slots,
            nonces: NonceStore::default(),
            scraper: Scraper::default(),
            rooms: BTreeMap::new(),
            tap: TapReceiver::new(ring),
            incidents: Vec::new(),
            alerts: VecDeque::new(),
            suspects: BTreeSet::new(),
            pushes: Vec::new(),
            graft_counter: 0,
            last_scrape_values: BTreeMap::new(),
            kpi: KpiWindow::default(),
        })
    }

    // ------------------------------------------------------------------ accessors

    pub fn profile(&self) -> &'static Profile {
        self.profile
    }
    pub fn config(&self) -> &ControllerConfig {
        &self.cfg
    }
    pub fn ledger(&self) -> &Ledger {
        &self.ledger
    }
    pub fn events(&self) -> &EventLog {
        &self.events
    }
    pub fn graft(&self, id: &str) -> Option<&GraftRecord> {
        self.grafts.get(id)
    }
    pub fn grafts(&self) -> impl Iterator<Item = &GraftRecord> {
        self.grafts.values()
    }
    pub fn slot(&self, id: &str) -> Option<&SlotState> {
        self.slots.get(id)
    }
    pub fn slots(&self) -> impl Iterator<Item = &SlotState> {
        self.slots.values()
    }
    pub fn pushes(&self) -> &[PushLog] {
        &self.pushes
    }
    pub fn alerts(&self) -> impl Iterator<Item = &(u64, String)> {
        self.alerts.iter()
    }
    pub fn suspects(&self) -> &BTreeSet<String> {
        &self.suspects
    }
    pub fn tap(&self) -> &TapReceiver {
        &self.tap
    }
    pub fn rooms(&self) -> &BTreeMap<String, RoomState> {
        &self.rooms
    }
    pub fn revocations(&self) -> &Revocations {
        &self.cfg.revocations
    }
    pub fn scraper(&self) -> &Scraper {
        &self.scraper
    }
    pub fn activation_in_progress(&self) -> bool {
        self.slots.values().any(|s| s.activation.is_some())
    }
    /// The two-cohort KPI over the last 10 s, as `observe_tick` and `canary` events carry it.
    pub fn kpi(&self) -> Option<Kpi> {
        self.kpi.current()
    }

    fn record_kpi(&mut self, now_ms: u64) {
        let n = &self.cfg.stat_names;
        let totals = KpiTotals {
            affected_total: self.scraper.total(&n.kpi_affected_total),
            affected_2xx: self.scraper.total(&n.kpi_affected_2xx),
            unaffected_total: self.scraper.total(&n.kpi_unaffected_total),
            unaffected_2xx: self.scraper.total(&n.kpi_unaffected_2xx),
        };
        self.kpi.record(now_ms, totals);
    }

    /// Register an additional keyed approver at run time (`make demo` ephemeral key, §4.4 rule 6).
    pub fn register_keyed(&mut self, k: crate::policyfile::KeyedApprover) {
        self.cfg.approvers.add_keyed(k);
    }

    fn alert(&mut self, now_ms: u64, m: String) {
        if self.alerts.len() >= MAX_ALERTS {
            self.alerts.pop_front();
        }
        self.alerts.push_back((now_ms, m));
    }

    fn emit(&mut self, now_ms: u64, e: Event) {
        if let Some(r) = e.room_session.clone() {
            // Every event carrying a room session resets that room's idle timer (§4.4 rule 4).
            if let Some(room) = self.rooms.get_mut(&r) {
                room.last_activity_ms = now_ms;
            }
        }
        self.events.push(now_ms, e);
    }

    fn record(&mut self, now_ms: u64, t: Transition, graft_id: Option<&str>, data: Value) {
        if let Err(e) = self.ledger.append(&utc_ms(now_ms), t, graft_id, data) {
            self.alert(now_ms, format!("LEDGER_WRITE_FAILED: {e}"));
        }
    }

    fn passthrough(&self) -> Option<WasmModule> {
        self.cfg.modules.iter().find(|m| m.name == "wg-passthrough").cloned()
    }

    fn route_for(&self, method: &str, path: &str) -> Option<&RouteEntry> {
        self.cfg.routes.iter().find(|r| r.matches(method, path))
    }

    fn slot_holders(&self) -> BTreeMap<String, String> {
        let mut m = BTreeMap::new();
        for s in self.slots.values() {
            if let Some(a) = &s.activation {
                m.insert(s.slot_id.clone(), a.graft_id.clone());
            } else if let Some(gid) = &s.graft_id {
                m.insert(s.slot_id.clone(), gid.clone());
            }
        }
        m
    }

    fn catalog_shas(&self) -> BTreeSet<String> {
        self.cfg
            .catalog
            .iter()
            .filter_map(|c| c.cert.payload_bytes().ok().map(|b| crate::canon::sha256_hex(&b)))
            .collect()
    }

    // ------------------------------------------------------------------ registration

    /// Register a certified graft (after `d1/verify` or from the sandbox catalog). The certificate must
    /// pass check 1 and cover this IR.
    pub fn register(&mut self, ir: &Value, cert: Envelope, requested_by: Identity, room: Option<&str>, catalog: bool, now_ms: u64) -> Result<String, Reject> {
        let typed = graft_ir::from_value(ir).map_err(|e| other::bad_request(format!("{}: {e}", e.code())))?;
        let vc = verify_graft_cert(&cert, &self.cfg.verifier_keys, &self.cfg.revocations, now_ms / 1000).map_err(g::cert_invalid)?;
        let sem = graft_ir::semantic_ir_sha256(&typed).map_err(|e| other::bad_request(e.to_string()))?;
        if sem != vc.semantic_ir_sha256 || ir.get("graft_id").and_then(Value::as_str) != Some(vc.graft_id.as_str()) {
            return Err(g::cert_invalid("the certificate does not cover this IR"));
        }
        if let Some(existing) = self.grafts.get(&vc.graft_id) {
            if existing.state.loaded() || self.slot_holders().values().any(|h| h == &vc.graft_id) {
                return Err(other::conflict("GRAFT_ACTIVE", format!("{} is loaded; ungraft or retire it first", vc.graft_id)));
            }
        }
        let id = vc.graft_id.clone();
        let tier = vc.tier;
        let cert_sha = vc.cert_sha256.clone();
        self.grafts.insert(
            id.clone(),
            GraftRecord {
                graft_id: id.clone(),
                ir: typed,
                ir_value: ir.clone(),
                tier,
                cert: vc,
                cert_env: cert,
                requested_by,
                room_session: room.map(str::to_string),
                catalog,
                state: GraftState::Certified,
                mode: Mode::Off,
                window: None,
                promotion: None,
                vetoed: false,
                breaker: Breaker::default(),
                last_trio_ms: None,
                approvers_used: BTreeSet::new(),
                a2_pending: BTreeSet::new(),
                interp_keyid: None,
                retire: None,
                last_error: None,
                local_5xx: VecDeque::new(),
                last_cov: None,
            },
        );
        self.record(now_ms, Transition::Certify, Some(&id), json!({"cert_sha256": cert_sha, "tier": tier.as_str(), "catalog": catalog}));
        let mut e = Event::new(EventType::Certified).graft(&id).room(room).label(label_for(catalog)).detail(json!({"cert_sha256": cert_sha}));
        e.tier = Some(tier.as_str());
        self.emit(now_ms, e);
        Ok(id)
    }

    // ------------------------------------------------------------------ Layer 2 + activation

    #[allow(clippy::too_many_arguments)] // one Layer 2 run: graft, mode, approval, identities, IR override, plane, clock
    fn gate_for(&self, graft_id: &str, mode: Mode, approval: &Approval, approver: &Identity, ir: Option<&GraftIr>, plane: &mut dyn Plane, now_ms: u64) -> Result<GatePass, Reject> {
        let rec = self.grafts.get(graft_id).ok_or_else(|| other::not_found(format!("no graft {graft_id}")))?;
        let runtime = plane.runtime();
        let config_dump = plane.config_dump();
        let holders = self.slot_holders();
        let catalog = self.catalog_shas();
        let req = GateRequest {
            mode,
            cert: &rec.cert_env,
            ir: ir.unwrap_or(&rec.ir),
            approval,
            approver,
            requester: &rec.requested_by,
            promotion: rec.promotion.as_ref(),
            graft_room: rec.room_session.as_deref(),
        };
        let env = GateEnv {
            now_s: now_ms / 1000,
            profile: self.profile,
            audience: &self.cfg.audience,
            allow: &self.cfg.verifier_keys,
            revocations: &self.cfg.revocations,
            approvers: &self.cfg.approvers,
            routes: &self.cfg.routes,
            slots: &holders,
            nonces: &self.nonces,
            catalog: &catalog,
            rooms: &self.rooms,
            interpreter_certs: &self.cfg.interpreter_certs,
            modules: &self.cfg.modules,
            thresholds: &self.cfg.interpreter_thresholds,
            runtime: &runtime,
            config_dump: &config_dump,
        };
        gate::run(&req, &env)
    }

    /// Run Layer 2 for `mode` with `approval`, then push. Returns 202 while WORKERS_READY is pending.
    pub fn activate(&mut self, graft_id: &str, approval: Approval, approver: Identity, plane: &mut dyn Plane, now_ms: u64) -> Result<Value, Reject> {
        let mode = approval.phase.mode();
        if self.grafts.get(graft_id).is_some_and(|r| matches!(r.state, GraftState::Unloaded(_))) {
            return Err(other::conflict("GRAFT_UNLOADED", "the graft was retired, expired or revoked; certify it again"));
        }
        if self.slots.values().any(|s| s.activation.as_ref().is_some_and(|a| a.graft_id == graft_id)) {
            return Err(other::conflict("ACTIVATION_IN_PROGRESS", "an activation of this graft is already in progress"));
        }
        let pass = self.gate_for(graft_id, mode, &approval, &approver, None, plane, now_ms)?;
        let approver_label = match approval.approver_class {
            ApproverClass::Keyed => Identity::new(IdentityKind::Keyed, &approval.approver_id),
            ApproverClass::AutoDemo => Identity::auto_demo(),
            ApproverClass::SandboxDemo => approver.clone(),
        };
        let forget_after = crate::time::parse_utc(&approval.ts).unwrap_or(0).saturating_add(self.profile.approval_ttl_s + gate::MAX_FUTURE_SKEW_S);
        let transition = if mode == Mode::Enforce { Transition::A2 } else { Transition::A1 };
        let room = self.grafts.get(graft_id).and_then(|r| r.room_session.clone());

        // Production A2 needs `a2_approvers` distinct keyed approvers [ROADMAP]; demo needs one.
        if mode == Mode::Enforce && self.profile.a2_approvers > 1 {
            let have = self.grafts.get_mut(graft_id).map(|r| {
                r.a2_pending.insert(approver_label.clone());
                r.a2_pending.len()
            });
            let have = have.unwrap_or(0) as u32;
            if have < self.profile.a2_approvers {
                self.nonces.consume(&approval.nonce, forget_after);
                self.record(now_ms, Transition::A2, Some(graft_id), json!({"approver": approver_label.label(), "approvals": have, "required": self.profile.a2_approvers}));
                return Ok(json!({"state": "awaiting_approver", "approvals": have, "required": self.profile.a2_approvers}));
            }
        }

        let version = self.push_graft(&pass, graft_id, mode, plane, now_ms, "activation")?;
        self.nonces.consume(&approval.nonce, forget_after);
        if let Some(r) = self.grafts.get_mut(graft_id) {
            r.approvers_used.insert(approver_label.label());
            r.interp_keyid = Some(pass.interpreter.keyid.clone());
            r.a2_pending.clear();
            r.last_error = None;
        }
        self.record(
            now_ms,
            transition,
            Some(graft_id),
            json!({"approver": approver_label.label(), "class": approval.approver_class.as_str(), "nonce": approval.nonce, "mode": mode.as_str(), "version_info": version}),
        );
        self.emit(now_ms, Event::new(EventType::Approved).graft(graft_id).room(room.as_deref()).mode(mode).detail(json!({"phase": approval.phase.as_str(), "class": approval.approver_class.as_str()})));
        let mut e = Event::new(EventType::Activation).graft(graft_id).room(room.as_deref()).mode(mode);
        e.activation = Some(ActivationView { state: ActivationState::Pushing, k: 0, n: self.cfg.on_configure_delta });
        self.emit(now_ms, e);
        Ok(json!({"state": "pushing", "version_info": version, "mode": mode.as_str()}))
    }

    fn build_graft_resource(&self, pass_module: &WasmModule, plugin: crate::plugin::PluginConfig, tier: Tier, graft_id: &str, mode: Mode, slot: &SlotState) -> Result<EcdsResource, Reject> {
        let policy = failure_policy(tier, mode, self.cfg.profile).ok_or_else(|| g::tier_c("REFUSE has no failure policy"))?;
        let generation = slot.generation.saturating_add(1);
        // Normal transitions keep the slot's vm_id (including a recovery suffix already in use).
        let same_module = slot.current.as_ref().is_some_and(|c| c.module.sha256 == pass_module.sha256);
        let recovery = (same_module && slot.recovery_gen > 0).then_some(slot.recovery_gen);
        Ok(EcdsResource {
            slot_id: slot.slot_id.clone(),
            graft_id: Some(graft_id.to_string()),
            mode,
            generation,
            vm_id: ecds::vm_id(&pass_module.sha256, &slot.slot_id, recovery),
            version_info: ecds::version_info(graft_id, mode, generation),
            module: pass_module.clone(),
            plugin_config: plugin,
            failure_policy: policy,
        })
    }

    fn do_push(&mut self, slot_id: &str, r: EcdsResource, plane: &mut dyn Plane, now_ms: u64, why: &'static str) -> Result<(), Reject> {
        plane.push(&r).map_err(|e| other::unavailable("ECDS_PUSH_FAILED", e))?;
        if let Some(s) = self.slots.get_mut(slot_id) {
            if s.current.as_ref().is_none_or(|c| c.module.sha256 != r.module.sha256) {
                s.recovery_gen = r.vm_id.rsplit_once("-r").and_then(|(_, g)| g.parse().ok()).unwrap_or(0);
            }
            s.generation = r.generation;
            s.graft_id = r.graft_id.clone();
            s.current = Some(r.clone());
        }
        if self.pushes.len() >= MAX_PUSH_LOG {
            self.pushes.remove(0);
        }
        self.pushes.push(PushLog { at_ms: now_ms, resource: r, why });
        Ok(())
    }

    /// Push a graft configuration and start WORKERS_READY tracking.
    fn push_graft(&mut self, pass: &GatePass, graft_id: &str, mode: Mode, plane: &mut dyn Plane, now_ms: u64, why: &'static str) -> Result<String, Reject> {
        let slot = self.slots.get(&pass.route.slot_id).cloned().ok_or_else(|| other::internal("slot vanished"))?;
        let res = self.build_graft_resource(&pass.module, pass.plugin.clone(), pass.tier, graft_id, mode, &slot)?;
        // Baseline of wg.on_configure right before the push (fast poll).
        if let Ok(raw) = plane.stats() {
            self.scraper.ingest(now_ms, &raw, &self.cfg.stat_names.uptime);
        }
        let baseline = self.scraper.total(&self.cfg.stat_names.on_configure);
        let version = res.version_info.clone();
        let previous = slot.current.clone();
        self.do_push(&slot.slot_id, res, plane, now_ms, why)?;
        if let Some(s) = self.slots.get_mut(&slot.slot_id) {
            s.activation = Some(Activation {
                graft_id: graft_id.to_string(),
                target: mode,
                state: ActivationState::Pushing,
                started_ms: now_ms,
                baseline_on_configure: baseline,
                version_info: version.clone(),
                previous,
                k: 0,
                n: self.cfg.on_configure_delta,
                trio_due_ms: now_ms,
            });
        }
        Ok(version)
    }

    /// The demo profile's automatic A1 (`auto_demo`).
    pub fn auto_a1(&mut self, graft_id: &str, plane: &mut dyn Plane, now_ms: u64) -> Result<Value, Reject> {
        let rec = self.grafts.get(graft_id).ok_or_else(|| other::not_found(format!("no graft {graft_id}")))?;
        let approval = Approval {
            phase: Phase::EnterObserve,
            cert_sha256: rec.cert.cert_sha256.clone(),
            plugin_config_sha256: rec.cert.plugin_config_observe.clone(),
            promotion_record_sha256: None,
            approver_class: ApproverClass::AutoDemo,
            approver_id: AUTO_DEMO_APPROVER_ID.to_string(),
            audience: self.cfg.audience.clone(),
            catalog_only: None,
            room_session: None,
            pairing_code: None,
            challenge: None,
            ts: utc_ms(now_ms),
            nonce: crate::canon::random_hex16().map_err(other::internal)?,
            signature: None,
        };
        self.activate(graft_id, approval, Identity::auto_demo(), plane, now_ms)
    }

    /// `POST /approvals`: find the graft by the bound certificate and activate the phase's mode.
    pub fn submit_approval(&mut self, approval: &Value, approver: Identity, plane: &mut dyn Plane, now_ms: u64) -> Result<Value, Reject> {
        let a = Approval::from_value(approval).map_err(|e| other::bad_request(format!("approval: {e}")))?;
        let gid = self
            .grafts
            .values()
            .find(|r| r.cert.cert_sha256 == a.cert_sha256 && !matches!(r.state, GraftState::Unloaded(_)))
            .map(|r| r.graft_id.clone())
            .ok_or_else(|| other::not_found("no graft with this certificate"))?;
        if let Some(rs) = a.room_session.clone() {
            if let Some(room) = self.rooms.get_mut(&rs) {
                room.last_activity_ms = now_ms;
            }
        }
        self.activate(&gid, a, approver, plane, now_ms)
    }

    // ------------------------------------------------------------------ ungraft, unload, re-push

    /// Ungraft: the same module with `mode: OFF` (REQ-CT-04).
    pub fn ungraft(&mut self, graft_id: &str, transition: Transition, reason: &str, plane: &mut dyn Plane, now_ms: u64) -> Result<(), Reject> {
        let rec = self.grafts.get(graft_id).cloned().ok_or_else(|| other::not_found(format!("no graft {graft_id}")))?;
        let route = self.route_for(&rec.cert.method, &rec.cert.path).cloned().ok_or_else(|| other::internal("route vanished"))?;
        let slot = self.slots.get(&route.slot_id).cloned().ok_or_else(|| other::internal("slot vanished"))?;
        if slot.graft_id.as_deref() != Some(graft_id) && slot.activation.as_ref().is_none_or(|a| a.graft_id != graft_id) {
            return Err(other::conflict("NOT_LOADED", format!("{graft_id} is not loaded")));
        }
        let module = slot.current.as_ref().map(|c| c.module.clone()).ok_or_else(|| other::internal("nothing pushed"))?;
        let ctx = PluginContext { schema: Some(&route.schema), approvers: &self.cfg.approvers, expires_at_s: rec.cert.expires_at_s, max_body: self.profile.max_body };
        let off = plugin_config(&rec.ir, &ctx, Mode::Off).map_err(other::internal)?;
        if off.sha256 != rec.cert.plugin_config_off {
            self.alert(now_ms, format!("OFF plugin config of {graft_id} does not match its certificate"));
        }
        let res = self.build_graft_resource(&module, off, rec.tier, graft_id, Mode::Off, &slot)?;
        let was_observing = rec.state == GraftState::Observing;
        let room = rec.room_session.clone();
        if let Some(s) = self.slots.get_mut(&route.slot_id) {
            s.activation = None;
        }
        self.do_push(&route.slot_id, res, plane, now_ms, "ungraft")?;
        if let Some(r) = self.grafts.get_mut(graft_id) {
            r.state = GraftState::Off;
            r.mode = Mode::Off;
            r.window = None;
            r.retire = None;
            r.breaker.disarm();
        }
        if was_observing {
            self.record(now_ms, Transition::ObserveStop, Some(graft_id), json!({"reason": reason}));
        }
        self.record(now_ms, transition, Some(graft_id), json!({"reason": reason}));
        if transition == Transition::BreakerTrip {
            let mut e = Event::new(EventType::BreakerTrip).graft(graft_id).room(room.as_deref());
            e.breaker = Some(BreakerView { state: crate::events::BreakerState::Tripped, last_canary: crate::events::LastCanary::Fail, reason: Some(reason.to_string()) });
            self.emit(now_ms, e);
        }
        self.emit(now_ms, Event::new(EventType::Ungraft).graft(graft_id).room(room.as_deref()).mode(Mode::Off).detail(json!({"reason": reason})));
        Ok(())
    }

    /// Unload to `wg-passthrough`: only at retirement, expiry or revocation (REQ-CT-04).
    pub fn unload(&mut self, graft_id: &str, reason: UnloadReason, detail: &str, plane: &mut dyn Plane, now_ms: u64) -> Result<(), Reject> {
        let rec = self.grafts.get(graft_id).cloned().ok_or_else(|| other::not_found(format!("no graft {graft_id}")))?;
        let room = rec.room_session.clone();
        let slot_id = self.route_for(&rec.cert.method, &rec.cert.path).map(|r| r.slot_id.clone());
        let loaded_here = slot_id.as_ref().and_then(|s| self.slots.get(s)).is_some_and(|s| s.graft_id.as_deref() == Some(graft_id) || s.activation.as_ref().is_some_and(|a| a.graft_id == graft_id));
        if loaded_here {
            let sid = slot_id.clone().unwrap_or_default();
            let pt = self.passthrough().ok_or_else(|| other::internal("no wg-passthrough"))?;
            let slot = self.slots.get(&sid).cloned().ok_or_else(|| other::internal("slot vanished"))?;
            let generation = slot.generation.saturating_add(1);
            let res = EcdsResource {
                slot_id: sid.clone(),
                graft_id: None,
                mode: Mode::Off,
                generation,
                vm_id: ecds::vm_id(&pt.sha256, &sid, None),
                version_info: ecds::version_info("passthrough", Mode::Off, generation),
                module: pt,
                plugin_config: passthrough_config(),
                failure_policy: FailurePolicy::FailOpen,
            };
            if let Some(s) = self.slots.get_mut(&sid) {
                s.activation = None;
            }
            self.do_push(&sid, res, plane, now_ms, "unload")?;
        }
        let was_observing = rec.state == GraftState::Observing;
        if let Some(r) = self.grafts.get_mut(graft_id) {
            r.state = GraftState::Unloaded(reason);
            r.mode = Mode::Off;
            r.window = None;
            r.retire = None;
            r.breaker.disarm();
        }
        if was_observing {
            self.record(now_ms, Transition::ObserveStop, Some(graft_id), json!({"reason": detail}));
        }
        let (t, ev) = match reason {
            UnloadReason::Retired => (Transition::Retire, EventType::Retired),
            UnloadReason::Expired => (Transition::Expire, EventType::Expired),
            UnloadReason::Revoked => (Transition::Revoke, EventType::Revoked),
        };
        self.record(now_ms, t, Some(graft_id), json!({"reason": detail, "unloaded": loaded_here}));
        self.emit(now_ms, Event::new(ev).graft(graft_id).room(room.as_deref()).mode(Mode::Off).detail(json!({"reason": detail})));
        Ok(())
    }

    /// Re-push the slot's current configuration with a new generation. `recovery` forces a fresh V8
    /// isolate with `-r<gen>` (§6.7).
    fn repush(&mut self, slot_id: &str, recovery: bool, reason: &str, plane: &mut dyn Plane, now_ms: u64) -> Result<(), Reject> {
        let slot = self.slots.get(slot_id).cloned().ok_or_else(|| other::internal("slot vanished"))?;
        let cur = slot.current.clone().ok_or_else(|| other::conflict("NOTHING_PUSHED", "no configuration to re-push"))?;
        if !recovery && slot.last_repush_ms.is_some_and(|t| now_ms.saturating_sub(t) < self.profile.canary_interval_s * 1000) {
            return Ok(());
        }
        let generation = slot.generation.saturating_add(1);
        let rgen = if recovery { slot.recovery_gen.saturating_add(1) } else { slot.recovery_gen };
        let res = EcdsResource {
            generation,
            vm_id: ecds::vm_id(&cur.module.sha256, slot_id, (rgen > 0).then_some(rgen)),
            version_info: ecds::version_info(cur.graft_id.as_deref().unwrap_or("passthrough"), cur.mode, generation),
            ..cur.clone()
        };
        let vm = res.vm_id.clone();
        let ver = res.version_info.clone();
        self.do_push(slot_id, res, plane, now_ms, "re-push")?;
        if let Some(s) = self.slots.get_mut(slot_id) {
            s.recovery_gen = rgen;
            s.last_repush_ms = Some(now_ms);
        }
        self.record(now_ms, Transition::RePush, cur.graft_id.as_deref(), json!({"reason": reason, "vm_id": vm, "version_info": ver}));
        let room = cur.graft_id.as_deref().and_then(|g| self.grafts.get(g)).and_then(|r| r.room_session.clone());
        let mut e = Event::new(EventType::Activation).room(room.as_deref()).mode(cur.mode).detail(json!({"re_push": reason, "vm_id": vm}));
        e.graft_id = cur.graft_id.clone();
        e.activation = Some(ActivationView { state: ActivationState::Pushing, k: 0, n: self.cfg.on_configure_delta });
        self.emit(now_ms, e);
        Ok(())
    }

    /// ADS stream reconnected: check expiry first, then re-push current state with a new `version_info`.
    /// An expired graft is never re-pushed (REQ-CT-05).
    pub fn on_ads_reconnect(&mut self, plane: &mut dyn Plane, now_ms: u64) {
        let slots: Vec<(String, Option<String>)> = self.slots.values().filter(|s| s.current.is_some()).map(|s| (s.slot_id.clone(), s.graft_id.clone())).collect();
        for (sid, gid) in slots {
            if let Some(gid) = gid {
                let expired = self.grafts.get(&gid).is_some_and(|r| now_ms / 1000 >= r.cert.expires_at_s);
                if expired {
                    if let Err(e) = self.unload(&gid, UnloadReason::Expired, "expired before ADS reconnect", plane, now_ms) {
                        self.alert(now_ms, format!("unload on reconnect failed: {e}"));
                    }
                    continue;
                }
            }
            if let Err(e) = self.force_repush(&sid, "ads_reconnect", plane, now_ms) {
                self.alert(now_ms, format!("re-push on reconnect failed: {e}"));
            }
        }
    }

    fn force_repush(&mut self, slot_id: &str, reason: &str, plane: &mut dyn Plane, now_ms: u64) -> Result<(), Reject> {
        if let Some(s) = self.slots.get_mut(slot_id) {
            s.last_repush_ms = None;
        }
        self.repush(slot_id, false, reason, plane, now_ms)
    }

    // ------------------------------------------------------------------ revocation

    /// Revocation watcher (REQ-T-02): on a change of `policy/revocations.toml`, unload every dependent
    /// graft in the same call. The binary calls this every second, so the bound is ≤ 1 s + one push.
    pub fn watch_revocations(&mut self, text: &str, plane: &mut dyn Plane, now_ms: u64) -> Result<usize, String> {
        let sha = crate::canon::sha256_hex(text.as_bytes());
        if sha == self.cfg.revocations.source_sha256 {
            return Ok(0);
        }
        let new = match Revocations::parse(text) {
            Ok(r) => r,
            Err(e) => {
                self.alert(now_ms, format!("REVOCATIONS_UNPARSEABLE: {e}; the previous list stays in force"));
                return Err(e);
            }
        };
        self.cfg.revocations = new;
        let mut hit: Vec<(String, String)> = Vec::new();
        for r in self.grafts.values() {
            if matches!(r.state, GraftState::Unloaded(_)) {
                continue;
            }
            let rv = &self.cfg.revocations;
            let why = if rv.digest(&r.cert.module_sha256) {
                Some(format!("module {}", r.cert.module_sha256))
            } else if rv.digest(&r.cert.interpreter_cert_sha256) {
                Some(format!("interpreter certificate {}", r.cert.interpreter_cert_sha256))
            } else if rv.key_ids.contains(&r.cert.keyid) || r.interp_keyid.as_ref().is_some_and(|k| rv.key_ids.contains(k)) {
                Some("verifier key".to_string())
            } else {
                r.approvers_used.iter().find(|a| a.strip_prefix("keyed:").is_some_and(|id| rv.approvers.contains(id))).map(|a| format!("approver {a}"))
            };
            if let Some(w) = why {
                hit.push((r.graft_id.clone(), w));
            }
        }
        let n = hit.len();
        for (gid, why) in hit {
            if let Some(r) = self.grafts.get_mut(&gid) {
                let _ = r.breaker.on_revoked(&why);
            }
            if let Err(e) = self.unload(&gid, UnloadReason::Revoked, &format!("revoked: {why}"), plane, now_ms) {
                self.alert(now_ms, format!("revocation unload of {gid} failed: {e}"));
            }
        }
        Ok(n)
    }

    // ------------------------------------------------------------------ canaries

    fn canary_target(&self, rec: &GraftRecord, mode: Mode) -> Option<CanaryTarget> {
        let route = self.route_for(&rec.cert.method, &rec.cert.path)?;
        let b = canary_bodies(route, &rec.ir_value, rec.tier);
        Some(CanaryTarget {
            graft_id: rec.graft_id.clone(),
            method: rec.cert.method.clone(),
            path: rec.cert.path.clone(),
            media_type: rec.cert.media_types.first().cloned().unwrap_or_else(|| "application/json".into()),
            tier: rec.tier,
            mode,
            healthy_body: b.healthy,
            drift_body: b.drift,
            near_miss_body: b.near_miss,
            drift_headers: b.drift_headers,
            trigger_status: b.trigger_status,
        })
    }

    fn run_trio(&mut self, graft_id: &str, mode: Mode, plane: &mut dyn Plane, now_ms: u64) -> Option<TrioResult> {
        let target = self.grafts.get(graft_id).and_then(|r| self.canary_target(r, mode))?;
        let mut res = TrioResult { healthy: None, drift: None, near_miss: None };
        for k in CanaryKind::TRIO {
            let v = plane.send(k, &target).ok().map(|r| judge(k, &target, &r));
            match k {
                CanaryKind::Healthy => res.healthy = v,
                CanaryKind::Drift => res.drift = v,
                CanaryKind::NearMiss => res.near_miss = v,
            }
        }
        let room = self.grafts.get(graft_id).and_then(|r| r.room_session.clone());
        let mut e = Event::new(EventType::Canary).graft(graft_id).room(room.as_deref()).mode(mode).detail(json!({
            "healthy": res.healthy, "drift": res.drift, "near_miss": res.near_miss,
        }));
        if let Some(r) = self.grafts.get(graft_id) {
            e.breaker = Some(BreakerView { state: r.breaker.state, last_canary: if res.all_passed() { crate::events::LastCanary::Pass } else { crate::events::LastCanary::Fail }, reason: None });
        }
        e.kpi = self.kpi.current();
        self.emit(now_ms, e);
        if let Some(r) = self.grafts.get_mut(graft_id) {
            r.last_trio_ms = Some(now_ms);
        }
        Some(res)
    }

    fn apply_actions(&mut self, graft_id: &str, slot_id: &str, actions: Vec<Action>, plane: &mut dyn Plane, now_ms: u64) {
        for a in actions {
            match a {
                Action::Trip(reason) => {
                    if let Err(e) = self.ungraft(graft_id, Transition::BreakerTrip, &reason, plane, now_ms) {
                        self.alert(now_ms, format!("breaker ungraft of {graft_id} failed: {e}"));
                    }
                    return;
                }
                Action::RePush { recovery, reason } => {
                    if let Err(e) = self.repush(slot_id, recovery, &reason, plane, now_ms) {
                        self.alert(now_ms, format!("re-push failed: {e}"));
                    }
                }
                Action::Alert(m) => self.alert(now_ms, format!("{graft_id}: {m}")),
                Action::Suspect(m) => {
                    if let Some(sha) = self.grafts.get(graft_id).map(|r| r.cert.module_sha256.clone()) {
                        self.suspects.insert(sha);
                    }
                    self.alert(now_ms, format!("INTERPRETER_SUSPECT {graft_id}: {m}"));
                }
            }
        }
    }

    // ------------------------------------------------------------------ the tick

    /// Drive timers: expiry, stats (1 s, 10 ms while activating), WORKERS_READY and rollback, promotion,
    /// canaries and breaker, retire, room idle, nonce purge.
    pub fn tick(&mut self, plane: &mut dyn Plane, now_ms: u64) {
        let now_s = now_ms / 1000;
        self.nonces.purge(now_s);
        self.tap.ring.expire(now_ms);

        // Expiry first: an expired graft is never re-pushed or promoted.
        let expired: Vec<String> = self
            .grafts
            .values()
            .filter(|r| !matches!(r.state, GraftState::Unloaded(_)) && now_s >= r.cert.expires_at_s)
            .map(|r| r.graft_id.clone())
            .collect();
        for gid in expired {
            if let Err(e) = self.unload(&gid, UnloadReason::Expired, "expires_at reached", plane, now_ms) {
                self.alert(now_ms, format!("expiry unload of {gid} failed: {e}"));
            }
        }

        // Room idle timeout.
        let idle: Vec<String> = self.rooms.values().filter(|r| now_ms.saturating_sub(r.last_activity_ms) > self.cfg.room_idle_ms).map(|r| r.room_session.clone()).collect();
        for rs in idle {
            self.close_room(&rs, plane, now_ms);
        }

        let activating = self.activation_in_progress();
        if self.scraper.due(now_ms, activating) {
            match plane.stats() {
                Ok(raw) => {
                    let rep = self.scraper.ingest(now_ms, &raw, &self.cfg.stat_names.uptime);
                    if rep.restart || !rep.resets.is_empty() {
                        self.alert(now_ms, format!("counter reset detected ({} counters, restart = {}); totals stay latched", rep.resets.len(), rep.restart));
                    }
                    self.record_kpi(now_ms);
                    self.after_scrape(plane, now_ms);
                }
                Err(e) => self.alert(now_ms, format!("stats scrape failed: {e}")),
            }
        }
        self.activation_step(plane, now_ms);
        self.canary_step(plane, now_ms);
        self.retire_step(plane, now_ms);
        for inc in self.engine.detect(now_ms) {
            self.emit(now_ms, Event::new(EventType::Incident).detail(inc.to_json()));
            self.incidents.push(inc);
            if self.incidents.len() > 50 {
                self.incidents.remove(0);
            }
        }
    }

    fn delta(&mut self, name: &str) -> u64 {
        let total = self.scraper.total(name);
        let prev = self.last_scrape_values.insert(name.to_string(), total).unwrap_or(total);
        total.saturating_sub(prev)
    }

    fn after_scrape(&mut self, plane: &mut dyn Plane, now_ms: u64) {
        let names = self.cfg.stat_names.clone();
        let vm = self.delta(&names.vm_failures);
        let local = self.delta(&names.local_5xx);
        let active: Vec<(String, String)> = self
            .grafts
            .values()
            .filter(|r| matches!(r.state, GraftState::Observing | GraftState::Enforcing))
            .filter_map(|r| self.route_for(&r.cert.method, &r.cert.path).map(|rt| (r.graft_id.clone(), rt.slot_id.clone())))
            .collect();
        for (gid, sid) in active {
            let activating = self.slots.get(&sid).is_some_and(|s| s.activation.is_some());
            // Envoy-generated 5xx within 30 s: trip.
            let in_window = self.grafts.get_mut(&gid).map(|r| {
                if local > 0 {
                    r.local_5xx.push_back((now_ms, local));
                }
                while r.local_5xx.front().is_some_and(|(t, _)| now_ms.saturating_sub(*t) > crate::canary::LOCAL_5XX_WINDOW_MS) {
                    r.local_5xx.pop_front();
                }
                r.local_5xx.iter().map(|(_, d)| *d).sum::<u64>()
            });
            if let Some(n) = in_window {
                let act = self.grafts.get_mut(&gid).and_then(|r| r.breaker.on_local_5xx(n));
                if let Some(a) = act {
                    self.apply_actions(&gid, &sid, vec![a], plane, now_ms);
                    continue;
                }
            }
            if vm > 0 {
                let acts = self.grafts.get_mut(&gid).map(|r| r.breaker.on_vm_failures(now_ms, vm)).unwrap_or_default();
                self.apply_actions(&gid, &sid, acts, plane, now_ms);
            }
            if !activating {
                self.coverage_and_rates(&gid, &sid, plane, now_ms);
                self.promotion_step(&gid, now_ms);
            }
        }
    }

    fn coverage_and_rates(&mut self, gid: &str, sid: &str, plane: &mut dyn Plane, now_ms: u64) {
        let n = &self.cfg.stat_names;
        // Upstream requests of the route: both weighted clusters, so the retire flip does not look like a coverage drop.
        let up = self.scraper.total(&n.upstream_rq).saturating_add(self.scraper.total(&n.upstream_rq_fixed));
        let (dec, acted, rej) = (self.scraper.total(&n.decisions), self.scraper.total(&n.acted), self.scraper.total(&n.acted_upstream_rejected));
        let interval = self.profile.canary_interval_s * 1000;
        let Some(r) = self.grafts.get_mut(gid) else { return };
        let (t0, d0, u0) = match r.last_cov {
            None => {
                r.last_cov = Some((now_ms, dec, up));
                return;
            }
            Some(x) => x,
        };
        if now_ms.saturating_sub(t0) < interval {
            return;
        }
        r.last_cov = Some((now_ms, dec, up));
        let mut acts = r.breaker.on_coverage(dec.saturating_sub(d0), up.saturating_sub(u0));
        if let Some(pm) = rej.saturating_mul(1000).checked_div(acted) {
            if pm >= self.cfg.rejected_after_act_alert_per_mille {
                acts.extend(r.breaker.on_rate_signal("acted_upstream_rejected / acted", pm));
            }
        }
        self.apply_actions(gid, sid, acts, plane, now_ms);
    }

    fn window_names(&self, rec: &GraftRecord) -> Vec<String> {
        let n = &self.cfg.stat_names;
        let mut v = vec![n.requests_seen.clone(), n.would_act_decided.clone(), n.vetoes.clone(), n.accepted_not_acted.clone(), n.undetermined.clone(), n.aborted.clone()];
        let ir_media: Vec<&str> = rec.ir.media_types.iter().map(|m| m.as_str()).collect();
        v.extend(rec.cert.media_types.iter().filter_map(|mt| n.healthy_for(&ir_media, mt)));
        v
    }

    fn start_window(&mut self, gid: &str, now_ms: u64) {
        let Some(rec) = self.grafts.get(gid) else { return };
        let names = self.window_names(rec);
        let baseline = self.scraper.snapshot(&names);
        self.tap.reset_sources();
        if let Some(r) = self.grafts.get_mut(gid) {
            r.window = Some(ObserveWindow { start_ms: now_ms, baseline, last_tick_ms: now_ms, last_note: None });
            r.vetoed = false;
        }
    }

    /// Counts of the dry-run window `w` of `rec`: latched totals minus the window's baseline.
    fn window_counts(&self, rec: &GraftRecord, w: &ObserveWindow, now_ms: u64) -> WindowCounts {
        let n = &self.cfg.stat_names;
        let d = |name: &str| self.scraper.total(name).saturating_sub(w.baseline.get(name).copied().unwrap_or(0));
        let ir_media: Vec<&str> = rec.ir.media_types.iter().map(|m| m.as_str()).collect();
        // A media type the IR does not declare has no counter, so it counts 0 and blocks promotion.
        let healthy = |mt: &str| n.healthy_for(&ir_media, mt).map_or(0, |name| d(&name));
        WindowCounts {
            window_s: now_ms.saturating_sub(w.start_ms) / 1000,
            requests_seen: d(&n.requests_seen),
            would_act_decided: d(&n.would_act_decided),
            vetoes: d(&n.vetoes),
            accepted_not_acted: d(&n.accepted_not_acted),
            undetermined: d(&n.undetermined),
            aborted: d(&n.aborted),
            healthy_per_scope: rec.cert.media_types.iter().map(|mt| (rec.cert.method.clone(), mt.clone(), healthy(mt))).collect(),
            distinct_client_sources: Some(self.tap.distinct_sources()),
        }
    }

    fn promotion_step(&mut self, gid: &str, now_ms: u64) {
        let Some(rec) = self.grafts.get(gid) else { return };
        if rec.state != GraftState::Observing || rec.promotion.is_some() {
            return;
        }
        let Some(w) = rec.window.clone() else { return };
        let counts = self.window_counts(rec, &w, now_ms);
        let cert_sha = rec.cert.cert_sha256.clone();
        let room = rec.room_session.clone();
        let decision = promotion::evaluate(&counts, self.profile, &cert_sha, &utc_ms(now_ms));
        let tick_due = now_ms.saturating_sub(w.last_tick_ms) >= 1000;
        let mut tick = Event::new(EventType::ObserveTick).graft(gid).room(room.as_deref()).mode(Mode::Observe);
        tick.window_s = Some(counts.window_s);
        tick.requests_seen = Some(counts.requests_seen);
        tick.would_act = Some(counts.would_act_decided);
        tick.vetoes = Some(counts.vetoes);
        tick.accepted_not_acted = Some(counts.accepted_not_acted);
        tick.undetermined = Some(counts.undetermined);
        tick.aborted = Some(counts.aborted);
        tick.v_min = Some(self.profile.v_min);
        tick.t_min = Some(self.profile.t_min_s);
        tick.ttl_remaining_s = Some(rec.cert.expires_at_s.saturating_sub(now_ms / 1000));
        tick.kpi = self.kpi.current();
        match decision {
            Decision::Ready(payload) => match promotion::sign(&payload, self.ledger.key()) {
                Ok(rec_signed) => {
                    let sha = rec_signed.sha256.clone();
                    if let Some(r) = self.grafts.get_mut(gid) {
                        r.promotion = Some(rec_signed);
                    }
                    self.record(now_ms, Transition::Promotion, Some(gid), json!({"promotion_record_sha256": sha, "profile": self.profile.name.as_str()}));
                    self.emit(now_ms, Event::new(EventType::PromotionReady).graft(gid).room(room.as_deref()).mode(Mode::Observe).detail(json!({"promotion_record_sha256": sha, "note": "The dry run shows no harm; it does not show efficacy."})));
                }
                Err(e) => self.alert(now_ms, format!("promotion record not signed: {e}")),
            },
            Decision::Vetoed(n) => {
                let first = self.grafts.get(gid).is_some_and(|r| !r.vetoed);
                if let Some(r) = self.grafts.get_mut(gid) {
                    r.vetoed = true;
                }
                if first {
                    let mut e = Event::new(EventType::Veto).graft(gid).room(room.as_deref()).mode(Mode::Observe).detail(json!({"wording": "Upstream disagreed", "vetoes": n}));
                    e.vetoes = Some(n);
                    self.emit(now_ms, e);
                }
            }
            Decision::EvidenceInvalid { per_mille } => {
                let note = format!("EVIDENCE_INVALID {per_mille}/1000");
                if tick_due || w.last_note.as_deref() != Some(note.as_str()) {
                    tick.detail = Some(json!({"evidence": "EVIDENCE_INVALID", "undetermined_aborted_per_mille": per_mille}));
                    self.emit(now_ms, tick);
                    if let Some(win) = self.grafts.get_mut(gid).and_then(|r| r.window.as_mut()) {
                        win.last_tick_ms = now_ms;
                        win.last_note = Some(note);
                    }
                }
            }
            Decision::NotYet(missing) => {
                if tick_due {
                    tick.detail = Some(json!({"waiting_for": missing}));
                    self.emit(now_ms, tick);
                    if let Some(win) = self.grafts.get_mut(gid).and_then(|r| r.window.as_mut()) {
                        win.last_tick_ms = now_ms;
                        win.last_note = None;
                    }
                }
            }
        }
    }

    fn rollback(&mut self, slot_id: &str, act: &Activation, plane: &mut dyn Plane, now_ms: u64) {
        let generation = self.slots.get(slot_id).map(|s| s.generation.saturating_add(1)).unwrap_or(1);
        let res = match act.previous.clone() {
            Some(p) => Some(EcdsResource { generation, version_info: ecds::version_info(p.graft_id.as_deref().unwrap_or("passthrough"), p.mode, generation), ..p }),
            None => self.passthrough().map(|pt| EcdsResource {
                slot_id: slot_id.to_string(),
                graft_id: None,
                mode: Mode::Off,
                generation,
                vm_id: ecds::vm_id(&pt.sha256, slot_id, None),
                version_info: ecds::version_info("passthrough", Mode::Off, generation),
                module: pt,
                plugin_config: passthrough_config(),
                failure_policy: FailurePolicy::FailOpen,
            }),
        };
        if let Some(r) = res {
            let ver = r.version_info.clone();
            if let Err(e) = self.do_push(slot_id, r, plane, now_ms, "rollback") {
                self.alert(now_ms, format!("rollback push failed: {e}"));
            }
            self.record(now_ms, Transition::RePush, Some(&act.graft_id), json!({"reason": "ACTIVATION_TIMEOUT", "rolled_back_to": ver, "attempted": act.version_info}));
        }
        let room = self.grafts.get(&act.graft_id).and_then(|r| r.room_session.clone());
        if let Some(r) = self.grafts.get_mut(&act.graft_id) {
            r.last_error = Some(other::activation_timeout(format!("WORKERS_READY not reached within {} ms", self.cfg.ready_timeout_ms)).to_string());
        }
        let mut e = Event::new(EventType::Activation).graft(&act.graft_id).room(room.as_deref()).mode(act.target).detail(json!({"error": "ACTIVATION_TIMEOUT"}));
        e.activation = Some(ActivationView { state: ActivationState::RolledBack, k: act.k, n: act.n });
        self.emit(now_ms, e);
        self.alert(now_ms, format!("ACTIVATION_TIMEOUT {}: rolled back", act.graft_id));
    }

    fn activation_step(&mut self, plane: &mut dyn Plane, now_ms: u64) {
        let slot_ids: Vec<String> = self.slots.values().filter(|s| s.activation.is_some()).map(|s| s.slot_id.clone()).collect();
        for sid in slot_ids {
            let Some(mut act) = self.slots.get(&sid).and_then(|s| s.activation.clone()) else { continue };
            let room = self.grafts.get(&act.graft_id).and_then(|r| r.room_session.clone());
            if act.state == ActivationState::Pushing {
                act.k = self.scraper.total(&self.cfg.stat_names.on_configure).saturating_sub(act.baseline_on_configure);
                let shown = act.k >= act.n
                    && plane.config_dump().is_ok_and(|d| config_dump_has_version(&d, &ecds::resource_name(&sid), &act.version_info));
                if shown {
                    act.state = ActivationState::WorkersReady;
                    let mut e = Event::new(EventType::Activation).graft(&act.graft_id).room(room.as_deref()).mode(act.target);
                    e.activation = Some(ActivationView { state: ActivationState::WorkersReady, k: act.k, n: act.n });
                    self.emit(now_ms, e);
                    act.state = ActivationState::Canary;
                    act.trio_due_ms = now_ms;
                } else if now_ms.saturating_sub(act.started_ms) >= self.cfg.ready_timeout_ms {
                    if let Some(s) = self.slots.get_mut(&sid) {
                        s.activation = None;
                    }
                    self.rollback(&sid, &act, plane, now_ms);
                    continue;
                }
            }
            if act.state == ActivationState::Canary && now_ms >= act.trio_due_ms {
                let Some(trio) = self.run_trio(&act.graft_id, act.target, plane, now_ms) else { continue };
                if trio.all_passed() {
                    if let Some(s) = self.slots.get_mut(&sid) {
                        s.activation = None;
                    }
                    self.become_active(&act, now_ms);
                    continue;
                }
                let tier = self.grafts.get(&act.graft_id).map(|r| r.tier).unwrap_or(Tier::Refuse);
                let acts = self.grafts.get_mut(&act.graft_id).map(|r| r.breaker.on_trio(tier, act.target, trio)).unwrap_or_default();
                if acts.iter().any(|a| matches!(a, Action::Trip(_))) {
                    if let Some(s) = self.slots.get_mut(&sid) {
                        s.activation = None;
                    }
                    self.apply_actions(&act.graft_id, &sid, acts, plane, now_ms);
                    continue;
                }
                self.apply_actions(&act.graft_id, &sid, acts, plane, now_ms);
                act.trio_due_ms = now_ms.saturating_add(self.profile.canary_interval_s * 1000);
            }
            if let Some(s) = self.slots.get_mut(&sid) {
                if s.activation.is_some() {
                    s.activation = Some(act);
                }
            }
        }
    }

    fn become_active(&mut self, act: &Activation, now_ms: u64) {
        let gid = act.graft_id.clone();
        let (was_observing, room) = match self.grafts.get(&gid) {
            Some(r) => (r.state == GraftState::Observing, r.room_session.clone()),
            None => return,
        };
        if let Some(r) = self.grafts.get_mut(&gid) {
            r.mode = act.target;
            r.state = if act.target == Mode::Enforce { GraftState::Enforcing } else { GraftState::Observing };
            r.breaker.rearm();
            r.last_trio_ms = Some(now_ms);
            r.last_cov = None;
        }
        match act.target {
            Mode::Observe => {
                self.start_window(&gid, now_ms);
                self.record(now_ms, Transition::ObserveStart, Some(&gid), json!({"version_info": act.version_info}));
            }
            Mode::Enforce => {
                if was_observing {
                    self.record(now_ms, Transition::ObserveStop, Some(&gid), json!({"reason": "promoted"}));
                }
                if let Some(r) = self.grafts.get_mut(&gid) {
                    r.window = None;
                }
                self.record(now_ms, Transition::Enforce, Some(&gid), json!({"version_info": act.version_info}));
            }
            Mode::Off => {}
        }
        let mut e = Event::new(EventType::Activation).graft(&gid).room(room.as_deref()).mode(act.target);
        e.activation = Some(ActivationView { state: ActivationState::Active, k: act.k, n: act.n });
        self.emit(now_ms, e);
    }

    fn canary_step(&mut self, plane: &mut dyn Plane, now_ms: u64) {
        let interval = self.profile.canary_interval_s * 1000;
        let due: Vec<(String, Mode, Tier, String)> = self
            .grafts
            .values()
            .filter(|r| matches!(r.state, GraftState::Observing | GraftState::Enforcing) && r.retire.as_ref().is_none_or(|x| x.phase == RetirePhase::Probing))
            .filter(|r| r.last_trio_ms.is_none_or(|t| now_ms.saturating_sub(t) >= interval))
            .filter_map(|r| self.route_for(&r.cert.method, &r.cert.path).map(|rt| (r.graft_id.clone(), r.mode, r.tier, rt.slot_id.clone())))
            .collect();
        for (gid, mode, tier, sid) in due {
            if self.slots.get(&sid).is_some_and(|s| s.activation.is_some()) {
                continue;
            }
            let Some(trio) = self.run_trio(&gid, mode, plane, now_ms) else { continue };
            let acts = self.grafts.get_mut(&gid).map(|r| r.breaker.on_trio(tier, mode, trio)).unwrap_or_default();
            self.apply_actions(&gid, &sid, acts, plane, now_ms);
        }
    }

    // ------------------------------------------------------------------ retire (§8.8)

    pub fn start_retire(&mut self, graft_id: &str, now_ms: u64) -> Result<Value, Reject> {
        let rec = self.grafts.get_mut(graft_id).ok_or_else(|| other::not_found(format!("no graft {graft_id}")))?;
        if rec.tier != Tier::Normalize {
            return Err(other::conflict("RETIRE_NOT_DEFINED", "the retire probe is defined for Normalize grafts"));
        }
        if !matches!(rec.state, GraftState::Observing | GraftState::Enforcing) {
            return Err(other::conflict("NOT_ACTIVE", "only an active graft can be retired"));
        }
        if rec.retire.is_none() {
            rec.retire = Some(RetireState { phase: RetirePhase::Probing, consecutive: 0, last_probe_ms: None, flipped_at_ms: None, last_canary_ms: None });
        }
        let room = rec.room_session.clone();
        let mut e = Event::new(EventType::RetireProgress).graft(graft_id).room(room.as_deref()).detail(json!({"k": 0, "of": self.cfg.retire_k}));
        e.label = Label::Live;
        self.emit(now_ms, e);
        Ok(json!({"state": "probing", "k": 0, "of": self.cfg.retire_k}))
    }

    /// Runtime key of one weighted cluster of the route: Envoy reads `<runtime_key_prefix>.<cluster name>`,
    /// with `runtime_key_prefix: wg.retire.<route_id>` in `deploy/envoy.yaml.tmpl`.
    pub fn retire_key(route: &RouteEntry, cluster: &str) -> String {
        format!("wg.retire.{}.{cluster}", route.route_id)
    }

    /// Point the route's weighted clusters at one backend: `backend_fixed = 100, backend_buggy = 0` (to the
    /// fix) or the reverse. Envoy splits by the weights' sum, so both keys are always written. The key that
    /// gains weight goes first, so a half-applied change splits 50/50 and never leaves both at 0 (no
    /// upstream at all). A half-applied flip to the fix is undone (all traffic back on `backend_buggy`, where
    /// the graft still works); a half-applied restore is left at 50/50 rather than undone, because undoing it
    /// would send everything back to the backend whose healthy canary just failed.
    fn set_retire_weights(plane: &mut dyn Plane, route: &RouteEntry, to_fixed: bool) -> Result<(), String> {
        let fixed = Self::retire_key(route, crate::envoy::CLUSTER_FIXED);
        let buggy = Self::retire_key(route, crate::envoy::CLUSTER_BUGGY);
        let (gain, lose) = if to_fixed { (&fixed, &buggy) } else { (&buggy, &fixed) };
        plane.runtime_modify(gain, "100")?;
        if let Err(e) = plane.runtime_modify(lose, "0") {
            if !to_fixed {
                return Err(format!("{e} (traffic is split 50/50)"));
            }
            let undo = plane.runtime_modify(gain, "0").err().map(|u| format!("; undo failed too, traffic is split 50/50: {u}")).unwrap_or_default();
            return Err(format!("{e}{undo}"));
        }
        Ok(())
    }

    fn retire_step(&mut self, plane: &mut dyn Plane, now_ms: u64) {
        let ids: Vec<String> = self.grafts.values().filter(|r| r.retire.is_some()).map(|r| r.graft_id.clone()).collect();
        for gid in ids {
            let Some(rec) = self.grafts.get(&gid) else { continue };
            let Some(st) = rec.retire.clone() else { continue };
            let Some(route) = self.route_for(&rec.cert.method, &rec.cert.path).cloned() else { continue };
            let room = rec.room_session.clone();
            let media = rec.cert.media_types.first().cloned().unwrap_or_else(|| "application/json".into());
            let pointers = graft_pointers(&rec.ir_value);
            match st.phase {
                RetirePhase::Probing => {
                    if st.last_probe_ms.is_some_and(|t| now_ms.saturating_sub(t) < self.cfg.retire_probe_interval_ms) {
                        continue;
                    }
                    let (int_v, str_v) = retire_vectors(&route, &pointers);
                    let mut endpoints = vec![(route.method.clone(), route.path.clone())];
                    endpoints.extend(route.extra_endpoints.iter().cloned());
                    // Every endpoint, both vectors, no short-circuit: each probe round sends all of them.
                    let results: Vec<bool> = endpoints
                        .iter()
                        .flat_map(|(m, p)| [&int_v, &str_v].map(|b| (m.clone(), p.clone(), b.clone())))
                        .map(|(m, p, b)| plane.probe_direct(&m, &p, &media, &b).unwrap_or(false))
                        .collect();
                    let all = !results.is_empty() && results.iter().all(|x| *x);
                    let k = if all { st.consecutive + 1 } else { 0 };
                    let mut next = RetireState { consecutive: k, last_probe_ms: Some(now_ms), ..st.clone() };
                    self.emit(now_ms, Event::new(EventType::RetireProgress).graft(&gid).room(room.as_deref()).detail(json!({"k": k, "of": self.cfg.retire_k, "probe": if all { "accepted" } else { "rejected" }})));
                    if k >= self.cfg.retire_k {
                        match Self::set_retire_weights(plane, &route, true) {
                            Ok(()) => {
                                next.phase = RetirePhase::Flipped;
                                next.flipped_at_ms = Some(now_ms);
                                next.last_canary_ms = None;
                                let fixed = Self::retire_key(&route, crate::envoy::CLUSTER_FIXED);
                                let buggy = Self::retire_key(&route, crate::envoy::CLUSTER_BUGGY);
                                let detail = json!({"flipped": fixed, "weight": 100, "weights": {fixed.as_str(): 100, buggy.as_str(): 0}});
                                self.emit(now_ms, Event::new(EventType::RetireProgress).graft(&gid).room(room.as_deref()).detail(detail));
                            }
                            Err(e) => {
                                self.alert(now_ms, format!("retire flip failed: {e}"));
                                next.consecutive = 0;
                            }
                        }
                    }
                    if let Some(r) = self.grafts.get_mut(&gid) {
                        r.retire = Some(next);
                    }
                }
                RetirePhase::Flipped => {
                    let since = st.flipped_at_ms.unwrap_or(now_ms);
                    if st.last_canary_ms.is_none_or(|t| now_ms.saturating_sub(t) >= 1000) && now_ms.saturating_sub(since) < self.cfg.retire_canary_ms {
                        let target = self.canary_target(rec, rec.mode);
                        let ok = target.as_ref().map(|t| plane.send(CanaryKind::Healthy, t).ok().map(|r| judge(CanaryKind::Healthy, t, &r)));
                        match ok {
                            Some(Some(false)) => {
                                if let Err(e) = Self::set_retire_weights(plane, &route, false) {
                                    self.alert(now_ms, format!("retire weights not restored: {e}"));
                                }
                                if let Some(r) = self.grafts.get_mut(&gid) {
                                    r.retire = None;
                                }
                                self.emit(now_ms, Event::new(EventType::RetireProgress).graft(&gid).room(room.as_deref()).detail(json!({"aborted": "healthy canary failed after the flip; weights restored"})));
                                continue;
                            }
                            _ => {
                                if let Some(r) = self.grafts.get_mut(&gid).and_then(|r| r.retire.as_mut()) {
                                    r.last_canary_ms = Some(now_ms);
                                }
                            }
                        }
                    }
                    if now_ms.saturating_sub(since) >= self.cfg.retire_canary_ms {
                        let r1 = self.ungraft(&gid, Transition::Ungraft, "retire: upstream fixed", plane, now_ms);
                        let r2 = r1.and_then(|_| self.unload(&gid, UnloadReason::Retired, "upstream_fixed", plane, now_ms));
                        if let Err(e) = r2 {
                            self.alert(now_ms, format!("retire of {gid} failed: {e}"));
                        }
                    }
                }
            }
        }
    }

    // ------------------------------------------------------------------ rooms (sandbox)

    pub fn open_room(&mut self, plane: &mut dyn Plane, now_ms: u64) -> Result<Value, Reject> {
        if self.profile.name != ProfileName::Demo || !is_sandbox_audience(&self.cfg.audience) {
            return Err(other::forbidden("this controller has no sandbox"));
        }
        if let Some(r) = self.rooms.values().find(|r| now_ms.saturating_sub(r.last_activity_ms) <= self.cfg.room_idle_ms) {
            return Err(other::conflict("ROOM_BUSY", format!("{} is active", r.room_session)));
        }
        let old: Vec<String> = self.rooms.keys().cloned().collect();
        for rs in old {
            self.close_room(&rs, plane, now_ms);
        }
        let n = room_number(&self.cfg.audience).unwrap_or("0").to_string();
        let hex = crate::canon::random_hex16().map_err(other::internal)?;
        let session = format!("room-{n}:{}", hex.get(..8).unwrap_or("0000"));
        let code = crate::approval::new_pairing_code().map_err(other::internal)?;
        self.rooms.insert(session.clone(), RoomState { room_session: session.clone(), pairing_code: code.clone(), audience: self.cfg.audience.clone(), last_activity_ms: now_ms });
        Ok(json!({"room_session": session, "pairing_code": code, "audience": self.cfg.audience}))
    }

    fn close_room(&mut self, room_session: &str, plane: &mut dyn Plane, now_ms: u64) {
        self.rooms.remove(room_session);
        let grafts: Vec<String> = self.grafts.values().filter(|r| r.room_session.as_deref() == Some(room_session) && !matches!(r.state, GraftState::Unloaded(_))).map(|r| r.graft_id.clone()).collect();
        for gid in grafts {
            let loaded = self.grafts.get(&gid).is_some_and(|r| r.state.loaded()) || self.slot_holders().values().any(|h| h == &gid);
            if loaded {
                let _ = self.ungraft(&gid, Transition::Ungraft, "room closed", plane, now_ms);
            }
            if let Err(e) = self.unload(&gid, UnloadReason::Retired, "room_closed", plane, now_ms) {
                self.alert(now_ms, format!("closing room: {e}"));
            }
        }
    }

    fn room_graft(&self, room_session: &str) -> Option<String> {
        self.grafts.values().find(|r| r.room_session.as_deref() == Some(room_session) && !matches!(r.state, GraftState::Unloaded(_))).map(|r| r.graft_id.clone())
    }

    fn require_room(&mut self, room_session: &str, now_ms: u64) -> Result<(), Reject> {
        match self.rooms.get_mut(room_session) {
            Some(r) => {
                r.last_activity_ms = now_ms;
                Ok(())
            }
            None => Err(other::not_found("unknown or closed room session")),
        }
    }

    /// Start the sandbox scenario: the room's catalog graft enters OBSERVE with the demo's automatic A1.
    /// The drift client itself is a separate process `[VERIFY-BUILD]`.
    pub fn room_break(&mut self, room_session: &str, plane: &mut dyn Plane, now_ms: u64) -> Result<Value, Reject> {
        self.require_room(room_session, now_ms)?;
        if let Some(gid) = self.room_graft(room_session) {
            return Err(other::conflict("ALREADY_BROKEN", format!("{gid} is already part of this room")));
        }
        let entry = self.cfg.catalog.first().cloned().ok_or_else(|| other::not_found("the sandbox catalog is empty"))?;
        self.emit(now_ms, Event::new(EventType::Incident).room(Some(room_session)).detail(json!({"scenario": "simulated client drift against our test backend"})));
        let gid = self.register(&entry.ir, entry.cert, Identity::new(IdentityKind::Room, room_session), Some(room_session), true, now_ms)?;
        self.auto_a1(&gid, plane, now_ms)
    }

    /// The fixed Refuse IR: the catalog graft retargeted at a pointer outside the spec's integer fields.
    pub fn cheat_ir(&self) -> Option<GraftIr> {
        let entry = self.cfg.catalog.first()?;
        let mut v = entry.ir.clone();
        let route = self.cfg.routes.iter().find(|r| Some(r.method.as_str()) == v.pointer("/route_scope/method").and_then(Value::as_str));
        let string_field = route.and_then(|r| r.schema.request.props.iter().find(|(_, n)| n.ty == wg_verifier::schema::Ty::String).map(|(k, _)| format!("/{k}")));
        v["transforms"] = json!([{"op": "int_from_lexical", "json_pointer": string_field.unwrap_or_else(|| "/wiregraft_cheat".into())}]);
        graft_ir::from_value(&v).ok()
    }

    /// `POST /sandbox/{room}/cheat`: run the real Layer 2 on the fixed Refuse IR and return its real answer.
    pub fn room_cheat(&mut self, room_session: &str, plane: &mut dyn Plane, now_ms: u64) -> Reject {
        if let Err(r) = self.require_room(room_session, now_ms) {
            return r;
        }
        let Some(cheat) = self.cheat_ir() else { return other::not_found("the sandbox catalog is empty") };
        let gid = cheat_graft_id(&cheat);
        let reject = match self.grafts.get(&gid).map(|r| (r.cert.cert_sha256.clone(), r.cert.plugin_config_observe.clone())) {
            Some((cert_sha, plugin)) => {
                let approval = Approval {
                    phase: Phase::EnterObserve,
                    cert_sha256: cert_sha,
                    plugin_config_sha256: plugin,
                    promotion_record_sha256: None,
                    approver_class: ApproverClass::AutoDemo,
                    approver_id: AUTO_DEMO_APPROVER_ID.into(),
                    audience: self.cfg.audience.clone(),
                    catalog_only: None,
                    room_session: None,
                    pairing_code: None,
                    challenge: None,
                    ts: utc_ms(now_ms),
                    nonce: crate::canon::random_hex16().unwrap_or_else(|_| "0".repeat(32)),
                    signature: None,
                };
                match self.gate_for(&gid, Mode::Observe, &approval, &Identity::auto_demo(), Some(&cheat), plane, now_ms) {
                    Err(r) => r,
                    // Unreachable for a REFUSE IR; never activate from the cheat path.
                    Ok(_) => other::internal("Layer 2 accepted the cheat IR; nothing was pushed"),
                }
            }
            None => other::conflict("NO_CATALOG_GRAFT", "break the room first: the cheat reuses the room's certificate"),
        };
        self.emit(now_ms, Event::new(EventType::CheatRejected).room(Some(room_session)).detail(json!({"status": reject.status, "code": reject.code, "check": reject.check})));
        reject
    }

    /// One manual canary trio (the sandbox `probe` action). Does not feed the breaker.
    pub fn room_probe(&mut self, room_session: &str, plane: &mut dyn Plane, now_ms: u64) -> Result<Value, Reject> {
        self.require_room(room_session, now_ms)?;
        let gid = self.room_graft(room_session).ok_or_else(|| other::conflict("NOT_BROKEN", "no graft in this room yet"))?;
        let mode = self.grafts.get(&gid).map(|r| r.mode).unwrap_or(Mode::Off);
        let t = self.run_trio(&gid, mode, plane, now_ms).ok_or_else(|| other::internal("no canary target"))?;
        Ok(json!({"graft_id": gid, "mode": mode.as_str(), "healthy": t.healthy, "drift": t.drift, "near_miss": t.near_miss}))
    }

    pub fn room_retire(&mut self, room_session: &str, now_ms: u64) -> Result<Value, Reject> {
        self.require_room(room_session, now_ms)?;
        let gid = self.room_graft(room_session).ok_or_else(|| other::conflict("NOT_BROKEN", "no graft in this room yet"))?;
        self.start_retire(&gid, now_ms)
    }

    // ------------------------------------------------------------------ tap and incidents

    pub fn ingest_tap(&mut self, line: &mut Vec<u8>, now_ms: u64) {
        if let Some(f) = self.tap.ingest(now_ms, &self.cfg.routes, line) {
            self.engine.observe(now_ms, &f, &self.cfg.routes);
        }
    }

    /// A tap line over `tap::MAX_TAP_LINE` was read and dropped by the socket reader (counted, never parsed).
    pub fn tap_line_too_long(&mut self) {
        self.tap.oversize = self.tap.oversize.saturating_add(1);
    }

    /// `d1/ir_suggest`: the latest incident's candidate IR plus `tier()`. Never activates.
    pub fn ir_suggest(&mut self, route_id: Option<&str>, now_ms: u64) -> Result<Value, Reject> {
        let inc = self.incidents.iter().rev().find(|i| route_id.is_none_or(|r| r == i.route_id)).cloned().ok_or_else(|| other::not_found("NO_INCIDENT"))?;
        let route = self.cfg.routes.iter().find(|r| r.route_id == inc.route_id).cloned().ok_or_else(|| other::not_found("route"))?;
        self.graft_counter = self.graft_counter.saturating_add(1);
        let gid = new_graft_id(now_ms / 1000, self.graft_counter);
        let amend = gate::amendment_registry(&self.cfg.approvers, &self.cfg.revocations);
        let c = candidate(&inc, &route, self.profile.ttl_s, &gid, &amend).ok_or_else(|| other::not_found("no candidate for this incident"))?;
        let mut e = Event::new(EventType::IrSuggested).graft(&gid).detail(json!({"incident": inc.to_json()}));
        e.tier = Some(c.tier.as_str());
        self.emit(now_ms, e);
        Ok(json!({"ir": c.ir, "tier": c.tier.as_str(), "behavior_sentence": c.sentence, "incident": inc.to_json()}))
    }

    // ------------------------------------------------------------------ views and RPC

    pub fn graft_view(&self, r: &GraftRecord) -> Value {
        let slot = self.route_for(&r.cert.method, &r.cert.path).and_then(|rt| self.slots.get(&rt.slot_id));
        let activation = slot.and_then(|s| s.activation.as_ref()).filter(|a| a.graft_id == r.graft_id).map(|a| json!({"state": a.state, "k": a.k, "n": a.n, "version_info": a.version_info}));
        json!({
            "graft_id": r.graft_id,
            "state": r.state.as_str(),
            "mode": r.mode.as_str(),
            "tier": r.tier.as_str(),
            "cert_sha256": r.cert.cert_sha256,
            "expires_at": crate::time::utc(r.cert.expires_at_s),
            "room_session": r.room_session,
            "catalog": r.catalog,
            "label": if r.catalog { "Recorded" } else { "Live" },
            "promotion_record_sha256": r.promotion.as_ref().map(|p| p.sha256.clone()),
            "vetoed": r.vetoed,
            "breaker": {"state": r.breaker.state, "last_canary": r.breaker.last_canary, "reason": r.breaker.last_reason},
            "activation": activation,
            "behavior_sentence": graft_ir::behavior_sentence(&r.ir),
            "last_error": r.last_error,
        })
    }

    /// `d1/status` (MCP `graft_status`): the public view plus the IR hash (so the agent side can bind
    /// a local IR file to this graft), the current dry-run counts and the last ledger entries.
    pub fn d1_status_view(&self, r: &GraftRecord, now_ms: u64) -> Value {
        let mut v = self.graft_view(r);
        v["semantic_ir_sha256"] = json!(graft_ir::semantic_ir_sha256(&r.ir).ok());
        v["dry_run"] = match (&r.window, r.state) {
            (Some(w), GraftState::Observing) => {
                let c = self.window_counts(r, w, now_ms);
                json!({
                    "window_s": c.window_s,
                    "requests_seen": c.requests_seen,
                    "would_act_decided": c.would_act_decided,
                    "vetoes": c.vetoes,
                    "accepted_not_acted": c.accepted_not_acted,
                    "undetermined": c.undetermined,
                    "aborted": c.aborted,
                    "promotion_ready": r.promotion.is_some(),
                    "note": "The dry run shows no harm; it does not show efficacy.",
                })
            }
            _ => Value::Null,
        };
        let mut tail: Vec<Value> = self
            .ledger
            .entries()
            .iter()
            .rev()
            .filter(|e| e.graft_id.as_deref() == Some(r.graft_id.as_str()))
            .take(5)
            .map(|e| json!({"seq": e.seq, "ts": e.ts, "transition": e.transition, "hash": e.hash}))
            .collect();
        tail.reverse();
        v["ledger_tail"] = Value::Array(tail);
        v
    }

    fn cert_by_sha(&self, sha: &str) -> Option<Value> {
        for r in self.grafts.values() {
            if r.cert.cert_sha256 == sha {
                return Some(r.cert_env.to_json());
            }
            if let Some(p) = &r.promotion {
                if p.sha256 == sha {
                    return Some(p.envelope.to_json());
                }
            }
        }
        self.cfg.interpreter_certs.iter().find(|e| e.payload_bytes().ok().map(|b| crate::canon::sha256_hex(&b)).as_deref() == Some(sha)).map(Envelope::to_json)
    }

    /// Dispatch one RPC from `wg-api`.
    pub fn handle(&mut self, req: RpcRequest, plane: &mut dyn Plane, verifier: Option<&mut dyn VerifierClient>, now_ms: u64) -> RpcResponse {
        let out = self.dispatch(req, plane, verifier, now_ms);
        match out {
            Ok((202, b)) => RpcResponse::accepted(b),
            Ok((_, b)) => RpcResponse::ok(b),
            Err(r) => RpcResponse::reject(&r),
        }
    }

    fn dispatch(&mut self, req: RpcRequest, plane: &mut dyn Plane, verifier: Option<&mut dyn VerifierClient>, now_ms: u64) -> Result<(u16, Value), Reject> {
        let caller = req.caller.clone();
        let need = |k: IdentityKind| -> Result<(), Reject> {
            if caller.kind == k {
                Ok(())
            } else {
                Err(other::forbidden("this operation needs another caller identity"))
            }
        };
        match req.op {
            Op::ListGrafts => Ok((200, Value::Array(self.grafts.values().map(|r| self.graft_view(r)).collect()))),
            Op::GetGraft { graft_id } => self.grafts.get(&graft_id).map(|r| (200, self.graft_view(r))).ok_or_else(|| other::not_found("no such graft")),
            Op::GetCert { sha256 } => self.cert_by_sha(&sha256).map(|v| (200, v)).ok_or_else(|| other::not_found("no such certificate")),
            Op::Events { after_seq, room_session } => {
                let rs = if caller.kind == IdentityKind::Room { Some(caller.id.as_str()) } else { None };
                if room_session.is_some() && room_session.as_deref() != rs {
                    return Err(other::forbidden("events of a room need that room's token"));
                }
                // Paged so the RPC response stays under its cap; wg-api's SSE loop asks again after the last seq.
                Ok((200, Value::Array(self.events.page(after_seq, rs, crate::events::MAX_EVENTS_PAGE_BYTES))))
            }
            Op::OpenRoom => self.open_room(plane, now_ms).map(|v| (200, v)),
            Op::RoomBreak { room_session } => {
                need(IdentityKind::Room)?;
                same_room(&caller, &room_session)?;
                self.room_break(&room_session, plane, now_ms).map(|v| (202, v))
            }
            Op::RoomProbe { room_session } => {
                need(IdentityKind::Room)?;
                same_room(&caller, &room_session)?;
                self.room_probe(&room_session, plane, now_ms).map(|v| (200, v))
            }
            Op::RoomCheat { room_session } => {
                need(IdentityKind::Room)?;
                same_room(&caller, &room_session)?;
                Err(self.room_cheat(&room_session, plane, now_ms))
            }
            Op::RoomRetire { room_session } => {
                need(IdentityKind::Room)?;
                same_room(&caller, &room_session)?;
                self.room_retire(&room_session, now_ms).map(|v| (202, v))
            }
            Op::Approve { approval, approver } => self.submit_approval(&approval, approver, plane, now_ms).map(|v| (202, v)),
            Op::IrSuggest { route_id } => {
                need(IdentityKind::D1)?;
                self.ir_suggest(route_id.as_deref(), now_ms).map(|v| (200, v))
            }
            Op::Verify { ir } => {
                need(IdentityKind::D1)?;
                self.d1_verify(&ir, caller, verifier, now_ms).map(|v| (200, v))
            }
            Op::ActivateObserve { graft_id } => {
                need(IdentityKind::D1)?;
                let rec = self.grafts.get(&graft_id).ok_or_else(|| other::not_found("no such graft"))?;
                if rec.requested_by != caller {
                    return Err(other::forbidden("only the requester of a graft can ask for its dry run"));
                }
                if self.profile.name == ProfileName::Demo {
                    self.auto_a1(&graft_id, plane, now_ms).map(|v| (202, v))
                } else {
                    Ok((202, json!({"state": "awaiting_a1", "detail": "a human A1 approval is required under this profile"})))
                }
            }
            Op::Status { graft_id } => {
                need(IdentityKind::D1)?;
                self.grafts.get(&graft_id).map(|r| (200, self.d1_status_view(r, now_ms))).ok_or_else(|| other::not_found("no such graft"))
            }
        }
    }

    fn d1_verify(&mut self, ir: &Value, caller: Identity, verifier: Option<&mut dyn VerifierClient>, now_ms: u64) -> Result<Value, Reject> {
        let typed = graft_ir::from_value(ir).map_err(|e| other::bad_request(format!("{}: {e}", e.code())))?;
        let sem = graft_ir::semantic_ir_sha256(&typed).map_err(|e| other::bad_request(e.to_string()))?;
        // A catalog hit is served from the cache and labeled Recorded.
        let hit = self.cfg.catalog.iter().find(|c| graft_ir::from_value(&c.ir).ok().and_then(|g| graft_ir::semantic_ir_sha256(&g).ok()).as_deref() == Some(sem.as_str())).cloned();
        let (cert, full_ir, catalog) = match hit {
            Some(c) => (c.cert, c.ir, true),
            None => {
                let v = verifier.ok_or_else(|| other::unavailable("VERIFIER_UNAVAILABLE", "no verifier connection"))?;
                self.emit(now_ms, Event::new(EventType::VerifyProgress).detail(json!({"semantic_ir_sha256": sem, "state": "requested"})));
                let env = v.certify(&json!({"semantic_ir": String::from_utf8_lossy(&graft_ir::semantic_ir_jcs(&typed).unwrap_or_default()), "graft_id": ir.get("graft_id")})).map_err(|e| other::unavailable("VERIFIER_FAILED", e))?;
                (env, ir.clone(), false)
            }
        };
        let gid = self.register(&full_ir, cert, caller, None, catalog, now_ms)?;
        let r = self.grafts.get(&gid).ok_or_else(|| other::internal("registered graft vanished"))?;
        Ok(json!({"graft_id": gid, "cert_sha256": r.cert.cert_sha256, "tier": r.tier.as_str(), "label": if catalog { "Recorded" } else { "Live" }}))
    }
}

fn same_room(caller: &Identity, room_session: &str) -> Result<(), Reject> {
    if caller.id == room_session {
        Ok(())
    } else {
        Err(other::forbidden("the room token belongs to another room"))
    }
}

fn cheat_graft_id(ir: &GraftIr) -> String {
    graft_ir::ir_value(ir).ok().and_then(|v| v.get("graft_id").and_then(Value::as_str).map(str::to_string)).unwrap_or_default()
}
