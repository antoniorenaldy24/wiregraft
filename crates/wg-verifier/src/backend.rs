//! Real-backend differential, I-14 (design §6.5, REQ-V-02).
//!
//! Two identical backend instances (`backend-direct`, `backend-via-graft`) start from the same snapshot
//! and are reset per batch, or per case on routes with uniqueness constraints. Both run on tmpfs with
//! access logs off. The checks are written against `BackendPair`; `ModelBackendPair` is a native model
//! used by the tests. A GO-1 run implements the trait over the pinned backend containers (`[VERIFY-BUILD]`).

use std::collections::{BTreeMap, BTreeSet};

use graft_ir::Tier;
use serde_json::{json, Value};

use crate::error::VerifyError;
use crate::evidence::{shrink, Failure};
use crate::gen::{gen_directed, gen_iid, Case, Corpus, GenSpec, Kind, INT_EDGES};
use crate::model::NativeFilter;
use crate::pipeline::{Framing, Mode, Pipeline, Request, UpstreamProto};
use crate::policy::ResponsePolicy;
use crate::rng::Rng;
use crate::schema::{validates, RouteSchema};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BackendRequest {
    pub method: String,
    pub path: String,
    pub content_type: Option<String>,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BackendResponse {
    pub status: u16,
    pub body: Vec<u8>,
    /// The upstream timed out or reset: counts as a failure for Block (F), not a status.
    pub upstream_failure: bool,
}

/// Facts about the backend setup that REQ-V-02.1 requires.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BackendSetup {
    pub tmpfs: bool,
    pub access_logs_off: bool,
    pub snapshot_digest_direct: String,
    pub snapshot_digest_via_graft: String,
    pub image_digest: String,
    pub commit: String,
    /// `real-oss` only if GO-1 passed, otherwise `our-test-backend`.
    pub label: &'static str,
    /// Routes with uniqueness constraints reset before every case.
    pub reset_per_case: bool,
}

pub trait BackendPair {
    fn setup(&self) -> BackendSetup;
    /// Restore both instances to the snapshot.
    fn reset(&mut self) -> Result<(), String>;
    fn direct(&mut self, req: &BackendRequest) -> BackendResponse;
    /// The same request through `envoy-graft` in ENFORCE.
    fn via_graft(&mut self, req: &BackendRequest) -> BackendResponse;
    /// Name of the backend's own JSON parser, for `parsers_checked` (I-2B-D MUST).
    fn parser_name(&self) -> String;
}

/// REQ-V-02.1: identical snapshots, tmpfs, access logs off.
pub fn check_setup(s: &BackendSetup) -> Result<(), VerifyError> {
    let mut problems = Vec::new();
    if !s.tmpfs {
        problems.push("the backends do not run on tmpfs");
    }
    if !s.access_logs_off {
        problems.push("backend access logs are on (raw corpus bytes could reach disk, REQ-V-10)");
    }
    if s.snapshot_digest_direct != s.snapshot_digest_via_graft || s.snapshot_digest_direct.is_empty() {
        problems.push("the two instances do not start from the same snapshot");
    }
    if !crate::interp::is_image_digest(&s.image_digest) {
        problems.push("backend image digest is not sha256:<hex>");
    }
    if problems.is_empty() {
        Ok(())
    } else {
        Err(VerifyError::BackendSetup(problems.join("; ")))
    }
}

/// F for Normalize: {400, 422}. For Block: {5xx, upstream timeout, upstream reset}.
pub fn in_failure_set(tier: Tier, r: &BackendResponse) -> bool {
    match tier {
        Tier::Normalize => matches!(r.status, 400 | 422),
        _ => r.status >= 500 || r.upstream_failure,
    }
}

/// Response normalization (`policy/response-normalization.toml` plus fields derived from the spec).
pub fn normalize_response(body: &[u8], policy: &ResponsePolicy, schema: &RouteSchema) -> Vec<u8> {
    let mut volatile: BTreeSet<String> = policy.fields.clone();
    if policy.derive_from_spec {
        volatile.extend(schema.volatile_response_keys());
    }
    fn strip(v: &mut Value, keys: &BTreeSet<String>) {
        match v {
            Value::Object(m) => {
                m.retain(|k, _| !keys.contains(k));
                m.values_mut().for_each(|x| strip(x, keys));
            }
            Value::Array(a) => a.iter_mut().for_each(|x| strip(x, keys)),
            _ => {}
        }
    }
    match serde_json::from_slice::<Value>(body) {
        Ok(mut v) => {
            strip(&mut v, &volatile);
            serde_json::to_vec(&v).unwrap_or_else(|_| body.to_vec())
        }
        Err(_) => body.to_vec(),
    }
}

