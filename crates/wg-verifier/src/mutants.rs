//! Oracle mutation testing (REQ-V-11, design §6.9): deliberately wrong interpreter variants must each be
//! rejected by the differential. A mutant that survives becomes a `PBT-CE` entry.
//!
//! The mutants here are fault-injected variants of the native model (`model::Fault`), not rebuilt Wasm
//! modules. They test the checks (the oracle), which is what §6.9 asks. Mutating the real interpreters
//! and running them through Envoy is `[VERIFY-BUILD]` (GO-2).

use std::io::Write;
use std::path::Path;

use graft_ir::Tier;

use crate::cert::build_gen_spec;
use crate::checks::{run_graft_evidence, Env, EvidenceInputs};
use crate::error::VerifyError;
use crate::fixtures::Sandbox;
use crate::gen::Corpus;
use crate::intake::Admitted;
use crate::model::{Fault, NativeFilter};
use crate::pipeline::Pipeline;
use crate::policy::NormalizationPolicy;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MutantOutcome {
    pub fault: Fault,
    /// The graft the mutant was run against.
    pub target: String,
    /// `(invariant, mode, detail)` of the rejecting check, or `None` if the mutant survived.
    pub rejected_by: Option<(String, String, String)>,
    /// A shrunk counterexample, escaped.
    pub counterexample: Option<String>,
    pub seed: u64,
}

impl MutantOutcome {
    pub fn survived(&self) -> bool {
        self.rejected_by.is_none()
    }
}

/// Run the correct implementation or a mutant through the evidence checks.
pub fn evaluate(adm: &Admitted, fault: Fault, n_iid: u64, seed: u64, policy: &NormalizationPolicy) -> Result<MutantOutcome, VerifyError> {
    let (spec, method, path, media) = build_gen_spec(adm)?;
    let base = NativeFilter::from_ir(&adm.ir, &adm.schema, "graft")?;
    let graft = base.clone().with_fault(fault);
    let reference = NativeFilter::passthrough("ref");
    let factory = base.clone().with_fault(fault);
    let with_expiry = move |e: u64| -> Box<dyn Pipeline> { Box::new(factory.clone().with_expiry(e)) };
    let corpus = Corpus::synthetic(&spec, seed, 20);
    let env = Env {
        graft: &graft,
        reference: &reference,
        with_expiry: &with_expiry,
        policy,
        spec: &spec,
        tier: adm.tier,
        method,
        path,
        media,
        max_body: graft.max_body(),
    };
    let target = match adm.tier {
        Tier::Normalize => "NORMALIZE".to_string(),
        _ => format!("BLOCK/{}", spec.trigger.as_ref().map(|t| t.kind.as_str()).unwrap_or("?")),
    };
    let result = run_graft_evidence(&EvidenceInputs { admitted: adm, env, corpus: &corpus, seed, n_iid, min_cases: 0, max_shrink_calls: 300 });
    match result {
        Ok(_) => Ok(MutantOutcome { fault, target, rejected_by: None, counterexample: None, seed }),
        Err(VerifyError::EvidenceFailed(f)) => Ok(MutantOutcome {
            fault,
            target,
            rejected_by: Some((f.invariant.to_string(), f.mode.to_string(), f.detail.clone())),
            counterexample: f.counterexample.as_ref().map(|c| crate::evidence::escape_bytes(&c.input)),
            seed,
        }),
        Err(e) => Err(e),
    }
}

/// Which graft each mutant is run against (the one whose behavior it corrupts).
pub fn suite(sb: &Sandbox) -> Result<Vec<(Fault, Admitted)>, VerifyError> {
    let normalize = sb.normalize()?;
    let depth = sb.block_a2("json_depth_exceeds", Some(8), None)?;
    let mut out = Vec::new();
    for f in Fault::MUTANTS {
        let target = if f == Fault::DepthWrap { depth.clone() } else { normalize.clone() };
        out.push((f, target));
    }
    Ok(out)
}

/// Run every mutant, plus the unmutated controls (which must pass).
pub fn run_mutation_suite(sb: &Sandbox, n_iid: u64, seed: u64) -> Result<(Vec<MutantOutcome>, Vec<MutantOutcome>), VerifyError> {
    let policy = NormalizationPolicy::parse(crate::policy::DEFAULT_NORMALIZATION)?;
    let mut mutants = Vec::new();
    let mut controls = Vec::new();
    for (fault, adm) in suite(sb)? {
        mutants.push(evaluate(&adm, fault, n_iid, seed, &policy)?);
        controls.push(evaluate(&adm, Fault::None, n_iid, seed, &policy)?);
    }
    controls.sort_by(|a, b| a.target.cmp(&b.target));
    controls.dedup_by(|a, b| a.target == b.target);
    Ok((mutants, controls))
}

/// One register entry in the format of design §6.9.
pub fn pbt_ce_entry(n: u32, o: &MutantOutcome, commit: &str) -> String {
    let (prop, observed) = match &o.rejected_by {
        Some((inv, mode, detail)) => (inv.clone(), format!("rejected in {mode}: {detail}")),
        None => ("none".to_string(), "the mutant SURVIVED: no check rejected it".to_string()),
    };
    format!(
        "PBT-CE-{n:03}\n  property:     {prop} + REQ-V-11\n  origin:       oracle-mutant\n  commit (bug): {commit}    seed: {}\n  shrunk input: {}\n  observed / expected: {observed} / rejected by the differential (mutant {} on {})\n  fix commit:   pending\n  found in:     host-model\n",
        o.seed,
        o.counterexample.clone().unwrap_or_else(|| "-".into()),
        o.fault.name(),
        o.target
    )
}

/// Append an entry for every surviving mutant to the register. Returns how many were written.
pub fn log_survivors(register: &Path, outcomes: &[MutantOutcome], first_number: u32, commit: &str) -> std::io::Result<usize> {
    let survivors: Vec<&MutantOutcome> = outcomes.iter().filter(|o| o.survived()).collect();
    if survivors.is_empty() {
        return Ok(0);
    }
    let mut f = std::fs::OpenOptions::new().append(true).create(true).open(register)?;
    for (i, o) in survivors.iter().enumerate() {
        writeln!(f, "\n```text\n{}```", pbt_ce_entry(first_number + i as u32, o, commit))?;
    }
    Ok(survivors.len())
}

/// A table for the run log and the write-up.
pub fn report_markdown(mutants: &[MutantOutcome]) -> String {
    let mut s = String::from("| Mutant | Target | Result | Rejected by |\n| --- | --- | --- | --- |\n");
    for m in mutants {
        match &m.rejected_by {
            Some((inv, mode, _)) => s.push_str(&format!("| {} | {} | rejected | {inv} ({mode}) |\n", m.fault.name(), m.target)),
            None => s.push_str(&format!("| {} | {} | SURVIVED | - |\n", m.fault.name(), m.target)),
        }
    }
    s
}
