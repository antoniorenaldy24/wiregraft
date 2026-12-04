//! The real data-plane adapters and the on-disk configuration for the binaries.
//!
//! `LivePlane` talks to Envoy admin over a stream the caller opens (a Unix socket in the container), pushes
//! ECDS with option F (`FileEcds`), and sends canaries and retire probes as HTTP/1.1 over TCP to the Envoy
//! listener, the reference path and the fixed backend. None of this has run against a real Envoy yet
//! `[VERIFY-BUILD: GO-3, GO-5, GO-14]`.

use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use ed25519_dalek::VerifyingKey;
use serde::Deserialize;
use serde_json::Value;
use wg_verifier::dsse::Envelope;
use wg_verifier::policy::ResponsePolicy;

use crate::canary::{CanaryClient, CanaryKind, CanaryResponse, CanaryTarget, CANARY_CLIENT_ID, CANARY_HEADER};
use crate::certs::VerifierAllowlist;
use crate::controller::{CatalogEntry, ControllerConfig, RetireProbe};
use crate::ecds::{EcdsResource, EcdsSink, FileEcds, WasmModule};
use crate::envoy::{parse_stats_json, EnvoyAdmin};
use crate::http::request;
use crate::policyfile::{Approvers, Revocations};
use crate::profile::ProfileName;
use crate::types::RouteEntry;

pub trait Duplex: Read + Write {}
impl<T: Read + Write> Duplex for T {}

pub type Connector = Box<dyn FnMut() -> std::io::Result<Box<dyn Duplex>> + Send>;

pub const MAX_ADMIN_RESPONSE: usize = 32 << 20;

pub struct LivePlane {
    pub admin: Connector,
    pub ecds: FileEcds,
    /// Through `envoy-live` (the graft).
    pub graft: Connector,
    /// The reference path (`envoy-ref`), for "matches the reference after response normalization".
    pub reference: Connector,
    /// The fixed backend, directly (retire probe).
    pub fixed_backend: Connector,
    pub host: String,
    pub response_policy: ResponsePolicy,
    pub routes: Vec<RouteEntry>,
}

impl LivePlane {
    fn admin_get(&mut self, path: &str) -> Result<Vec<u8>, String> {
        let mut s = (self.admin)().map_err(|e| format!("admin: {e}"))?;
        let r = request(&mut s, "GET", "admin", path, &[], b"", MAX_ADMIN_RESPONSE)?;
        if r.status != 200 {
            return Err(format!("admin {path}: {}", r.status));
        }
        Ok(r.body)
    }

    fn send_to(c: &mut Connector, host: &str, t: &CanaryTarget, body: &[u8], extra: &[(String, String)]) -> Result<crate::http::ClientResponse, String> {
        let mut s = c().map_err(|e| e.to_string())?;
        let mut headers = vec![("content-type".to_string(), t.media_type.clone()), (CANARY_HEADER.to_string(), CANARY_CLIENT_ID.to_string())];
        headers.extend(extra.iter().cloned());
        request(&mut s, &t.method, host, &t.path, &headers, body, 1 << 20)
    }
}

impl EnvoyAdmin for LivePlane {
    fn stats(&mut self) -> Result<BTreeMap<String, u64>, String> {
        let b = self.admin_get("/stats?format=json")?;
        let v: Value = serde_json::from_slice(&b).map_err(|e| e.to_string())?;
        Ok(parse_stats_json(&v))
    }

    fn config_dump(&mut self) -> Result<Value, String> {
        serde_json::from_slice(&self.admin_get("/config_dump")?).map_err(|e| e.to_string())
    }

    fn runtime(&mut self) -> Result<Value, String> {
        serde_json::from_slice(&self.admin_get("/runtime")?).map_err(|e| e.to_string())
    }

    fn runtime_modify(&mut self, key: &str, value: &str) -> Result<(), String> {
        let ok = |c: char| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-');
        if !key.chars().all(ok) || !value.chars().all(ok) {
            return Err("runtime key or value has characters outside [A-Za-z0-9._-]".into());
        }
        let mut s = (self.admin)().map_err(|e| format!("admin: {e}"))?;
        let r = request(&mut s, "POST", "admin", &format!("/runtime_modify?{key}={value}"), &[], b"", 1 << 16)?;
        if r.status == 200 {
            Ok(())
        } else {
            Err(format!("runtime_modify: {}", r.status))
        }
    }
}

impl EcdsSink for LivePlane {
    fn push(&mut self, r: &EcdsResource) -> Result<(), String> {
        self.ecds.push(r)
    }
}

