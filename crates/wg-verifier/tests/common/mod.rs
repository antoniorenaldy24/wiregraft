#![allow(dead_code)]
//! Shared test rig: native model pipelines built from an admitted fixture graft.

use graft_ir::Tier;
use wg_verifier::cert::build_gen_spec;
use wg_verifier::checks::{run_graft_evidence, Env, EvidenceInputs, EvidenceReport};
use wg_verifier::error::VerifyError;
use wg_verifier::fixtures::Sandbox;
use wg_verifier::gen::{Corpus, GenSpec};
use wg_verifier::intake::Admitted;
use wg_verifier::model::{Fault, NativeFilter};
use wg_verifier::pipeline::{Mode, Observation, Pipeline, Request, UpstreamProto};
use wg_verifier::policy::{NormalizationPolicy, DEFAULT_NORMALIZATION};

pub fn sandbox() -> Sandbox {
    Sandbox::new().expect("sandbox")
}

pub fn policy() -> NormalizationPolicy {
    NormalizationPolicy::parse(DEFAULT_NORMALIZATION).expect("policy")
}

/// A pipeline that post-processes the native model's observation.
pub struct Wrap<F: Fn(Mode, UpstreamProto, &Request, Observation) -> Observation> {
    pub inner: NativeFilter,
    pub f: F,
    pub label: String,
}

impl<F: Fn(Mode, UpstreamProto, &Request, Observation) -> Observation> Pipeline for Wrap<F> {
    fn name(&self) -> String {
        self.label.clone()
    }

    fn run(&self, mode: Mode, up: UpstreamProto, req: &Request) -> Observation {
        (self.f)(mode, up, req, self.inner.run(mode, up, req))
    }
}

pub struct Rig {
    pub spec: GenSpec,
    pub method: String,
    pub path: String,
    pub media: Vec<String>,
    pub base: NativeFilter,
    pub reference: NativeFilter,
    pub policy: NormalizationPolicy,
    pub tier: Tier,
}

pub fn rig(adm: &Admitted) -> Rig {
    let (spec, method, path, media) = build_gen_spec(adm).expect("spec");
    Rig {
        spec,
        method,
        path,
        media,
        base: NativeFilter::from_ir(&adm.ir, &adm.schema, "graft").expect("filter"),
        reference: NativeFilter::passthrough("ref"),
        policy: policy(),
        tier: adm.tier,
    }
}

impl Rig {
    pub fn env<'a>(&'a self, graft: &'a dyn Pipeline, with_expiry: &'a dyn Fn(u64) -> Box<dyn Pipeline>) -> Env<'a> {
        Env {
            graft,
            reference: &self.reference,
            with_expiry,
            policy: &self.policy,
            spec: &self.spec,
            tier: self.tier,
            method: self.method.clone(),
            path: self.path.clone(),
            media: self.media.clone(),
            max_body: self.base.max_body(),
        }
    }
}

pub fn run_evidence(adm: &Admitted, fault: Fault, n_iid: u64, seed: u64, min_cases: u64) -> Result<EvidenceReport, VerifyError> {
    let r = rig(adm);
    let graft = r.base.clone().with_fault(fault);
    let factory = r.base.clone().with_fault(fault);
    let with_expiry = move |e: u64| -> Box<dyn Pipeline> { Box::new(factory.clone().with_expiry(e)) };
    let corpus = Corpus::synthetic(&r.spec, seed, 25);
    let env = r.env(&graft, &with_expiry);
    run_graft_evidence(&EvidenceInputs { admitted: adm, env, corpus: &corpus, seed, n_iid, min_cases, max_shrink_calls: 400 })
}

pub fn failure_of(e: VerifyError) -> wg_verifier::evidence::Failure {
    match e {
        VerifyError::EvidenceFailed(f) => *f,
        other => panic!("expected an evidence failure, got {other}"),
    }
}

/// A validator for `$defs/<def>` of a file in `schemas/`. contentSchema is annotation-only in
/// Draft 2020-12, so tests validate the decoded payload against the `$defs` entry directly. The graft
/// certificate's external `$ref` to the IR's amendment is inlined.
pub fn schema_validator(file: &str, def: &str) -> jsonschema::Validator {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../schemas");
    let read = |f: &str| -> serde_json::Value { serde_json::from_slice(&std::fs::read(dir.join(f)).expect("schema file")).expect("schema json") };
    let mut doc = read(file);
    if file == "graft-cert.json" {
        let ir = read("graft-ir.v2.json");
        let amendment = ir["properties"]["schema_amendment"].clone();
        doc["$defs"]["GraftEvidence"]["properties"]["schema_amendment"]["oneOf"][1] = amendment;
    }
    let root = serde_json::json!({
        "$schema": "https://json-schema.org/draft/2020-12/schema",
        "$ref": format!("#/$defs/{def}"),
        "$defs": doc["$defs"].clone(),
    });
    jsonschema::validator_for(&root).expect("compile schema")
}

pub fn errors_of(v: &jsonschema::Validator, instance: &serde_json::Value) -> Vec<String> {
    v.iter_errors(instance).map(|e| e.to_string()).collect()
}
