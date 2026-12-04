//! `wg-demo-init`: the configuration of the local demo stack (`make demo`, `deploy/docker-compose.demo.yml`).
//!
//! What it does, once per stack start:
//! 1. Generates an ephemeral verifier key in memory (the caller passes 32 random bytes). The private half is
//!    never written anywhere; only the public key goes into `wg-controller.json`.
//! 2. Issues a **stand-in** interpreter certificate for the real `wg-normalize.wasm` from facts it can check
//!    itself: the module hash, its imports and memory limit (parsed from the module), the build provenance of
//!    `scripts/build-wasm.ps1` when it matches the module, and the native property checks I-4, I-15, I-16.
//!    Facts nobody measured stay at their "not measured" values (0 fuzzing hours, no V8 timing, no fuel model,
//!    toolchain digest all zeros). The demo profile accepts 0 fuzzing hours (`demo_min_fuzz_cpu_hours`).
//! 3. Certifies the catalog IR (`ops/.kiro/specs/grafts/demo-normalize.json`) with the verifier's own pipeline
//!    against the **native model** (`HarnessKind::NativeModel`, `allow_native_model`): 10,000 independent cases
//!    plus directed and corpus cases. The certificate binds the plugin configuration hashes Layer 2 recomputes
//!    (`plugin_config` v2) and the effective configuration of `envoy-ref`, which must equal `envoy-live`'s
//!    (check 9).
//! 4. Writes `wg-controller.json`, `wg-api.json`, the certificates, the OpenAPI document and a summary.
//!
//! None of this is GO-2 evidence: the certificates come from an ephemeral demo key and native-model checks,
//! not from the real Envoy harness. The summary file and `deploy/demo/README.md` say so.

use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use ed25519_dalek::SigningKey;
use serde_json::{json, Value};
use wg_verifier::backend::{ModelBackend, ModelBackendPair};
use wg_verifier::cert::{build_gen_spec, certify_graft, certify_graft_with_seed, Audience, CertifyConfig, Harness, HarnessKind, Lifecycle, PluginConfigHashes, RuntimeFacts, DEMO_MIN_CASES};
use wg_verifier::custody::Custody;
use wg_verifier::dsse::{self, Envelope, INTERPRETER_PAYLOAD_TYPE};
use wg_verifier::gen::Corpus;
use wg_verifier::intake::{admit, ApiIdentity, IntakeEnv};
use wg_verifier::interp::{validate_interpreter_payload, InterpreterRegistry};
use wg_verifier::model::NativeFilter;
use wg_verifier::pipeline::Pipeline;
use wg_verifier::policy::{NormalizationPolicy, ResponsePolicy, DEFAULT_NORMALIZATION, DEFAULT_RESPONSE_NORMALIZATION};

use crate::canon::sha256_hex;
use crate::plugin::{all_modes, PluginContext};
use crate::policyfile::Approvers;
use crate::profile::{profile, ProfileName};

/// Imports `wg-normalize` must never have: it never replies locally and never resumes a stream itself.
const NORMALIZE_FORBIDDEN: [&str; 2] = ["proxy_send_local_response", "proxy_continue_stream"];
/// "Not measured" placeholder for a SHA-256 the schema requires.
const UNKNOWN_SHA: &str = "0000000000000000000000000000000000000000000000000000000000000000";
const UNKNOWN_COMMIT: &str = "0000000000000000000000000000000000000000";
/// Cases of the native interpreter property runs (I-4, I-15, I-16).
const PROPERTY_CASES: u64 = 64;

// ---------------------------------------------------------------------------------------------- wasm facts

struct Cursor<'a> {
    b: &'a [u8],
    at: usize,
}

impl<'a> Cursor<'a> {
    fn byte(&mut self) -> Result<u8, String> {
        let v = *self.b.get(self.at).ok_or("truncated module")?;
        self.at = self.at.checked_add(1).ok_or("offset overflow")?;
        Ok(v)
    }