impl CanaryClient for LivePlane {
    fn send(&mut self, kind: CanaryKind, t: &CanaryTarget) -> Result<CanaryResponse, String> {
        let body = t.body(kind).to_vec();
        let extra = if kind == CanaryKind::Drift { t.drift_headers.clone() } else { Vec::new() };
        let host = self.host.clone();
        let g = Self::send_to(&mut self.graft, &host, t, &body, &extra)?;
        let r = Self::send_to(&mut self.reference, &host, t, &body, &extra)?;
        let route = self.routes.iter().find(|x| x.matches(&t.method, &t.path));
        let norm = |b: &[u8]| route.map(|rt| wg_verifier::backend::normalize_response(b, &self.response_policy, &rt.schema)).unwrap_or_else(|| b.to_vec());
        let accepted = (200..300).contains(&g.status)
            && route.and_then(|rt| rt.schema.success.as_ref()).is_none_or(|s| serde_json::from_slice::<Value>(&g.body).is_ok_and(|v| wg_verifier::schema::validates(s, &v)));
        Ok(CanaryResponse {
            status: g.status,
            matches_reference: g.status == r.status && norm(&g.body) == norm(&r.body),
            accepted,
            local_reply: g.header("x-wiregraft-local").is_some(),
        })
    }
}

impl RetireProbe for LivePlane {
    fn probe_direct(&mut self, method: &str, path: &str, media_type: &str, body: &[u8]) -> Result<bool, String> {
        let mut s = (self.fixed_backend)().map_err(|e| e.to_string())?;
        let r = request(&mut s, method, &self.host, path, &[("content-type".into(), media_type.into())], body, 1 << 20)?;
        Ok((200..300).contains(&r.status))
    }
}

