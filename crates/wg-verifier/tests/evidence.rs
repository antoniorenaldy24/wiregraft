//! Task 4: Envoy-vs-Envoy differential with `policy/normalization.toml`, both modes; I-1, I-2, I-3, I-4, I-6,
//! I-7, I-8, I-13, I-15, I-16. The pipelines are the native model (see `model.rs`); these tests show the checks
//! pass on a correct graft and reject specific wrong behavior.

mod common;

use common::*;
use proptest::prelude::*;
use wg_verifier::checks::{
    check_buffer_accounting, check_decision_equivalence, check_expiry, check_matrix, check_route_isolation, check_sentence_injective,
};
use wg_verifier::evidence::Failure;
use wg_verifier::gen::{gen_directed, gen_iid};
use wg_verifier::model::Fault;
use wg_verifier::pipeline::{
    framing_violation, observation_diff, Framing, Mode, Observation, Pipeline, Request, Termination, UpstreamProto,
};
use wg_verifier::policy::NormalizationPolicy;
use wg_verifier::rng::Rng;

fn expiry_of(base: &wg_verifier::model::NativeFilter) -> impl Fn(u64) -> Box<dyn Pipeline> {
    let b = base.clone();
    move |e| Box::new(b.clone().with_expiry(e))
}

#[test]
fn a_correct_normalize_graft_passes_every_check_in_both_modes() {
    let sb = sandbox();
    let adm = sb.normalize().expect("adm");
    let rep = run_evidence(&adm, Fault::None, 500, 123, 0).expect("evidence");
    assert_eq!(rep.n_iid, 500);
    assert!(rep.n_directed > 100, "{}", rep.n_directed);
    assert_eq!(rep.n_corpus, 25);
    // 8 content types x 3 encodings x 7 framings x 2 upstreams x 2 sizes x 2 modes.
    assert_eq!(rep.matrix.passed + rep.matrix.envoy_rejects, 8 * 3 * 7 * 2 * 2 * 2);
    assert_eq!(rep.matrix.envoy_rejects, 0);
    assert!(rep.isolation_cases > 40 && rep.decision_cases > 500 && rep.accounting_cases == 1200 && rep.bounded_work_cases > 20);
    assert_eq!(rep.expiry_cases, 6);
    assert!(rep.sentence_fields >= 8, "{}", rep.sentence_fields);
    assert_eq!(rep.parsers_checked, vec!["serde_json".to_string()]);
}

#[test]
fn every_block_trigger_passes_the_same_checks() {
    let sb = sandbox();
    let adms = vec![
        sb.block_a1("invalid_utf8").expect("a"),
        sb.block_a1("json_syntax_error").expect("b"),
        sb.block_a2("json_depth_exceeds", Some(8), None).expect("c"),
        sb.block_a2("body_exceeds", Some(4096), None).expect("d"),
        sb.block_a2("string_contains_nul", None, Some("/name")).expect("e"),
        sb.block_a2("unsupported_content_encoding", None, None).expect("f"),
    ];
    for adm in adms {
        let kind = rig(&adm).spec.trigger.expect("trigger").kind;
        let rep = run_evidence(&adm, Fault::None, 300, 77, 0).unwrap_or_else(|e| panic!("{kind}: {e}"));
        assert!(rep.matrix.passed > 1000, "{kind}");
    }
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(6))]
    #[test]
    fn correct_grafts_pass_for_any_seed(seed in any::<u64>()) {
        let sb = sandbox();
        let adm = sb.normalize().expect("adm");
        prop_assert!(run_evidence(&adm, Fault::None, 120, seed, 0).is_ok());
    }
}

// ---------------------------------------------------------------- the checks reject wrong pipelines

fn evidence_with(wrapper: impl Fn(Mode, UpstreamProto, &Request, Observation) -> Observation + 'static, tier_normalize: bool) -> Failure {
    let sb = sandbox();
    let adm = if tier_normalize { sb.normalize().expect("adm") } else { sb.block_a1("json_syntax_error").expect("adm") };
    let r = rig(&adm);
    let graft = Wrap { inner: r.base.clone(), f: wrapper, label: "wrapped".into() };
    let with_expiry = expiry_of(&r.base);
    let corpus = wg_verifier::gen::Corpus::synthetic(&r.spec, 3, 5);
    let env = r.env(&graft, &with_expiry);
    let e = wg_verifier::checks::run_graft_evidence(&wg_verifier::checks::EvidenceInputs {
        admitted: &adm,
        env,
        corpus: &corpus,
        seed: 5,
        n_iid: 100,
        min_cases: 0,
        max_shrink_calls: 300,
    })
    .expect_err("must fail");
    failure_of(e)
}