    fn leb(&mut self) -> Result<u64, String> {
        let mut out: u64 = 0;
        for shift in (0..64).step_by(7) {
            let b = self.byte()?;
            out |= u64::from(b & 0x7f).checked_shl(shift).ok_or("LEB128 overflow")?;
            if b & 0x80 == 0 {
                return Ok(out);
            }
        }
        Err("LEB128 longer than 10 bytes".into())
    }

    fn take(&mut self, n: u64) -> Result<&'a [u8], String> {
        let n = usize::try_from(n).map_err(|_| "length overflow")?;
        let end = self.at.checked_add(n).ok_or("length overflow")?;
        let s = self.b.get(self.at..end).ok_or("truncated module")?;
        self.at = end;
        Ok(s)
    }

    fn name(&mut self) -> Result<String, String> {
        let n = self.leb()?;
        String::from_utf8(self.take(n)?.to_vec()).map_err(|_| "a name is not UTF-8".to_string())
    }

    /// Memory limits; returns the maximum, if declared.
    fn limits(&mut self) -> Result<Option<u64>, String> {
        let flags = self.byte()?;
        let _min = self.leb()?;
        Ok(if flags & 1 == 1 { Some(self.leb()?) } else { None })
    }
}

/// What the module itself says: its imports (`module`, `name`) and the maximum of its memory, in pages.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WasmFacts {
    pub imports: Vec<(String, String)>,
    pub memory_max_pages: Option<u64>,
}

/// Parse the import and memory sections of a WebAssembly binary.
pub fn wasm_facts(bytes: &[u8]) -> Result<WasmFacts, String> {
    if bytes.get(..8) != Some(b"\0asm\x01\0\0\0".as_slice()) {
        return Err("not a WebAssembly 1.0 binary".into());
    }
    let mut c = Cursor { b: bytes, at: 8 };
    let mut facts = WasmFacts { imports: Vec::new(), memory_max_pages: None };
    while c.at < bytes.len() {
        let id = c.byte()?;
        let size = c.leb()?;
        let body = c.take(size)?;
        let mut s = Cursor { b: body, at: 0 };
        match id {
            2 => {
                for _ in 0..s.leb()? {
                    let module = s.name()?;
                    let name = s.name()?;
                    match s.byte()? {
                        0 => {
                            s.leb()?;
                        }
                        1 => {
                            s.byte()?;
                            s.limits()?;
                        }
                        2 => facts.memory_max_pages = s.limits()?,
                        3 => {
                            s.byte()?;
                            s.byte()?;
                        }
                        k => return Err(format!("unknown import kind {k}")),
                    }
                    facts.imports.push((module, name));
                }
            }
            5 if s.leb()? > 0 => facts.memory_max_pages = s.limits()?,
            _ => {}
        }
    }
    Ok(facts)
}

// ---------------------------------------------------------------------------------------------- inputs

/// One interpreter module as Envoy and the controller see it.
#[derive(Debug, Clone)]
pub struct ModuleInput {
    /// `wg-normalize` or `wg-passthrough`.
    pub name: String,
    /// The path inside the containers (`vm_config.code.local.filename`).
    pub path: String,
    pub bytes: Vec<u8>,
    /// `<name>.provenance.json` from `scripts/build-wasm.ps1`, if present.
    pub provenance: Option<Value>,
}

#[derive(Debug, Clone)]
pub struct DemoInputs {
    /// `ops/openapi/sandbox-items.json`, exact bytes.
    pub openapi: Vec<u8>,
    /// The catalog IR with its `graft_id`.
    pub catalog_ir: Value,
    pub modules: Vec<ModuleInput>,
    /// `/config_dump` of `envoy-ref` (the same rendered configuration as `envoy-live`).
    pub ref_config_dump: Value,
    /// `policy/approvers.toml` text.
    pub approvers_toml: String,
    /// `sha256:<64 hex>` of the pinned Envoy image.
    pub envoy_image_digest: String,
    pub envoy_build_version: String,
    pub audience: String,
    /// Absolute directory of `approvers.toml` and `revocations.toml` inside the containers.
    pub policy_dir: String,
    pub now_s: u64,
    /// The ephemeral verifier key seed (32 random bytes). Never written anywhere.
    pub key_seed: [u8; 32],
    /// `None`: a fresh CSPRNG seed for the evidence run (the binary). Tests pass a fixed seed.
    pub evidence_seed: Option<u64>,
}