// ---------------------------------------------------------------------- configuration files

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RouteFile {
    pub route_id: String,
    pub method: String,
    pub path: String,
    pub guardable: bool,
    pub slot_id: String,
    /// OpenAPI document (JSON).
    pub openapi: PathBuf,
    pub sample_body: Value,
    #[serde(default)]
    pub extra_endpoints: Vec<(String, String)>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VerifierKeyFile {
    pub keyid: String,
    /// Base64 Ed25519 public key.
    pub public_key: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ModuleFile {
    pub name: String,
    pub sha256: String,
    pub path: PathBuf,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CatalogFile {
    pub ir: PathBuf,
    pub cert: PathBuf,
}

/// `wg-controller.json`. Holds no secret: the ledger key is a separate secret file.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ControllerFile {
    pub profile: ProfileName,
    pub audience: String,
    pub routes: Vec<RouteFile>,
    pub verifier_keys: Vec<VerifierKeyFile>,
    pub approvers: PathBuf,
    pub revocations: PathBuf,
    pub modules: Vec<ModuleFile>,
    pub interpreter_certs: Vec<PathBuf>,
    #[serde(default)]
    pub catalog: Vec<CatalogFile>,
    pub on_configure_delta: u64,
    /// `demo` profile only: the fuzzing threshold of check 10. The local stack's stand-in interpreter
    /// certificate (`wg-demo-init`) records the fuzzing actually done, which is none so far
    /// (`scripts/build-wasm.ps1`), so the demo sets 0. Refused under any other profile.
    #[serde(default)]
    pub demo_min_fuzz_cpu_hours: Option<f64>,
}

/// Apply `demo_min_fuzz_cpu_hours`: only under the `demo` profile, only a finite value ≥ 0. The required
/// interpreter properties (I-4, I-15, I-16) are never relaxed.
pub fn apply_demo_fuzz_threshold(profile: ProfileName, value: Option<f64>, t: &mut crate::certs::InterpreterThresholds) -> Result<(), String> {
    let Some(h) = value else { return Ok(()) };
    if profile != ProfileName::Demo {
        return Err("demo_min_fuzz_cpu_hours is only accepted under the demo profile".into());
    }
    if !(h.is_finite() && h >= 0.0) {
        return Err(format!("demo_min_fuzz_cpu_hours must be a finite number >= 0, got {h}"));
    }
    t.min_fuzz_cpu_hours = h;
    Ok(())
}

fn read(p: &Path) -> Result<Vec<u8>, String> {
    std::fs::read(p).map_err(|e| format!("{}: {e}", p.display()))
}

fn envelope(p: &Path) -> Result<Envelope, String> {
    let v: Value = serde_json::from_slice(&read(p)?).map_err(|e| format!("{}: {e}", p.display()))?;
    Envelope::from_json(&v).map_err(|e| format!("{}: {e}", p.display()))
}

/// Check a module file against its declared hash before it can ever be pushed.
pub fn verify_module(m: &ModuleFile) -> Result<WasmModule, String> {
    let bytes = read(&m.path)?;
    let sha = crate::canon::sha256_hex(&bytes);
    if bytes.is_empty() || sha != m.sha256 {
        return Err(format!("{} hashes to {sha}, the configuration says {}", m.path.display(), m.sha256));
    }
    Ok(WasmModule { name: m.name.clone(), sha256: sha, path: m.path.display().to_string() })
}

fn load_routes(files: Vec<RouteFile>, at: &dyn Fn(&Path) -> PathBuf) -> Result<Vec<RouteEntry>, String> {
    let mut out = Vec::new();
    for r in files {
        let spec = read(&at(&r.openapi))?;
        let schema = wg_verifier::schema::RouteSchema::from_spec(&spec, &r.method, &r.path).map_err(|e| e.to_string())?;
        out.push(RouteEntry {
            route_id: r.route_id,
            method: r.method,
            path: r.path,
            guardable: r.guardable,
            slot_id: r.slot_id,
            schema,
            openapi_spec_sha256: crate::canon::sha256_hex(&spec),
            sample_body: r.sample_body,
            extra_endpoints: r.extra_endpoints,
        });
    }
    Ok(out)
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct D1TokenFile {
    pub token_id: String,
    /// SHA-256 of the token; the token itself is never stored.
    pub token_sha256: String,
    #[serde(default)]
    pub bind_client_cert_sha256: Option<String>,
    #[serde(default)]
    pub bind_source_ip: Option<String>,
}

/// `wg-api.json`. Public data only: token hashes, route specs, approver public keys.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ApiFile {
    pub d1_tokens: Vec<D1TokenFile>,
    pub routes: Vec<RouteFile>,
    pub approvers: PathBuf,
    /// Peers allowed to set `x-client-cert-sha256` and `x-forwarded-for` (the reverse proxy).
    #[serde(default)]
    pub trusted_proxies: Vec<String>,
}

pub fn load_api_config(path: &Path) -> Result<(crate::api::ApiConfig, Vec<String>), String> {
    let base = path.parent().unwrap_or(Path::new("."));
    let at = |p: &Path| if p.is_absolute() { p.to_path_buf() } else { base.join(p) };
    let f: ApiFile = serde_json::from_slice(&read(path)?).map_err(|e| format!("{}: {e}", path.display()))?;
    let mut cfg = crate::api::ApiConfig::default();
    for t in f.d1_tokens {
        let binding = match (t.bind_client_cert_sha256, t.bind_source_ip) {
            (Some(c), None) => crate::api::Binding::ClientCert(c),
            (None, Some(ip)) => crate::api::Binding::SourceIp(ip),
            _ => return Err(format!("D1 token {} must be bound to exactly one of a client certificate or a source IP", t.token_id)),
        };
        if !crate::canon::is_hex64(&t.token_sha256) {
            return Err(format!("D1 token {}: token_sha256 is not a SHA-256", t.token_id));
        }
        cfg.d1_tokens.push(crate::api::D1Token { token_id: t.token_id, token_sha256: t.token_sha256, binding });
    }
    cfg.routes = load_routes(f.routes, &at)?;
    cfg.approvers = Approvers::parse(&String::from_utf8_lossy(&read(&at(&f.approvers))?))?;
    Ok((cfg, f.trusted_proxies))
}

/// Load `wg-controller.json` and every file it names. Relative paths are relative to the file.
pub fn load_controller_config(path: &Path) -> Result<ControllerConfig, String> {
    let base = path.parent().unwrap_or(Path::new("."));
    let at = |p: &Path| if p.is_absolute() { p.to_path_buf() } else { base.join(p) };
    let f: ControllerFile = serde_json::from_slice(&read(path)?).map_err(|e| format!("{}: {e}", path.display()))?;
    let mut c = ControllerConfig::new(f.profile, &f.audience);
    c.routes = load_routes(f.routes, &at)?;
    let mut keys = Vec::new();
    for k in f.verifier_keys {
        let raw = STANDARD.decode(&k.public_key).map_err(|_| "verifier public_key is not base64".to_string())?;
        let arr = <[u8; 32]>::try_from(raw.as_slice()).map_err(|_| "verifier public_key must be 32 bytes".to_string())?;
        keys.push((k.keyid, VerifyingKey::from_bytes(&arr).map_err(|e| e.to_string())?));
    }
    c.verifier_keys = VerifierAllowlist::new(keys);
    c.approvers = Approvers::parse(&String::from_utf8_lossy(&read(&at(&f.approvers))?))?;
    c.revocations = Revocations::parse(&String::from_utf8_lossy(&read(&at(&f.revocations))?))?;
    for m in f.modules {
        c.modules.push(verify_module(&ModuleFile { path: at(&m.path), ..m })?);
    }
    for p in f.interpreter_certs {
        c.interpreter_certs.push(envelope(&at(&p))?);
    }
    for cat in f.catalog {
        let ir: Value = serde_json::from_slice(&read(&at(&cat.ir))?).map_err(|e| e.to_string())?;
        c.catalog.push(CatalogEntry { ir, cert: envelope(&at(&cat.cert))? });
    }
    c.on_configure_delta = f.on_configure_delta;
    apply_demo_fuzz_threshold(f.profile, f.demo_min_fuzz_cpu_hours, &mut c.interpreter_thresholds)?;
    Ok(c)
}