#[test]
fn i1_an_injected_header_is_a_healthy_identity_failure() {
    let f = evidence_with(
        |_, _, _, mut o| {
            if let Some(u) = o.upstream.as_mut() {
                u.headers.push(("x-evil".into(), "1".into()));
            }
            o
        },
        true,
    );
    assert!(matches!(f.invariant, "I-1" | "I-2B-obs"), "{}", f.invariant);
    assert!(f.detail.contains("header"), "{}", f.detail);
    // Envoy-owned fields in the policy do NOT count: only the extra header does.
}

#[test]
fn i3_content_length_with_transfer_encoding_is_a_framing_failure() {
    let f = evidence_with(
        |_, _, _, mut o| {
            if let Some(u) = o.upstream.as_mut() {
                if u.headers.iter().any(|(k, _)| k == "content-length") {
                    u.headers.push(("transfer-encoding".into(), "chunked".into()));
                }
            }
            o
        },
        true,
    );
    assert_eq!(f.invariant, "I-3");
    assert!(f.detail.contains("both content-length and transfer-encoding"));
}

#[test]
fn i13_a_normalize_graft_that_replies_is_rejected() {
    let f = evidence_with(
        |m, _, _, mut o| {
            if m == Mode::Enforce && o.counters.acted > 0 {
                o.reply = Some(400);
                o.upstream = None;
                o.upstream_bytes = 0;
            }
            o
        },
        true,
    );
    assert_eq!(f.invariant, "I-13");
}

#[test]
fn i2b_d_quote_removal_that_breaks_the_document_is_a_parser_differential() {
    // Removing the quotes around the string field `name` is "only quotes removed" at byte level, but the
    // output no longer parses: serde_json catches it.
    let f = evidence_with(
        |m, _, req, mut o| {
            if m == Mode::Enforce {
                if let Some(u) = o.upstream.as_mut() {
                    let s = String::from_utf8_lossy(&req.body).to_string();
                    if let Some(i) = s.find("\"name\":\"") {
                        let start = i + 8 - 1;
                        if let Some(end) = s.get(start + 1..).and_then(|r| r.find('"')) {
                            let mut b = req.body.clone();
                            b.remove(start + 1 + end);
                            b.remove(start);
                            u.body = b;
                            u.headers.retain(|(k, _)| k != "content-length");
                            u.headers.push(("content-length".into(), u.body.len().to_string()));
                        }
                    }
                }
            }
            o
        },
        true,
    );
    assert_eq!(f.invariant, "I-2B-D", "{f:?}");
}

#[test]
fn i15_a_decision_that_depends_on_chunking_is_rejected_and_shrunk() {
    let f = evidence_with(
        |m, _, req, mut o| {
            if m == Mode::Observe && req.chunks.len() > 1 {
                if let Some(d) = o.decision.as_mut() {
                    d.outcome.push('!');
                }
            }
            o
        },
        true,
    );
    assert_eq!(f.invariant, "I-15");
    assert!(f.counterexample.is_some());
}

#[test]
fn i6_a_graft_that_runs_outside_its_route_scope_is_rejected() {
    let sb = sandbox();
    let adm = sb.normalize().expect("adm");
    let r = rig(&adm);
    // Wrong route matching: the filter sees every request as if it were the guarded one.
    let misrouted = r.base.clone();
    let (m, p) = (r.method.clone(), r.path.clone());
    let graft = Wrap {
        inner: r.base.clone(),
        f: move |mode, up, req: &Request, _o| {
            let mut rewritten = req.clone();
            rewritten.method = m.clone();
            rewritten.target = p.clone();
            let mut o = misrouted.run(mode, up, &rewritten);
            if let Some(u) = o.upstream.as_mut() {
                u.method = req.method.clone();
                u.target = req.target.clone();
            }
            o
        },
        label: "leaky".into(),
    };
    let with_expiry = expiry_of(&r.base);
    let env = r.env(&graft, &with_expiry);
    let f = check_route_isolation(&env).expect_err("isolation must fail");
    assert_eq!(f.invariant, "I-6");
}