/// One file to write, relative to the output directory.
#[derive(Debug, Clone)]
pub struct OutFile {
    pub name: String,
    pub bytes: Vec<u8>,
}

#[derive(Debug, Clone)]
pub struct DemoOutput {
    pub files: Vec<OutFile>,
    pub verifier_keyid: String,
    pub graft_id: String,
    pub cert_sha256: String,
    pub summary: Value,
}

fn module<'a>(inp: &'a DemoInputs, name: &str) -> Result<&'a ModuleInput, String> {
    inp.modules.iter().find(|m| m.name == name).ok_or_else(|| format!("module {name} is missing"))
}

fn hex64_or(v: Option<&Value>, fallback: &str) -> String {
    v.and_then(Value::as_str).filter(|s| crate::canon::is_hex64(s)).map_or_else(|| fallback.to_string(), str::to_string)
}

fn pretty(v: &Value) -> Result<Vec<u8>, String> {
    let mut b = serde_json::to_vec_pretty(v).map_err(|e| e.to_string())?;
    b.push(b'\n');
    Ok(b)
}

// ---------------------------------------------------------------------------------------------- interpreter

/// The stand-in interpreter certificate payload for `m`, from facts checked here (see the module docs).
pub fn interpreter_payload(m: &ModuleInput, issued_at: &str, property_seed: u64) -> Result<Value, String> {
    let sha = sha256_hex(&m.bytes);
    let facts = wasm_facts(&m.bytes).map_err(|e| format!("{}: {e}", m.name))?;
    let mut imports: Vec<String> = Vec::new();
    for (module, name) in &facts.imports {
        if module != "env" || !name.starts_with("proxy_") {
            return Err(format!("{}: import {module}.{name} is outside the Proxy-Wasm ABI", m.name));
        }
        imports.push(name.clone());
    }
    imports.sort();
    imports.dedup();
    if m.name == "wg-normalize" {
        if let Some(bad) = imports.iter().find(|i| NORMALIZE_FORBIDDEN.contains(&i.as_str())) {
            return Err(format!("wg-normalize imports {bad}: refusing to certify it"));
        }
    }
    let max_pages = facts.memory_max_pages.filter(|p| (1..=65_536).contains(p)).ok_or_else(|| format!("{}: the module declares no memory maximum", m.name))?;
    // Build provenance counts only when it describes this exact module.
    let prov = m.provenance.as_ref().filter(|p| p.get("module_sha256").and_then(Value::as_str) == Some(sha.as_str()));
    let clean = prov.is_some_and(|p| p.get("working_tree_dirty") == Some(&Value::Bool(false)));
    let commit = prov
        .filter(|_| clean)
        .and_then(|p| p.get("source_commit").and_then(Value::as_str))
        .filter(|c| c.len() == 40 && c.bytes().all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase()))
        .unwrap_or(UNKNOWN_COMMIT);
    let properties = wg_verifier::checks::interpreter_properties(property_seed, PROPERTY_CASES).map_err(|f| format!("{} failed ({}): {}", f.invariant, f.mode, f.detail))?;
    let imports_sha = sha256_hex(imports.join("\n").as_bytes());
    let v = json!({
        "module_name": m.name,
        "module_sha256": sha,
        "unstripped_sha256": hex64_or(prov.and_then(|p| p.get("unstripped_sha256")), &sha),
        "source_commit": commit,
        "cargo_lock_sha256": hex64_or(prov.and_then(|p| p.get("cargo_lock_sha256")), UNKNOWN_SHA),
        "toolchain_image_digest": format!("sha256:{UNKNOWN_SHA}"),
        "imports_sha256": imports_sha,
        "imports": imports,
        "memory_max_pages": max_pages,
        "abi_path": "R",
        "fuzz_cpu_hours": 0.0,
        "fuel_model": {"a": 0.0, "b": 0.0, "unit": "fuel_per_byte"},
        "v8_timing": [],
        "properties_passed": properties,
        "issued_at": issued_at,
        "status": "active",
    });
    validate_interpreter_payload(&v)?;
    Ok(v)
}

