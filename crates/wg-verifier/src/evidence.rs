//! Structured failures with a shrunk counterexample (REQ-V-08.2, UI state E1) and the shrinker.

use serde_json::{json, Value};

/// An input that violates an invariant, minimized by `shrink`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Counterexample {
    pub input: Vec<u8>,
    pub note: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Failure {
    /// `I-1`, `I-2A`, ... as in design §6.3.
    pub invariant: &'static str,
    /// `OBSERVE`, `ENFORCE` or `-` for checks without a mode.
    pub mode: &'static str,
    pub detail: String,
    pub counterexample: Option<Counterexample>,
    /// The seed of the run, so the counterexample can be regenerated.
    pub seed: Option<u64>,
}

impl Failure {
    pub fn new(invariant: &'static str, mode: &'static str, detail: impl Into<String>) -> Failure {
        Failure { invariant, mode, detail: detail.into(), counterexample: None, seed: None }
    }

    pub fn with_input(mut self, input: Vec<u8>, note: impl Into<String>) -> Failure {
        self.counterexample = Some(Counterexample { input, note: note.into() });
        self
    }

    pub fn with_seed(mut self, seed: u64) -> Failure {
        self.seed = Some(seed);
        self
    }

    /// The structured form the API returns to the UI (E1) and the PBT-CE entry is written from.
    pub fn to_json(&self) -> Value {
        json!({
            "error": "EVIDENCE_FAILED",
            "invariant": self.invariant,
            "mode": self.mode,
            "detail": self.detail,
            "seed": self.seed,
            "counterexample": self.counterexample.as_ref().map(|c| json!({
                "shrunk_input": escape_bytes(&c.input),
                "len": c.input.len(),
                "note": c.note,
            })),
        })
    }
}

/// Printable escape: `\xNN` for non printable bytes, `\\` and `\"` for those two.
pub fn escape_bytes(b: &[u8]) -> String {
    let mut out = String::new();
    for &x in b {
        match x {
            b'\\' => out.push_str("\\\\"),
            b'"' => out.push_str("\\\""),
            0x20..=0x7e => out.push(char::from(x)),
            _ => out.push_str(&format!("\\x{x:02x}")),
        }
    }
    out
}

/// Delta debugging over bytes: remove chunks of decreasing size while `fails` still holds.
/// `fails(input)` must be true for the starting input. Bounded by `max_calls` evaluations.
pub fn shrink(input: &[u8], max_calls: usize, fails: &mut dyn FnMut(&[u8]) -> bool) -> Vec<u8> {
    let mut cur = input.to_vec();
    let mut calls = 0usize;
    let mut chunk = cur.len().div_ceil(2).max(1);
    loop {
        let mut start = 0usize;
        let mut progressed = false;
        while start < cur.len() {
            if calls >= max_calls {
                return cur;
            }
            let end = (start + chunk).min(cur.len());
            let mut cand = Vec::with_capacity(cur.len() - (end - start));
            cand.extend_from_slice(cur.get(..start).unwrap_or(&[]));
            cand.extend_from_slice(cur.get(end..).unwrap_or(&[]));
            calls += 1;
            if fails(&cand) {
                cur = cand;
                progressed = true;
            } else {
                start = end;
            }
        }
        if chunk == 1 {
            if !progressed {
                return cur;
            }
        } else {
            chunk = chunk.div_ceil(2);
        }
    }
}