#[test]
fn i8_a_graft_that_ignores_expiry_is_rejected() {
    let sb = sandbox();
    let adm = sb.normalize().expect("adm");
    let r = rig(&adm);
    let no_expiry = {
        let b = r.base.clone();
        move |_e: u64| -> Box<dyn Pipeline> { Box::new(b.clone()) }
    };
    let env = r.env(&r.base, &no_expiry);
    let f = check_expiry(&env).expect_err("expiry must fail");
    assert_eq!(f.invariant, "I-8");
    assert!(f.detail.contains("expires_at +0"), "{}", f.detail);
    // And the correct model passes, including +/- 10 minute clock jumps.
    let ok = expiry_of(&r.base);
    assert_eq!(check_expiry(&r.env(&r.base, &ok)).expect("ok"), 6);
}

#[test]
fn i16_the_buffer_gauge_is_checked_on_every_termination_path() {
    let sb = sandbox();
    let adm = sb.normalize().expect("adm");
    let r = rig(&adm);
    let ok = expiry_of(&r.base);
    let mut rng = Rng::new(1);
    assert_eq!(check_buffer_accounting(&r.env(&r.base, &ok), &mut rng, 60).expect("ok"), 120);
    let leaking = r.base.clone().with_fault(Fault::LeakingCounter);
    let ok2 = expiry_of(&leaking);
    let f = check_buffer_accounting(&r.env(&leaking, &ok2), &mut Rng::new(1), 60).expect_err("leak");
    assert_eq!((f.invariant, f.mode), ("I-16", "ENFORCE"));
    assert!(f.detail.contains("Reset"), "RST_STREAM mid-body is the leaking path: {}", f.detail);
}

#[test]
fn i13b_the_behavior_sentence_changes_with_every_behavior_field() {
    let sb = sandbox();
    for adm in [
        sb.normalize().expect("n"),
        sb.block_a1("json_syntax_error").expect("a1"),
        sb.block_a2("json_depth_exceeds", Some(8), None).expect("a2"),
        sb.block_a2("string_contains_nul", None, Some("/name")).expect("a2n"),
    ] {
        let n = check_sentence_injective(&adm.ir).unwrap_or_else(|f| panic!("{}: {}", f.invariant, f.detail));
        assert!(n >= 6, "{n} fields checked");
    }
}

#[test]
fn the_matrix_declares_one_outcome_per_cell_and_counts_codec_rejects() {
    let sb = sandbox();
    let adm = sb.normalize().expect("adm");
    let r = rig(&adm);
    let ok = expiry_of(&r.base);
    let m = check_matrix(&r.env(&r.base, &ok)).expect("matrix");
    assert_eq!(m.passed, 8 * 3 * 7 * 2 * 2 * 2);
    // A pipeline whose codec rejects HTTP/2 trailers: those cells are counted, not silently passed.
    let rejecting = Wrap {
        inner: r.base.clone(),
        f: |_, _, req: &Request, mut o: Observation| {
            if req.framing == Framing::H2Trailers {
                o.codec_rejected = true;
            }
            o
        },
        label: "codec".into(),
    };
    let reference = Wrap {
        inner: wg_verifier::model::NativeFilter::passthrough("ref"),
        f: |_, _, req: &Request, mut o: Observation| {
            if req.framing == Framing::H2Trailers {
                o.codec_rejected = true;
            }
            o
        },
        label: "codec-ref".into(),
    };
    let mut env = r.env(&rejecting, &ok);
    env.reference = &reference;
    let m = check_matrix(&env).expect("matrix");
    assert_eq!(m.envoy_rejects, 8 * 3 * 2 * 2 * 2);
    assert_eq!(m.passed + m.envoy_rejects, 8 * 3 * 7 * 2 * 2 * 2);
}

// ---------------------------------------------------------------- direct model behavior