/// Accepted: not in F, not 5xx, and the body validates against the declared success schema when one exists.
fn accepted(tier: Tier, r: &BackendResponse, schema: &RouteSchema) -> bool {
    if in_failure_set(tier, r) || r.status >= 500 || r.upstream_failure {
        return false;
    }
    if (200..300).contains(&r.status) {
        if let Some(s) = &schema.success {
            return serde_json::from_slice::<Value>(&r.body).is_ok_and(|v| validates(s, &v));
        }
        return true;
    }
    false
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BackendReport {
    /// (a) healthy requests, direct vs via graft.
    pub identity_checked: u64,
    /// (b) Normalize outputs the backend accepted.
    pub outputs_accepted: u64,
    /// (b) lexical inputs the graft left alone (informational: nothing to fix).
    pub left_alone: u64,
    /// (c) Block triggers the backend rejected or crashed on.
    pub triggers_rejected: u64,
    /// Not accepted and not failure (401, 403, 404, 409), reported separately.
    pub other_status: BTreeMap<u16, u64>,
    pub failures: u64,
    pub edge_values_exercised: Vec<String>,
    pub parser: String,
    pub response_normalization_sha256: String,
}

fn to_req(spec: &GenSpec, method: &str, path: &str, media: &str, case: &Case) -> BackendRequest {
    let _ = spec;
    BackendRequest {
        method: method.to_string(),
        path: path.to_string(),
        content_type: Some(media.to_string()),
        headers: case.headers.clone(),
        body: case.body.clone(),
    }
}

/// Run I-14 (a), (b), (c). Returns the first failure with a shrunk counterexample.
#[allow(clippy::too_many_arguments)] // one call per GO run; a config struct would only rename the arguments
pub fn run_backend_differential(
    pair: &mut dyn BackendPair,
    spec: &GenSpec,
    tier: Tier,
    method: &str,
    path: &str,
    media: &str,
    corpus: &Corpus,
    response_policy: &ResponsePolicy,
    seed: u64,
    iid_cases: u64,
    batch: u64,
) -> Result<BackendReport, VerifyError> {
    let setup = pair.setup();
    check_setup(&setup)?;
    let mut rep = BackendReport { parser: pair.parser_name(), response_normalization_sha256: response_policy.sha256.clone(), ..Default::default() };
    let wrap = |f: Failure| VerifyError::EvidenceFailed(Box::new(f.with_seed(seed)));
    let mut rng = Rng::new(seed ^ 0xB4C4);
    let mut since_reset = u64::MAX;
    let bump = |pair: &mut dyn BackendPair, since: &mut u64| -> Result<(), VerifyError> {
        if setup.reset_per_case || *since >= batch.max(1) {
            pair.reset().map_err(|e| VerifyError::BackendSetup(format!("reset failed: {e}")))?;
            *since = 0;
        }
        *since += 1;
        Ok(())
    };

    // Directed edges first: int32/int64 edge values are always present (REQ-V-02.3), whatever the schema says.
    let directed = gen_directed(spec);
    if tier == Tier::Normalize {
        for e in INT_EDGES {
            if !directed.iter().any(|c| c.label == format!("edge quoted {e}")) {
                return Err(VerifyError::BadRequest(format!("the directed set lacks the edge value {e}")));
            }
        }
        rep.edge_values_exercised = INT_EDGES.iter().map(|s| s.to_string()).collect();
    }

    // (a) healthy corpus and iid healthy cases: same status, same normalized body.
    let mut healthy: Vec<Case> =
        corpus.items.iter().map(|b| Case { kind: Kind::Healthy, body: b.clone(), headers: Vec::new(), clean: false, valid_shape: false, label: "corpus".into() }).collect();
    healthy.extend((0..iid_cases).map(|_| gen_iid(spec, &mut rng)).filter(|c| c.kind == Kind::Healthy));
    healthy.extend(directed.iter().filter(|c| c.kind == Kind::Healthy).cloned());
    for case in &healthy {
        bump(pair, &mut since_reset)?;
        let req = to_req(spec, method, path, media, case);
        let (d, g) = (pair.direct(&req), pair.via_graft(&req));
        let same = d.status == g.status && normalize_response(&d.body, response_policy, &spec.schema) == normalize_response(&g.body, response_policy, &spec.schema);
        if !same {
            return Err(wrap(
                Failure::new("I-14", "ENFORCE", format!("(a) direct answered {}, via graft {}; normalized bodies {}", d.status, g.status, if d.status == g.status { "differ" } else { "not compared" }))
                    .with_input(case.body.clone(), "I-14(a) healthy request"),
            ));
        }
        *rep.other_status.entry(d.status).or_insert(0) += u64::from(matches!(d.status, 401 | 403 | 404 | 409));
        rep.identity_checked += 1;
    }
    rep.other_status.retain(|_, n| *n > 0);

    match tier {
        Tier::Normalize => {
            // (b) every output the graft produced is Accepted by the backend.
            let mut cases: Vec<Case> = directed.iter().filter(|c| c.kind == Kind::Drift && c.valid_shape).cloned().collect();
            let mut r2 = Rng::new(seed ^ 0xD81F);
            cases.extend((0..iid_cases).map(|_| gen_iid(spec, &mut r2)).filter(|c| c.kind == Kind::Drift && c.valid_shape));
            for case in &cases {
                bump(pair, &mut since_reset)?;
                let req = to_req(spec, method, path, media, case);
                let acted = graft_output_differs(spec, method, path, media, case);
                if !acted {
                    rep.left_alone += 1;
                    continue;
                }
                let g = pair.via_graft(&req);
                if !accepted(tier, &g, &spec.schema) {
                    let mut fails = |cand: &[u8]| {
                        let c = Case { body: cand.to_vec(), ..case.clone() };
                        if !graft_output_differs(spec, method, path, media, &c) {
                            return false;
                        }
                        if pair.reset().is_err() {
                            return false;
                        }
                        let r = pair.via_graft(&to_req(spec, method, path, media, &c));
                        !accepted(tier, &r, &spec.schema)
                    };
                    let shrunk = shrink(&case.body, 500, &mut fails);
                    return Err(wrap(Failure::new("I-14", "ENFORCE", format!("(b) a Normalize output was not Accepted: status {} ({})", g.status, case.label)).with_input(shrunk, case.label.clone())));
                }
                rep.outputs_accepted += 1;
            }
        }
        _ => {
            // (c) every Block trigger input sent directly is rejected or crashes the backend.
            for case in directed.iter().filter(|c| c.kind == Kind::Poison) {
                bump(pair, &mut since_reset)?;
                let r = pair.direct(&to_req(spec, method, path, media, case));
                if (200..300).contains(&r.status) {
                    return Err(wrap(
                        Failure::new("I-14", "ENFORCE", format!("(c) the backend accepted the trigger input with status {}: the trigger is invalid for this backend (needs an amendment or is REFUSE)", r.status))
                            .with_input(case.body.clone(), case.label.clone()),
                    ));
                }
                rep.triggers_rejected += 1;
            }
        }
    }
    Ok(rep)
}

/// Would the graft's ENFORCE output differ from the input? Uses the same native model the pipeline runs.
fn graft_output_differs(spec: &GenSpec, method: &str, path: &str, media: &str, case: &Case) -> bool {
    let mut cfg = match tokenizer::Config::new(spec.max_spans.max(1)) {
        Ok(c) => c,
        Err(_) => return false,
    };
    for p in &spec.pointers {
        if let Some(rule) = spec.schema.int_rule(p) {
            let _ = cfg.add_int(p, rule);
        }
    }
    let f = NativeFilter::from_config(cfg, method, path, &[media], "probe");
    let req = Request::new(method, path, Some(media), &case.body, Framing::H1ContentLength);
    f.run(Mode::Enforce, UpstreamProto::H1, &req).upstream.is_some_and(|u| u.body != case.body)
}

// ------------------------------------------------------------------ native model

/// A small backend model: a JSON API validating against the route schema, with switches for the ways a
/// real backend disagrees with its own spec.
#[derive(Debug, Clone)]
pub struct ModelBackend {
    pub schema: RouteSchema,
    /// Parses integers as int32 and crashes (500) on anything wider, whatever the spec says.
    pub parses_int32: bool,
    /// Accepts strings with an embedded NUL.
    pub accepts_nul: bool,
    /// Maximum nesting it parses before answering 400.
    pub max_depth: u64,
    pub rejects_encoded: bool,
    pub max_body: usize,
    salt: String,
    counter: u64,
}

impl ModelBackend {
    pub fn new(schema: RouteSchema, salt: &str) -> ModelBackend {
        ModelBackend { schema, parses_int32: false, accepts_nul: false, max_depth: 100, rejects_encoded: true, max_body: 1 << 20, salt: salt.to_string(), counter: 0 }
    }

    pub fn handle(&mut self, req: &BackendRequest) -> BackendResponse {
        let resp = |status: u16, body: Vec<u8>| BackendResponse { status, body, upstream_failure: false };
        if req.headers.iter().any(|(k, v)| k == "content-encoding" && !v.eq_ignore_ascii_case("identity")) && self.rejects_encoded {
            return resp(415, Vec::new());
        }
        if req.body.len() > self.max_body {
            return resp(413, Vec::new());
        }
        if crate::model::max_depth(&req.body) > self.max_depth {
            return resp(400, Vec::new());
        }
        let Ok(v) = serde_json::from_slice::<Value>(&req.body) else { return resp(400, b"{\"error\":\"bad json\"}".to_vec()) };
        if self.parses_int32 && has_wide_int(&v) {
            return resp(500, b"{\"error\":\"internal\"}".to_vec());
        }
        if !self.accepts_nul && has_nul(&v) {
            return resp(400, Vec::new());
        }
        if !validates(&self.schema.request, &v) {
            return resp(422, b"{\"error\":\"schema\"}".to_vec());
        }
        self.counter += 1;
        let mut out = match v {
            Value::Object(m) => m,
            _ => serde_json::Map::new(),
        };
        out.insert("id".into(), json!(format!("{}-{}", self.salt, self.counter)));
        out.insert("created_at".into(), json!(format!("2026-12-03T00:00:{:02}Z", self.counter % 60)));
        resp(201, serde_json::to_vec(&Value::Object(out)).unwrap_or_default())
    }
}

fn has_wide_int(v: &Value) -> bool {
    match v {
        Value::Number(n) => n.as_i64().is_some_and(|i| i32::try_from(i).is_err()),
        Value::Array(a) => a.iter().any(has_wide_int),
        Value::Object(m) => m.values().any(has_wide_int),
        _ => false,
    }
}

fn has_nul(v: &Value) -> bool {
    match v {
        Value::String(s) => s.contains('\0'),
        Value::Array(a) => a.iter().any(has_nul),
        Value::Object(m) => m.values().any(has_nul),
        _ => false,
    }
}

pub struct ModelBackendPair {
    pub direct_instance: ModelBackend,
    pub graft_instance: ModelBackend,
    pub graft: NativeFilter,
    pub setup: BackendSetup,
    pub resets: u64,
}

impl ModelBackendPair {
    pub fn new(backend: ModelBackend, graft: NativeFilter) -> ModelBackendPair {
        let mut a = backend.clone();
        a.salt = "direct".into();
        let mut b = backend;
        b.salt = "graft".into();
        ModelBackendPair {
            direct_instance: a,
            graft_instance: b,
            graft,
            setup: BackendSetup {
                tmpfs: true,
                access_logs_off: true,
                snapshot_digest_direct: "snapshot-0".into(),
                snapshot_digest_via_graft: "snapshot-0".into(),
                image_digest: format!("sha256:{}", "ab".repeat(32)),
                commit: "native-model".into(),
                label: "our-test-backend",
                reset_per_case: false,
            },
            resets: 0,
        }
    }
}

impl BackendPair for ModelBackendPair {
    fn setup(&self) -> BackendSetup {
        self.setup.clone()
    }

    fn reset(&mut self) -> Result<(), String> {
        self.direct_instance.counter = 0;
        self.graft_instance.counter = 0;
        self.resets += 1;
        Ok(())
    }

    fn direct(&mut self, req: &BackendRequest) -> BackendResponse {
        self.direct_instance.handle(req)
    }

    fn via_graft(&mut self, req: &BackendRequest) -> BackendResponse {
        let mut r = Request::new(&req.method, &req.path, req.content_type.as_deref(), &req.body, Framing::H1ContentLength);
        for (k, v) in &req.headers {
            r = r.with_header(k, v);
        }
        let o = self.graft.run(Mode::Enforce, UpstreamProto::H1, &r);
        if let Some(status) = o.reply {
            return BackendResponse { status, body: Vec::new(), upstream_failure: false };
        }
        match o.upstream {
            Some(u) => {
                let headers = u.headers.iter().filter(|(k, _)| k == "content-encoding").cloned().collect();
                self.graft_instance.handle(&BackendRequest { method: u.method, path: u.target, content_type: req.content_type.clone(), headers, body: u.body })
            }
            None => BackendResponse { status: 502, body: Vec::new(), upstream_failure: true },
        }
    }

    fn parser_name(&self) -> String {
        "model-backend (serde_json)".into()
    }
}
