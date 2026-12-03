//! `behavior_sentence(ir)` (REQ-IR-06, I-13b): deterministic, and injective over every
//! behavior-changing field. Every free-text value is JSON-quoted, every other token is an
//! enum name or a number, so the sentence can be parsed back to the fields.
//!
//! Covered: route scope, media types, spec hash, action, transforms (order matters),
//! trigger, amendment text and signer, policy. Not covered: `graft_id` (an identifier)
//! and `schema_amendment.sig` (a signature over fields that are covered).

use crate::types::{Action, GraftIr};

fn q(s: &str) -> String {
    serde_json::to_string(s).unwrap_or_default()
}

fn quoted_list<'a>(items: impl Iterator<Item = &'a str>) -> String {
    let parts: Vec<String> = items.map(q).collect();
    format!("[{}]", parts.join(", "))
}

pub fn behavior_sentence(ir: &GraftIr) -> String {
    let mut s = format!(
        "On {} {} for media types {} (openapi_spec_sha256 {}), this graft will ",
        ir.route_scope.method,
        q(ir.route_scope.path.as_str()),
        quoted_list(ir.media_types.iter().map(|m| m.as_str())),
        ir.openapi_spec_sha256.as_str(),
    );
    match ir.action {
        Action::Normalize => {
            let steps: Vec<String> = ir
                .transforms
                .iter()
                .map(|t| format!("{} at {}", t.op, q(t.json_pointer.as_str())))
                .collect();
            s.push_str(&format!("NORMALIZE by deleting the quotes around values, in order: [{}]", steps.join(", ")));
        }
        Action::Block => {
            s.push_str("BLOCK requests matching ");
            match &ir.trigger {
                Some(t) => {
                    s.push_str(&format!("trigger {} (group {})", t.kind, t.group));
                    if let Some(p) = &t.json_pointer {
                        s.push_str(&format!(" at {}", q(p.as_str())));
                    }
                    if let Some(l) = &t.limit {
                        s.push_str(&format!(" with limit {}", l.get()));
                    }
                }
                None => s.push_str("no trigger"),
            }
            s.push_str("; contract amendment: ");
            match &ir.schema_amendment {
                Some(a) => s.push_str(&format!(
                    "present (signer {}; description {}; rule {}; rejected examples {})",
                    q(a.signer.as_str()),
                    q(a.description.as_str()),
                    q(a.rule.as_str()),
                    quoted_list(a.rejected_examples.iter().map(|e| e.as_str())),
                )),
                None => s.push_str("none"),
            }
        }
    }
    let p = &ir.policy;
    s.push_str(&format!(
        ". Policy: overflow {}, content_encoding {}, signed_requests {}, max_spans {}, ttl_seconds {}.",
        p.overflow,
        p.content_encoding,
        p.signed_requests,
        p.max_spans.get(),
        p.ttl_seconds,
    ));
    s
}