fn sign(payload_type: &str, payload: &Value, key: &SigningKey, keyid: &str) -> Result<Envelope, String> {
    let jcs = dsse::canonical_json(payload).map_err(|e| e.to_string())?;
    Ok(dsse::sign(payload_type, &jcs, keyid, key))
}

// ---------------------------------------------------------------------------------------------- generate

/// Generate every file of the demo configuration. Pure apart from the CSPRNG when `evidence_seed` is `None`.
pub fn generate(inp: &DemoInputs) -> Result<DemoOutput, String> {
    let signing = SigningKey::from_bytes(&inp.key_seed);
    let public = signing.verifying_key();
    let keyid = format!("wg-demo-verifier-{}", sha256_hex(public.as_bytes()).get(..8).unwrap_or("0"));
    let custody = Custody::from_seed(inp.key_seed, &keyid);
    let now = crate::time::utc(inp.now_s);

    // Modules: both must be present; the passthrough needs no certificate.
    let normalize = module(inp, "wg-normalize")?;
    let passthrough = module(inp, "wg-passthrough")?;
    let normalize_sha = sha256_hex(&normalize.bytes);
    let property_seed = inp.key_seed.iter().fold(0u64, |a, b| a.rotate_left(8) ^ u64::from(*b));
    let ipayload = interpreter_payload(normalize, &now, property_seed)?;
    let icert = sign(INTERPRETER_PAYLOAD_TYPE, &ipayload, &signing, &keyid)?;
    let mut registry = InterpreterRegistry::new(public, &keyid);
    registry.add(&icert).map_err(|e| format!("interpreter certificate: {e}"))?;

    // Intake, exactly as the verifier admits a request from the controller.
    let ir = graft_ir::from_value(&inp.catalog_ir).map_err(|e| format!("catalog IR: {}: {e}", e.code()))?;
    let graft_id = inp.catalog_ir.get("graft_id").and_then(Value::as_str).ok_or("catalog IR has no graft_id")?.to_string();
    let irv = graft_ir::ir_value(&ir).map_err(|e| e.to_string())?;
    let s = |p: &str| irv.pointer(p).and_then(Value::as_str).unwrap_or("").to_string();
    let (method, path) = (s("/route_scope/method"), s("/route_scope/path"));
    let spec_sha = sha256_hex(&inp.openapi);
    if s("/openapi_spec_sha256") != spec_sha {
        return Err(format!("the catalog IR names OpenAPI {}, the document hashes to {spec_sha}", s("/openapi_spec_sha256")));
    }
    let effective = crate::envoy::effective_config_sha256(&inp.ref_config_dump)?;
    let approvers = Approvers::parse(&inp.approvers_toml)?;
    let amendments = approvers.amendment_registry();
    let semantic = graft_ir::semantic_ir_jcs(&ir).map_err(|e| e.to_string())?;
    let request = json!({
        "graft_id": graft_id,
        "semantic_ir": String::from_utf8_lossy(&semantic),
        "route_scope": {"method": method, "path": path},
        "openapi_spec_sha256": spec_sha,
        "envoy_effective_config_sha256": effective,
        "tier": "NORMALIZE",
    });
    let raw = serde_json::to_vec(&request).map_err(|e| e.to_string())?;
    let revoked = wg_verifier::policy::Revocations::default();
    let env = IntakeEnv { spec: &inp.openapi, approvers: &amendments, interpreters: &registry, revocations: &revoked, pinned_module_sha256: Some(&normalize_sha) };
    let adm = admit(&raw, &ApiIdentity::from_api("wg-demo-init").map_err(|e| e.to_string())?, &env).map_err(|e| format!("intake: {e}"))?;

    // Lifecycle and the plugin configurations Layer 2 recomputes (check 4).
    let ttl = irv.pointer("/policy/ttl_seconds").and_then(Value::as_u64).unwrap_or(3600);
    let not_before_s = inp.now_s.saturating_sub(60);
    let expires_at_s = inp.now_s.saturating_add(ttl);
    let ctx = PluginContext { schema: Some(&adm.schema), approvers: &approvers, expires_at_s, max_body: profile(ProfileName::Demo).max_body };
    let [off, observe, enforce] = all_modes(&ir, &ctx)?;

    // Evidence against the native model.
    let (spec, _, _, _) = build_gen_spec(&adm).map_err(|e| e.to_string())?;
    let base = NativeFilter::from_ir(&adm.ir, &adm.schema, "graft").map_err(|e| e.to_string())?;
    let reference = NativeFilter::passthrough("ref");
    let factory = base.clone();
    let with_expiry = move |e: u64| -> Box<dyn Pipeline> { Box::new(factory.clone().with_expiry(e)) };
    let mut pair = ModelBackendPair::new(ModelBackend::new(adm.schema.clone(), "b"), base.clone());
    let normalization = NormalizationPolicy::parse(DEFAULT_NORMALIZATION).map_err(|e| e.to_string())?;
    let response = ResponsePolicy::parse(DEFAULT_RESPONSE_NORMALIZATION).map_err(|e| e.to_string())?;
    let corpus = Corpus::synthetic(&spec, inp.evidence_seed.unwrap_or(property_seed), 30);
    let cfg = CertifyConfig {
        runtime: RuntimeFacts { envoy_image_digest: inp.envoy_image_digest.clone(), envoy_build_version: inp.envoy_build_version.clone(), v8_version: "not recorded (native model)".into() },
        lifecycle: Lifecycle { not_before: crate::time::utc(not_before_s), expires_at: crate::time::utc(expires_at_s) },
        plugin_config: PluginConfigHashes { off: off.sha256.clone(), observe: observe.sha256.clone(), enforce: enforce.sha256.clone() },
        audience: Audience { envoy_cluster: inp.audience.clone(), listener: "ingress_http".into() },
        normalization: &normalization,
        response: &response,
        corpus: &corpus,
        n_iid: DEMO_MIN_CASES,
        min_cases: DEMO_MIN_CASES,
        max_shrink_calls: 300,
        allow_native_model: true,
    };
    let harness = Harness { kind: HarnessKind::NativeModel, graft: &base, reference: &reference, with_expiry: &with_expiry, backend: &mut pair };
    let gcert = match inp.evidence_seed {
        Some(seed) => certify_graft_with_seed(&adm, harness, &cfg, &custody, seed),
        None => certify_graft(&adm, harness, &cfg, &custody),
    }
    .map_err(|e| format!("certification: {e}"))?;
    let cert_sha = sha256_hex(&gcert.payload_bytes().map_err(|e| e.to_string())?);
    let gpayload: Value = serde_json::from_slice(&gcert.payload_bytes().map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;

    // Configuration files.
    let route = json!({
        "route_id": "items_post",
        "method": method,
        "path": path,
        "guardable": true,
        "slot_id": "slot1",
        "openapi": "openapi/sandbox-items.json",
        "sample_body": {"name": "widget", "limit": 5},
    });
    let ir_file = format!("catalog/{graft_id}.ir.json");
    let cert_file = format!("catalog/{graft_id}.cert.json");
    let icert_file = "interpreter/wg-normalize.cert.json".to_string();
    let controller = json!({
        "profile": "demo",
        "audience": inp.audience,
        "routes": [route.clone()],
        "verifier_keys": [{"keyid": keyid, "public_key": STANDARD.encode(public.as_bytes())}],
        "approvers": format!("{}/approvers.toml", inp.policy_dir),
        "revocations": format!("{}/revocations.toml", inp.policy_dir),
        "modules": [
            {"name": "wg-normalize", "sha256": normalize_sha, "path": normalize.path},
            {"name": "wg-passthrough", "sha256": sha256_hex(&passthrough.bytes), "path": passthrough.path},
        ],
        "interpreter_certs": [icert_file],
        "catalog": [{"ir": ir_file, "cert": cert_file}],
        "on_configure_delta": 2,
        "demo_min_fuzz_cpu_hours": 0.0,
    });
    let api = json!({
        "d1_tokens": [],
        "routes": [route],
        "approvers": format!("{}/approvers.toml", inp.policy_dir),
        "trusted_proxies": [],
    });
    let interpreter_sha = sha256_hex(&dsse::canonical_json(&ipayload).map_err(|e| e.to_string())?);
    let summary = json!({
        "what": "Local demo stack configuration written by wg-demo-init.",
        "not_evidence": [
            "Certificates are signed by an ephemeral demo verifier key generated at start-up; its private half was never written.",
            "The graft certificate's checks ran against the verifier's native model of Envoy and of the backend (HarnessKind::NativeModel), not the GO-2 Envoy harness.",
            "The interpreter certificate is a stand-in: fuzzing hours, V8 timing, fuel model and toolchain digest are not measured (0 / empty / zeros).",
        ],
        "generated_at": now,
        "verifier_keyid": keyid,
        "graft_id": graft_id,
        "cert_sha256": cert_sha,
        "interpreter_cert_sha256": interpreter_sha,
        "envoy_effective_config_sha256": effective,
        "plugin_config_sha256": {"OFF": off.sha256, "OBSERVE": observe.sha256, "ENFORCE": enforce.sha256},
        "modules": {"wg-normalize": normalize_sha, "wg-passthrough": sha256_hex(&passthrough.bytes)},
        "verification": gpayload.get("verification").cloned().unwrap_or(Value::Null),
        "properties_passed": ipayload.get("properties_passed").cloned().unwrap_or(Value::Null),
        "imports": ipayload.get("imports").cloned().unwrap_or(Value::Null),
        "lifecycle": gpayload.get("lifecycle").cloned().unwrap_or(Value::Null),
    });
    let public_file = json!({"keyid": keyid, "public_key": STANDARD.encode(public.as_bytes()), "note": "ephemeral demo verifier key; the private half exists only in wg-demo-init's memory"});
    let files = vec![
        OutFile { name: "wg-controller.json".into(), bytes: pretty(&controller)? },
        OutFile { name: "wg-api.json".into(), bytes: pretty(&api)? },
        OutFile { name: "openapi/sandbox-items.json".into(), bytes: inp.openapi.clone() },
        OutFile { name: icert_file.clone(), bytes: pretty(&icert.to_json())? },
        OutFile { name: ir_file, bytes: pretty(&inp.catalog_ir)? },
        OutFile { name: cert_file, bytes: pretty(&gcert.to_json())? },
        OutFile { name: "verifier.pub.json".into(), bytes: pretty(&public_file)? },
        OutFile { name: "demo-summary.json".into(), bytes: pretty(&summary)? },
    ];
    Ok(DemoOutput { files, verifier_keyid: keyid, graft_id, cert_sha256: cert_sha, summary })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn leb(mut v: u64) -> Vec<u8> {
        let mut out = Vec::new();
        loop {
            let b = (v & 0x7f) as u8;
            v >>= 7;
            if v == 0 {
                out.push(b);
                return out;
            }
            out.push(b | 0x80);
        }
    }

    fn section(id: u8, body: &[u8]) -> Vec<u8> {
        let mut s = vec![id];
        s.extend(leb(body.len() as u64));
        s.extend_from_slice(body);
        s
    }

    fn name(s: &str) -> Vec<u8> {
        let mut v = leb(s.len() as u64);
        v.extend_from_slice(s.as_bytes());
        v
    }

    /// A minimal module: two function imports and a memory with min 17, max 256 pages.
    pub fn tiny_module(imports: &[&str]) -> Vec<u8> {
        let mut m = b"\0asm\x01\0\0\0".to_vec();
        m.extend(section(1, &[1, 0x60, 0, 0])); // one type: () -> ()
        let mut imp = leb(imports.len() as u64);
        for i in imports {
            imp.extend(name("env"));
            imp.extend(name(i));
            imp.extend([0, 0]);
        }
        m.extend(section(2, &imp));
        let mut mem = vec![1, 1];
        mem.extend(leb(17));
        mem.extend(leb(256));
        m.extend(section(5, &mem));
        m.extend(section(0, &[4, b'n', b'a', b'm', b'e', 1, 2, 3]));
        m
    }

    #[test]
    fn wasm_facts_reads_imports_and_the_memory_maximum() {
        let f = wasm_facts(&tiny_module(&["proxy_log", "proxy_get_buffer_bytes"])).expect("facts");
        assert_eq!(f.imports, vec![("env".to_string(), "proxy_log".to_string()), ("env".to_string(), "proxy_get_buffer_bytes".to_string())]);
        assert_eq!(f.memory_max_pages, Some(256));
    }

    #[test]
    fn wasm_facts_refuses_garbage_and_truncation() {
        assert!(wasm_facts(b"not wasm").is_err());
        let m = tiny_module(&["proxy_log"]);
        assert!(wasm_facts(&m[..m.len() - 3]).is_err());
        let mut bad = b"\0asm\x01\0\0\0".to_vec();
        bad.extend([2, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0x01]);
        assert!(wasm_facts(&bad).is_err());
    }

    #[test]
    fn the_stand_in_interpreter_payload_records_only_checked_facts() {
        let m = ModuleInput { name: "wg-normalize".into(), path: "/etc/wg/modules/wg-normalize.wasm".into(), bytes: tiny_module(&["proxy_log", "proxy_get_buffer_bytes"]), provenance: None };
        let p = interpreter_payload(&m, "2026-12-03T00:00:00Z", 7).expect("payload");
        assert_eq!(p["module_sha256"], json!(sha256_hex(&m.bytes)));
        assert_eq!(p["imports"], json!(["proxy_get_buffer_bytes", "proxy_log"]));
        assert_eq!(p["memory_max_pages"], json!(256));
        assert_eq!(p["fuzz_cpu_hours"], json!(0.0), "no fuzzing has been run");
        assert_eq!(p["v8_timing"], json!([]));
        assert_eq!(p["source_commit"], json!(UNKNOWN_COMMIT), "no provenance: commit unknown");
        let props: Vec<&str> = p["properties_passed"].as_array().expect("array").iter().filter_map(Value::as_str).collect();
        for want in ["I-4", "I-15", "I-16"] {
            assert!(props.contains(&want), "{props:?}");
        }
    }

    #[test]
    fn provenance_counts_only_for_the_exact_module_and_a_clean_tree() {
        let bytes = tiny_module(&["proxy_log"]);
        let sha = sha256_hex(&bytes);
        let prov = |module_sha: &str, dirty: bool| json!({"module_sha256": module_sha, "unstripped_sha256": "ab".repeat(32), "source_commit": "0123456789abcdef0123456789abcdef01234567", "working_tree_dirty": dirty, "cargo_lock_sha256": "cd".repeat(32)});
        let mk = |p: Value| ModuleInput { name: "wg-normalize".into(), path: String::new(), bytes: bytes.clone(), provenance: Some(p) };
        let good = interpreter_payload(&mk(prov(&sha, false)), "2026-12-03T00:00:00Z", 1).expect("payload");
        assert_eq!(good["source_commit"], json!("0123456789abcdef0123456789abcdef01234567"));
        assert_eq!(good["unstripped_sha256"], json!("ab".repeat(32)));
        let dirty = interpreter_payload(&mk(prov(&sha, true)), "2026-12-03T00:00:00Z", 1).expect("payload");
        assert_eq!(dirty["source_commit"], json!(UNKNOWN_COMMIT), "a dirty tree is not that commit");
        let other = interpreter_payload(&mk(prov(&"ee".repeat(32), false)), "2026-12-03T00:00:00Z", 1).expect("payload");
        assert_eq!(other["unstripped_sha256"], json!(sha), "provenance of another module is ignored");
        assert_eq!(other["cargo_lock_sha256"], json!(UNKNOWN_SHA));
    }

    #[test]
    fn normalize_with_a_local_reply_import_is_refused() {
        let m = ModuleInput { name: "wg-normalize".into(), path: String::new(), bytes: tiny_module(&["proxy_log", "proxy_send_local_response"]), provenance: None };
        let e = interpreter_payload(&m, "2026-12-03T00:00:00Z", 1).expect_err("refused");
        assert!(e.contains("proxy_send_local_response"), "{e}");
    }
}
