//! Task 3: Gen_iid from the schema, Gen_directed with the int32/int64 edges, corpus, seeds and case counts.

mod common;

use common::*;
use proptest::prelude::*;
use serde_json::Value;
use wg_verifier::error::VerifyError;
use wg_verifier::gen::{gen_directed, gen_iid, gen_value, Case, Corpus, Kind, Provenance, INT_EDGES};
use wg_verifier::model::Fault;
use wg_verifier::rng::{fresh_nonce, fresh_seed, Rng};
use wg_verifier::schema::validates;

fn revert_drift(v: &mut Value, pointers: &[String]) {
    for p in pointers {
        if let Some(slot) = v.pointer_mut(p) {
            if let Value::String(s) = slot {
                if let Ok(n) = s.parse::<i64>() {
                    *slot = serde_json::json!(n);
                }
            }
        }
    }
}

proptest! {
    #[test]
    fn generated_values_satisfy_the_schema(seed in any::<u64>()) {
        let sb = sandbox();
        let adm = sb.normalize().expect("adm");
        let mut rng = Rng::new(seed);
        for _ in 0..8 {
            let v = gen_value(&adm.schema.request, &mut rng, 0);
            prop_assert!(validates(&adm.schema.request, &v), "{v}");
        }
    }

    #[test]
    fn iid_cases_are_the_schema_with_lexical_drift_only_at_declared_pointers(seed in any::<u64>()) {
        let sb = sandbox();
        let adm = sb.normalize().expect("adm");
        let r = rig(&adm);
        let mut rng = Rng::new(seed);
        for _ in 0..10 {
            let c = gen_iid(&r.spec, &mut rng);
            let mut v: Value = serde_json::from_slice(&c.body).expect("iid output is valid JSON");
            let mut drifted = 0;
            for p in &r.spec.pointers {
                if v.pointer(p).is_some_and(Value::is_string) { drifted += 1; }
            }
            prop_assert_eq!(c.kind == Kind::Drift, drifted > 0);
            prop_assert!(drifted <= r.spec.max_spans);
            revert_drift(&mut v, &r.spec.pointers);
            prop_assert!(validates(&adm.schema.request, &v), "{v}");
            prop_assert!(c.clean && c.valid_shape);
        }
    }

    #[test]
    fn rng_is_deterministic_and_bounded(seed in any::<u64>(), n in 1u64..1000) {
        let (mut a, mut b) = (Rng::new(seed), Rng::new(seed));
        for _ in 0..20 {
            let x = a.below(n);
            prop_assert_eq!(x, b.below(n));
            prop_assert!(x < n);
        }
    }

    #[test]
    fn corpus_hash_is_length_prefixed(a in proptest::collection::vec(any::<u8>(), 1..20), b in proptest::collection::vec(any::<u8>(), 1..20)) {
        let joined: Vec<u8> = a.iter().chain(b.iter()).copied().collect();
        let split = Corpus::live(vec![a.clone(), b.clone()]).sha256().expect("hash");
        let whole = Corpus::live(vec![joined]).sha256().expect("hash");
        prop_assert_ne!(split, whole);
    }
}

#[test]
fn the_same_seed_gives_the_same_cases() {
    let sb = sandbox();
    let r = rig(&sb.normalize().expect("adm"));
    let run = |seed: u64| -> Vec<Case> {
        let mut rng = Rng::new(seed);
        (0..50).map(|_| gen_iid(&r.spec, &mut rng)).collect()
    };
    assert_eq!(run(42), run(42));
    assert_ne!(run(42), run(43));
    assert_eq!(gen_directed(&r.spec), gen_directed(&r.spec));
}

#[test]
fn directed_set_always_has_the_int32_and_int64_edges_for_every_pointer() {
    let sb = sandbox();
    let r = rig(&sb.normalize().expect("adm"));
    let directed = gen_directed(&r.spec);
    assert_eq!(INT_EDGES, ["2147483647", "2147483648", "-2147483649", "9007199254740991", "9007199254740992"]);
    for e in INT_EDGES {
        // Quoted (drift) and bare (healthy) at each of the three pointers, whatever the schema `format` says.
        let quoted = directed.iter().filter(|c| c.label == format!("edge quoted {e}")).count();
        let bare = directed.iter().filter(|c| c.label == format!("edge bare {e}")).count();
        assert_eq!((quoted, bare), (3, 3), "{e}");
        let wanted = format!("\"{e}\"");
        assert!(directed.iter().any(|c| String::from_utf8_lossy(&c.body).contains(&wanted)), "{e} appears quoted in a body");
    }
    // /limit is int32 with a 1..100 range: the edges are still generated, the graft just must not act on them.
    let limit_quoted: Vec<&Case> = directed.iter().filter(|c| c.label == "edge quoted 2147483648").collect();
    assert!(limit_quoted.iter().any(|c| String::from_utf8_lossy(&c.body).contains("\"limit\":\"2147483648\"")));
}

