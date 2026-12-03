//! behavior_sentence(): deterministic and injective over behavior-changing fields (REQ-IR-06, I-13b).
mod common;

use common::*;
use graft_ir::{behavior_sentence, load};
use proptest::prelude::*;
use serde_json::{json, Value};

/// Every field that changes behavior: the IR without graft_id and without the signature bytes.
fn projection(v: &Value) -> Value {
    let mut p = v.clone();
    if let Some(m) = p.as_object_mut() {
        m.remove("graft_id");
        if let Some(Value::Object(a)) = m.get_mut("schema_amendment") {
            a.remove("sig");
        }
    }
    p
}

fn sentence(v: &Value) -> String {
    behavior_sentence(&load(v.to_string().as_bytes()).expect("valid"))
}

#[test]
fn demo_sentence_reads_naturally() {
    let v = json!({
        "ir_version": "wiregraft.ir.v2", "graft_id": "graft-20261202-001",
        "route_scope": {"method": "POST", "path": "/api/v1/items"},
        "openapi_spec_sha256": "a".repeat(64), "media_types": ["application/json"],
        "action": "NORMALIZE", "transforms": [{"op": "int_from_lexical", "json_pointer": "/limit"}],
        "policy": {"overflow": "PASSTHROUGH", "content_encoding": "PASSTHROUGH",
                   "signed_requests": "PASSTHROUGH", "max_spans": 16, "ttl_seconds": 86400}
    });
    let s = sentence(&v);
    assert_eq!(
        s,
        format!(
            "On POST \"/api/v1/items\" for media types [\"application/json\"] (openapi_spec_sha256 {}), this graft will \
             NORMALIZE by deleting the quotes around values, in order: [int_from_lexical at \"/limit\"]. \
             Policy: overflow PASSTHROUGH, content_encoding PASSTHROUGH, signed_requests PASSTHROUGH, max_spans 16, ttl_seconds 86400.",
            "a".repeat(64)
        )
    );
}

#[test]
fn quoting_prevents_look_alike_collisions() {
    // paths may contain quotes and backslashes (the path pattern allows them); quoting keeps
    // them from imitating the surrounding sentence
    let mk = |path: &str, media: Value| {
        json!({
            "ir_version": "wiregraft.ir.v2", "graft_id": "graft-20261202-001",
            "route_scope": {"method": "POST", "path": path},
            "openapi_spec_sha256": "a".repeat(64), "media_types": media,
            "action": "NORMALIZE", "transforms": [{"op": "int_from_lexical", "json_pointer": "/a"}],
            "policy": {"overflow": "PASSTHROUGH", "content_encoding": "PASSTHROUGH",
                       "signed_requests": "PASSTHROUGH", "max_spans": 1, "ttl_seconds": 60}
        })
    };
    let imitation = sentence(&mk("/x\" for media types [\"a/a", json!(["b/b"])));
    let plain = sentence(&mk("/x", json!(["a/a", "b/b"])));
    assert_ne!(imitation, plain);
    assert!(imitation.contains(r#"On POST "/x\" for media types [\"a/a" for media types ["b/b"]"#));
    assert_ne!(sentence(&mk("/x\\", json!(["a/a"]))), sentence(&mk("/x", json!(["a/a"]))));
    // order of transforms and media types is behavior
    let ordered = |ts: Value| {
        let mut v = mk("/x", json!(["a/a", "b/b"]));
        v["transforms"] = ts;
        sentence(&v)
    };
    let one = ordered(json!([{"op": "int_from_lexical", "json_pointer": "/a"}, {"op": "int_from_lexical", "json_pointer": "/b"}]));
    let two = ordered(json!([{"op": "int_from_lexical", "json_pointer": "/b"}, {"op": "int_from_lexical", "json_pointer": "/a"}]));
    assert_ne!(one, two);
    assert_ne!(sentence(&mk("/x", json!(["a/a", "b/b"]))), sentence(&mk("/x", json!(["b/b", "a/a"]))));
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(500))]

    #[test]
    fn deterministic(v in valid_value()) {
        prop_assert_eq!(sentence(&v), sentence(&v));
    }

    /// Sentence equality holds exactly when the behavior-changing projection is equal.
    #[test]
    fn injective_over_one_mutation(v in valid_value(), pick in any::<usize>(), op in op_s()) {
        let m = mutate(&v, pick, &op);
        if load(m.to_string().as_bytes()).is_ok() {
            let same_sentence = sentence(&v) == sentence(&m);
            let same_projection = projection(&v) == projection(&m);
            prop_assert_eq!(same_sentence, same_projection, "a={} b={}", v, m);
        }
    }

    /// Two independent IRs: equal sentences imply equal projections.
    #[test]
    fn injective_over_independent_irs(a in valid_value(), b in valid_value()) {
        if sentence(&a) == sentence(&b) {
            prop_assert_eq!(projection(&a), projection(&b));
        }
    }

    /// graft_id and the signature bytes are not behavior.
    #[test]
    fn identifiers_and_signature_bytes_do_not_change_it(v in valid_value(), n in 0u32..100_000_000, k in 0u32..1000) {
        let mut w = v.clone();
        w["graft_id"] = json!(format!("graft-{n:08}-{k:03}"));
        if w.get("schema_amendment").is_some() {
            w["schema_amendment"]["sig"] = json!("BBBB");
        }
        prop_assert_eq!(sentence(&v), sentence(&w));
    }
}