#[test]
fn upstream_framing_follows_the_request_header_map() {
    let sb = sandbox();
    let r = rig(&sb.normalize().expect("adm"));
    let body = br#"{"name":"a","limit":"25"}"#;
    for framing in Framing::ALL {
        for up in [UpstreamProto::H1, UpstreamProto::H2] {
            let req = Request::new(&r.method, &r.path, Some("application/json"), body, framing);
            for mode in [Mode::Observe, Mode::Enforce] {
                let o = r.base.run(mode, up, &req);
                let u = o.upstream.expect("upstream");
                assert_eq!(framing_violation(&u), None, "{framing:?} {up:?} {mode:?}");
                let has_cl = u.headers.iter().any(|(k, _)| k == "content-length");
                let has_te = u.headers.iter().any(|(k, _)| k == "transfer-encoding");
                assert_eq!(has_cl, framing.has_content_length());
                assert_eq!(has_te, !framing.has_content_length() && up == UpstreamProto::H1 && !u.body.is_empty() || (framing == Framing::H2Trailers && up == UpstreamProto::H1 && !framing.has_content_length()));
            }
        }
    }
}

#[test]
fn enforce_fixes_the_field_and_the_content_length_and_observe_changes_nothing() {
    let sb = sandbox();
    let r = rig(&sb.normalize().expect("adm"));
    let body = br#"{"name":"a","limit":"25"}"#;
    let req = Request::new(&r.method, &r.path, Some("application/json"), body, Framing::H1ContentLength);
    let refo = r.reference.run(Mode::Enforce, UpstreamProto::H1, &req);
    let enf = r.base.run(Mode::Enforce, UpstreamProto::H1, &req);
    assert_eq!(enf.upstream.as_ref().map(|u| u.body.clone()), Some(br#"{"name":"a","limit":25}"#.to_vec()));
    assert_eq!(framing_violation(enf.upstream.as_ref().expect("u")), None);
    assert_eq!(enf.counters.acted, 1);
    assert_eq!(enf.decision.as_ref().map(|d| d.spans.len()), Some(1));
    let obs = r.base.run(Mode::Observe, UpstreamProto::H1, &req);
    assert_eq!(observation_diff(&refo, &obs, &r.policy), None);
    assert_eq!(obs.counters.acted, 1, "observe still decides");
    assert_eq!(obs.decision, enf.decision, "I-15: same decision in both modes");
}

#[test]
fn off_by_one_and_stale_length_mutants_are_visible_in_a_single_request() {
    let sb = sandbox();
    let r = rig(&sb.normalize().expect("adm"));
    let body = br#"{"name":"a","limit":"25"}"#;
    let req = Request::new(&r.method, &r.path, Some("application/json"), body, Framing::H1ContentLength);
    let stale = r.base.clone().with_fault(Fault::StaleContentLength).run(Mode::Enforce, UpstreamProto::H1, &req);
    assert!(framing_violation(stale.upstream.as_ref().expect("u")).is_some_and(|m| m.contains("content-length")));
    let off = r.base.clone().with_fault(Fault::OffByOneSplice).run(Mode::Enforce, UpstreamProto::H1, &req);
    assert_ne!(off.upstream.expect("u").body, br#"{"name":"a","limit":25}"#.to_vec());
}

#[test]
fn normalization_policy_masks_only_the_listed_fields() {
    let p = NormalizationPolicy::parse(wg_verifier::policy::DEFAULT_NORMALIZATION).expect("policy");
    for h in ["x-request-id", "X-Request-Id", "traceparent", "date", "x-forwarded-proto", "x-forwarded-for", "x-envoy-expected-rq-timeout-ms", "x-envoy-anything"] {
        assert!(p.is_volatile(h), "{h}");
    }
    for h in ["content-type", "authorization", "x-requested-with", "x-forwarding", "user-agent", "tracestate", "x-wiregraft-action"] {
        assert!(!p.is_volatile(h), "{h}");
    }
    assert!(NormalizationPolicy::parse("version = 1\n").is_err(), "an empty list is not a policy");
    assert!(NormalizationPolicy::parse("version = 1\nexact = [\"a\"]\nsurprise = 2\n").is_err());
    assert!(NormalizationPolicy::parse("exact = [\"a\"]\n").is_err(), "version is required");
    assert_eq!(p.sha256.len(), 64);
    assert_ne!(p.sha256, NormalizationPolicy::parse("version = 1\nexact = [\"a\"]\n").expect("p").sha256);
}

#[test]
fn shipped_policy_files_equal_the_compiled_in_defaults() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../policy");
    for (file, compiled) in [
        ("normalization.toml", wg_verifier::policy::DEFAULT_NORMALIZATION),
        ("response-normalization.toml", wg_verifier::policy::DEFAULT_RESPONSE_NORMALIZATION),
        ("revocations.toml", wg_verifier::policy::DEFAULT_REVOCATIONS),
    ] {
        assert_eq!(std::fs::read_to_string(dir.join(file)).expect("policy file"), compiled, "{file}");
    }
    assert!(wg_verifier::policy::ResponsePolicy::parse(wg_verifier::policy::DEFAULT_RESPONSE_NORMALIZATION).is_ok());
    assert!(wg_verifier::policy::Revocations::parse(wg_verifier::policy::DEFAULT_REVOCATIONS).expect("rev").iter().next().is_none());
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(40))]

    // I-15 on arbitrary bytes: every chunking gives the decision of the whole body.
    #[test]
    fn decisions_do_not_depend_on_chunking(body in proptest::collection::vec(any::<u8>(), 0..120), seed in any::<u64>()) {
        let sb = sandbox();
        let r = rig(&sb.normalize().expect("adm"));
        let ok = expiry_of(&r.base);
        let mut rng = Rng::new(seed);
        prop_assert!(check_decision_equivalence(&r.env(&r.base, &ok), &[body], &mut rng).is_ok());
    }

    // I-16 on arbitrary bodies and every termination path.
    #[test]
    fn the_gauge_always_returns(seed in any::<u64>()) {
        let sb = sandbox();
        let r = rig(&sb.normalize().expect("adm"));
        let ok = expiry_of(&r.base);
        let mut rng = Rng::new(seed);
        prop_assert!(check_buffer_accounting(&r.env(&r.base, &ok), &mut rng, 12).is_ok());
    }

    // OBSERVE never changes the request, for any body.
    #[test]
    fn observe_is_byte_identical_for_any_body(body in proptest::collection::vec(any::<u8>(), 0..200)) {
        let sb = sandbox();
        let r = rig(&sb.normalize().expect("adm"));
        let req = Request::new(&r.method, &r.path, Some("application/json"), &body, Framing::H1ContentLength);
        let (a, b) = (r.reference.run(Mode::Observe, UpstreamProto::H1, &req), r.base.run(Mode::Observe, UpstreamProto::H1, &req));
        prop_assert_eq!(observation_diff(&a, &b, &r.policy), None);
    }

    // ENFORCE: whatever the bytes, the result is the input minus quote bytes and framing stays consistent.
    #[test]
    fn enforce_only_ever_removes_quotes(body in proptest::collection::vec(prop_oneof![Just(b'"'), Just(b'1'), Just(b'{'), Just(b'}'), Just(b':'), Just(b','), Just(b'a'), Just(b'\\'), any::<u8>()], 0..60)) {
        let sb = sandbox();
        let r = rig(&sb.normalize().expect("adm"));
        let req = Request::new(&r.method, &r.path, Some("application/json"), &body, Framing::H1ContentLength);
        let o = r.base.run(Mode::Enforce, UpstreamProto::H1, &req);
        let u = o.upstream.expect("u");
        prop_assert_eq!(framing_violation(&u), None);
        let mut j = 0;
        for &b in &body {
            if u.body.get(j) == Some(&b) { j += 1; } else { prop_assert_eq!(b, b'"'); }
        }
        prop_assert_eq!(j, u.body.len());
    }
}

#[test]
fn directed_and_iid_cases_never_panic_the_model() {
    let sb = sandbox();
    let r = rig(&sb.normalize().expect("adm"));
    let mut rng = Rng::new(3);
    let mut bodies: Vec<Vec<u8>> = gen_directed(&r.spec).into_iter().map(|c| c.body).collect();
    bodies.extend((0..200).map(|_| gen_iid(&r.spec, &mut rng).body));
    for b in bodies {
        for t in [Termination::EndOfStream, Termination::Reset] {
            let req = Request::new(&r.method, &r.path, Some("application/json"), &b, Framing::H2NoContentLength).with_chunks(vec![1, 2, 3]).with_termination(t, 1);
            for m in [Mode::Off, Mode::Observe, Mode::Enforce] {
                let _ = r.base.run(m, UpstreamProto::H1, &req);
            }
        }
    }
}