#[test]
fn directed_set_covers_the_documented_organic_candidates() {
    let sb = sandbox();
    let r = rig(&sb.normalize().expect("adm"));
    let labels: Vec<String> = gen_directed(&r.spec).into_iter().map(|c| c.label).collect();
    for want in [
        "backslash parity",
        "key text inside a string value",
        "duplicate key",
        "escaped key",
        "lone surrogate in key",
        "64-byte key with shared prefix",
        "65-byte key with shared prefix",
        "depth 64 wrapper",
        "depth 65 wrapper",
        "depth 300 sibling",
        "UTF-8 BOM",
        "UTF-16LE",
        "UTF-16BE",
        "UTF-32LE",
        "trailing garbage",
        "truncated",
        "lexical \"-0\"",
        "lexical \"007\"",
        "lexical \"-\"",
        "lexical \"0\"",
        "leaf NaN",
        "leaf Infinity",
        "leaf 1e400",
        "huge integer string",
        "escaped token content",
        "invalid UTF-8",
    ] {
        assert!(labels.iter().any(|l| l == want), "missing {want}");
    }
    // Healthy base and the near-misses that must pass through.
    assert!(gen_directed(&r.spec).iter().any(|c| c.kind == Kind::Healthy && c.valid_shape));
}

#[test]
fn directed_block_sets_have_poison_and_near_misses_for_every_trigger() {
    let sb = sandbox();
    let adms = [
        sb.block_a1("invalid_utf8").expect("a"),
        sb.block_a1("json_syntax_error").expect("b"),
        sb.block_a2("json_depth_exceeds", Some(8), None).expect("c"),
        sb.block_a2("body_exceeds", Some(2048), None).expect("d"),
        sb.block_a2("string_contains_nul", None, Some("/name")).expect("e"),
        sb.block_a2("unsupported_content_encoding", None, None).expect("f"),
    ];
    for adm in adms {
        let r = rig(&adm);
        let d = gen_directed(&r.spec);
        let poison = d.iter().filter(|c| c.kind == Kind::Poison).count();
        let near = d.iter().filter(|c| c.kind == Kind::NearMiss).count();
        let kind = r.spec.trigger.as_ref().map(|t| t.kind.clone()).unwrap_or_default();
        assert!(poison >= 2 && near >= 2, "{kind}: poison {poison}, near-miss {near}");
    }
    let depth = rig(&sb.block_a2("json_depth_exceeds", Some(8), None).expect("c"));
    let bodies: Vec<usize> = gen_directed(&depth.spec).iter().filter(|c| c.kind == Kind::Poison).map(|c| c.body.len()).collect();
    // limit + 1, limit + 257 (8-bit wrap) and limit + 1025 levels of nesting.
    assert!(bodies.contains(&(9 * 2 + 1)) && bodies.contains(&(265 * 2 + 1)) && bodies.contains(&(1033 * 2 + 1)), "{bodies:?}");
}

#[test]
fn block_iid_cases_are_healthy_or_mutated_poison() {
    let sb = sandbox();
    let r = rig(&sb.block_a1("json_syntax_error").expect("adm"));
    let mut rng = Rng::new(9);
    let cases: Vec<Case> = (0..200).map(|_| gen_iid(&r.spec, &mut rng)).collect();
    assert!(cases.iter().any(|c| c.kind == Kind::Healthy && c.valid_shape));
    assert!(cases.iter().any(|c| c.kind == Kind::Poison && c.label.starts_with("mutant of")));
}

#[test]
fn the_case_count_must_reach_policy_min_cases() {
    let sb = sandbox();
    let adm = sb.normalize().expect("adm");
    let e = run_evidence(&adm, Fault::None, 9_999, 1, 10_000).expect_err("too few cases");
    assert_eq!(e, VerifyError::InsufficientCases { requested: 9_999, min: 10_000 });
    assert_eq!(e.code(), "INSUFFICIENT_CASES");
}

#[test]
fn seeds_and_nonces_come_from_the_csprng() {
    let seeds: Vec<u64> = (0..16).map(|_| fresh_seed().expect("seed")).collect();
    let nonces: Vec<String> = (0..16).map(|_| fresh_nonce().expect("nonce")).collect();
    assert!(seeds.iter().all(|s| *s < (1 << 53)), "a seed must be exactly representable in JSON");
    let mut u = seeds.clone();
    u.sort_unstable();
    u.dedup();
    assert_eq!(u.len(), seeds.len());
    for n in &nonces {
        assert_eq!(n.len(), 32, "128 bits as hex");
        assert!(n.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')));
    }
    let mut un = nonces.clone();
    un.sort();
    un.dedup();
    assert_eq!(un.len(), nonces.len());
}

#[test]
fn corpus_hash_rules() {
    assert_eq!(Corpus::live(vec![]).sha256().expect_err("empty").code(), "BAD_DIGEST");
    let c = Corpus::live(vec![b"a".to_vec(), b"bc".to_vec()]);
    let h = c.sha256().expect("hash");
    assert_eq!(h.len(), 64);
    assert_ne!(h, graft_ir::EMPTY_SHA256_HEX);
    assert_eq!(h, c.sha256().expect("again"));
    assert_ne!(h, Corpus::live(vec![b"bc".to_vec(), b"a".to_vec()]).sha256().expect("reordered"));
    // An item that is itself empty still yields a non-empty hash input (its length prefix).
    assert_ne!(Corpus::live(vec![Vec::new()]).sha256().expect("hash"), graft_ir::EMPTY_SHA256_HEX);
    let sb = sandbox();
    let r = rig(&sb.normalize().expect("adm"));
    let syn = Corpus::synthetic(&r.spec, 5, 10);
    assert_eq!((syn.provenance, syn.items.len()), (Provenance::SyntheticSandbox, 10));
    assert_eq!(syn.provenance.as_str(), "synthetic_sandbox");
    assert_eq!(Corpus::live(vec![b"x".to_vec()]).provenance.as_str(), "live_ram_ring");
}
