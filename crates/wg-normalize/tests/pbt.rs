//! Host-model state-machine PBT (task 12): random chunking and random stream termination
//! (reset, timeout, abort, local reply, trap), single streams and interleaved streams.
//! Properties: I-16 buffer accounting, I-3 framing, I-2B value preservation, I-15 decision equivalence,
//! OBSERVE byte identity (I-2B-obs). A counterexample found here belongs in `docs/PBT-COUNTEREXAMPLES.md`.
mod common;

use common::*;
use proptest::prelude::*;
use tokenizer::{plan, Outcome};
use wg_abi::Action;
use wg_normalize::Root;

#[derive(Clone, Copy, Debug)]
enum Term {
    Complete,
    /// RST_STREAM / disconnect / idle timeout after k chunks.
    Reset(usize),
    /// Headers only (a cancelled `Expect: 100-continue`).
    Cancelled,
    /// Another filter's local reply after k chunks.
    LocalReply(usize),
    /// The context is dropped without on_done (trap, reload).
    Trap(usize),
    DoneDelete(usize),
}

#[derive(Clone, Debug)]
enum Step {
    Headers,
    Chunk(usize),
    Respond(u16),
    End(End),
}

fn steps(term: Term, chunks: usize) -> Vec<Step> {
    let upto = |k: usize| (0..k.min(chunks.saturating_sub(1)).max(if chunks == 0 { 0 } else { 0 })).map(Step::Chunk);
    let mut v = vec![Step::Headers];
    match term {
        Term::Complete => {
            v.extend((0..chunks).map(Step::Chunk));
            v.push(Step::Respond(200));
            v.push(Step::End(End::Normal));
        }
        Term::Reset(k) => {
            v.extend(upto(k));
            v.push(Step::End(End::Normal));
        }
        Term::Cancelled => v.push(Step::End(End::Normal)),
        Term::LocalReply(k) => {
            v.extend(upto(k));
            v.push(Step::Respond(503));
            v.push(Step::End(End::Normal));
        }
        Term::Trap(k) => {
            v.extend(upto(k));
            v.push(Step::End(End::DeleteOnly));
        }
        Term::DoneDelete(k) => {
            v.extend(upto(k));
            v.push(Step::End(End::DoneDelete));
        }
    }
    v
}

fn term_strategy() -> impl Strategy<Value = Term> {
    prop_oneof![
        3 => Just(Term::Complete),
        2 => (0usize..8).prop_map(Term::Reset),
        1 => Just(Term::Cancelled),
        1 => (0usize..8).prop_map(Term::LocalReply),
        1 => (0usize..8).prop_map(Term::Trap),
        1 => (0usize..8).prop_map(Term::DoneDelete),
    ]
}

fn body_strategy() -> impl Strategy<Value = Vec<u8>> {
    let lexical = prop::sample::select(vec![
        r#""25""#, r#""0""#, r#""007""#, "25", r#""-1""#, r#""abc""#, r#""\u0032""#, r#""100001""#, r#""9007199254740992""#, r#""""#, "null",
    ]);
    let key = prop::sample::select(vec!["name", "a", "limit", "x", "\\u006cimit"]);
    let value = prop::sample::select(vec!["1", "\"t\"", "null", "{}", "[1,2]", "\"\\\\\"", "{\"limit\":\"9\"}"]);
    let structured = (prop::collection::vec((key, value), 0..4), lexical, 0usize..5).prop_map(|(noise, lex, at)| {
        let mut members: Vec<String> = noise.into_iter().map(|(k, v)| format!("\"{k}\":{v}")).collect();
        let at = at.min(members.len());
        members.insert(at, format!("\"limit\":{lex}"));
        format!("{{{}}}", members.join(",")).into_bytes()
    });
    prop_oneof![8 => structured, 1 => prop::collection::vec(any::<u8>(), 0..64)]
}

/// Non-empty chunks cut at the given positions.
fn chunked(body: &[u8], cuts: &[usize]) -> Vec<Vec<u8>> {
    let mut at: Vec<usize> = cuts.iter().map(|c| c % (body.len() + 1)).collect();
    at.push(0);
    at.push(body.len());
    at.sort_unstable();
    at.dedup();
    at.windows(2).map(|w| body[w[0]..w[1]].to_vec()).filter(|c| !c.is_empty()).collect()
}

fn semantics_strategy() -> impl Strategy<Value = BodySize> {
    prop_oneof![Just(BodySize::Chunk), Just(BodySize::Cumulative)]
}

fn exec(env: &mut Env, step: &Step, chunks: &[Vec<u8>], headers: &wg_abi::HeaderPairs) {
    match step {
        Step::Headers => {
            env.headers(headers.clone(), chunks.is_empty());
        }
        Step::Chunk(i) => {
            if let Some(c) = chunks.get(*i) {
                env.body(c, *i + 1 == chunks.len());
            }
        }
        Step::Respond(code) => env.respond(*code),
        Step::End(how) => env.end(*how),
    }
}

fn request_headers(body_len: usize, with_length: bool, source: usize) -> wg_abi::HeaderPairs {
    let src = format!("198.51.100.{source}");
    if with_length {
        headers_with(Some(body_len), &[("x-envoy-external-address", &src)])
    } else {
        headers_with(None, &[("transfer-encoding", "chunked"), ("x-envoy-external-address", &src)])
    }
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(400))]

    /// I-16: after every termination path the gauge is back where it started; framing and header discipline hold.
    #[test]
    fn single_stream_any_termination(
        body in body_strategy(),
        cuts in prop::collection::vec(any::<usize>(), 0..6),
        term in term_strategy(),
        semantics in semantics_strategy(),
        with_length in any::<bool>(),
        mode in prop::sample::select(vec!["ENFORCE", "OBSERVE"]),
    ) {
        let (host, root) = configured(&config_json(mode, ""));
        let mut env = Env::new(&host, &root, semantics);
        let parts = chunked(&body, &cuts);
        let headers = request_headers(body.len(), with_length, 1);
        for s in steps(term, parts.len()) {
            exec(&mut env, &s, &parts, &headers);
            // the gauge the host sees equals the root's own count at every step
            prop_assert_eq!(host.metric("wg.buffered_streams"), i64::from(root.shared().unwrap().buffered()));
            prop_assert!(root.shared().unwrap().buffered() <= 1);
        }
        env.end(End::Normal); // no-op if already ended
        prop_assert_eq!(host.metric("wg.buffered_streams"), 0);
        prop_assert_eq!(root.shared().unwrap().buffered(), 0);
        prop_assert_eq!(root.shared().unwrap().tracked_sources(), 0);
        prop_assert!(!env.stream.holds_slot());
        let s = host.s.borrow();
        prop_assert!(!s.late_header_edit, "request headers are only edited before they are released");
        prop_assert!(!s.body_len_mismatch, "orig_len is always the real buffer length");
        prop_assert!(s.replaced_request_headers.iter().all(|(k, _)| k == "content-length"));
        prop_assert!(s.added_response_headers.iter().all(|(k, v)| k == "x-wiregraft-action" && v == b"normalize"));
        // framing toward the upstream: never both, content-length equals the forwarded body when it was forwarded
        if let Some(up) = &env.upstream_headers {
            let has = |n: &str| up.iter().any(|(k, _)| k == n.as_bytes());
            prop_assert!(!(has("content-length") && has("transfer-encoding")));
        }
    }

    /// I-2B, I-3 and I-2B-obs on completed requests.
    #[test]
    fn complete_requests_preserve_values_and_framing(
        body in body_strategy(),
        cuts in prop::collection::vec(any::<usize>(), 0..6),
        semantics in semantics_strategy(),
        with_length in any::<bool>(),
        enforce in any::<bool>(),
    ) {
        let (host, root) = configured(&config_json(if enforce { "ENFORCE" } else { "OBSERVE" }, ""));
        let mut env = Env::new(&host, &root, semantics);
        let parts = chunked(&body, &cuts);
        let headers = request_headers(body.len(), with_length, 2);
        let refs: Vec<&[u8]> = parts.iter().map(|p| p.as_slice()).collect();
        env.run(headers, &refs, 200);
        let oracle = plan(&oracle_config(), &body);
        let up_headers = env.upstream_headers.clone().unwrap();
        let cl = up_headers.iter().find(|(k, _)| k == b"content-length").map(|(_, v)| v.clone());
        if enforce {
            let expected = expected_after_splice(&body);
            prop_assert_eq!(&env.upstream_body, &expected, "only the declared quote bytes are removed");
            prop_assert_eq!(env.stream.acted(), oracle.outcome == Outcome::Splice);
            if let Some(cl) = cl {
                prop_assert_eq!(cl, expected.len().to_string().into_bytes(), "content-length equals the forwarded body");
            }
            prop_assert_eq!(host.s.borrow().added_response_headers.len(), usize::from(oracle.outcome == Outcome::Splice));
        } else {
            prop_assert_eq!(&env.upstream_body, &body, "OBSERVE is byte-identical");
            prop_assert!(env.actions.iter().all(|a| *a == Action::Continue));
            prop_assert_eq!(env.stream.would_act(), oracle.outcome == Outcome::Splice);
            let s = host.s.borrow();
            prop_assert!(s.set_body_calls.is_empty() && s.replaced_request_headers.is_empty() && s.added_response_headers.is_empty());
            if let Some(cl) = cl {
                prop_assert_eq!(cl, body.len().to_string().into_bytes(), "headers unchanged");
            }
        }
        prop_assert!(!(up_headers.iter().any(|(k, _)| k == b"content-length") && up_headers.iter().any(|(k, _)| k == b"transfer-encoding")));
    }

    /// I-15: OBSERVE with any chunking decides what ENFORCE does with the whole body.
    #[test]
    fn observe_and_enforce_agree(
        body in body_strategy(),
        cuts_a in prop::collection::vec(any::<usize>(), 0..6),
        cuts_b in prop::collection::vec(any::<usize>(), 0..6),
        semantics in semantics_strategy(),
    ) {
        let (ohost, oroot) = configured(&config_json("OBSERVE", ""));
        let mut o = Env::new(&ohost, &oroot, BodySize::Chunk);
        let a = chunked(&body, &cuts_a);
        let a_refs: Vec<&[u8]> = a.iter().map(|p| p.as_slice()).collect();
        o.run(request_headers(body.len(), true, 3), &a_refs, 400);
        let (ehost, eroot) = configured(&config_json("ENFORCE", ""));
        let mut e = Env::new(&ehost, &eroot, semantics);
        let b = chunked(&body, &cuts_b);
        let b_refs: Vec<&[u8]> = b.iter().map(|p| p.as_slice()).collect();
        e.run(request_headers(body.len(), true, 3), &b_refs, 400);
        prop_assert_eq!(o.stream.would_act(), e.stream.acted());
        for m in ["wg.dup_key", "wg.depth_bypass", "wg.span_limit", "wg.decisions"] {
            prop_assert_eq!(ohost.metric(m), ehost.metric(m), "{}", m);
        }
        // a would-act request answered 400 is a decided, non-vetoed observation
        prop_assert_eq!(ohost.metric("wg.would_act"), i64::from(o.stream.would_act()));
        prop_assert_eq!(ohost.metric("wg.vetoes"), 0);
    }

    /// Interleaved streams under tight caps: the gauge always equals the root's count, the count never exceeds
    /// the cap, bypassed streams pass through untouched, and everything is zero at the end.
    #[test]
    fn interleaved_streams_under_caps(
        scripts in prop::collection::vec(
            (body_strategy(), prop::collection::vec(any::<usize>(), 0..4), term_strategy(), 1usize..4, any::<bool>()),
            1..8,
        ),
        schedule in prop::collection::vec(any::<usize>(), 0..80),
        semantics in semantics_strategy(),
    ) {
        let (host, root) = configured(&config_json("ENFORCE", r#""limits":{"max_buffered_streams":3,"max_per_source":2}"#));
        let mut runs = Vec::new();
        for (body, cuts, term, source, with_length) in &scripts {
            let parts = chunked(body, cuts);
            let headers = request_headers(body.len(), *with_length, *source);
            let plan_steps = steps(*term, parts.len());
            runs.push((Env::new(&host, &root, semantics), parts, headers, plan_steps, 0usize));
        }
        let check = |host: &Model, root: &Root| -> Result<(), TestCaseError> {
            let shared = root.shared().unwrap();
            prop_assert_eq!(host.metric("wg.buffered_streams"), i64::from(shared.buffered()));
            prop_assert!(shared.buffered() <= 3, "global cap");
            prop_assert!(shared.tracked_sources() <= 3);
            Ok(())
        };
        for pick in &schedule {
            let i = pick % runs.len();
            let (env, parts, headers, plan_steps, next) = &mut runs[i];
            if let Some(step) = plan_steps.get(*next).cloned() {
                *next += 1;
                exec(env, &step, parts, headers);
                check(&host, &root)?;
            }
        }
        // whatever is still running is torn down by the host
        for (env, _, _, _, _) in runs.iter_mut() {
            env.end(End::Normal);
            check(&host, &root)?;
        }
        prop_assert_eq!(host.metric("wg.buffered_streams"), 0);
        prop_assert_eq!(root.shared().unwrap().buffered(), 0);
        prop_assert_eq!(root.shared().unwrap().tracked_sources(), 0);
        prop_assert!(!host.s.borrow().late_header_edit);
    }
}

#[test]
fn model_sanity_every_step_is_exercised() {
    // Guard the strategy itself: a Complete script with several chunks pauses, then continues once.
    let (host, root) = configured(&config_json("ENFORCE", ""));
    let mut env = Env::new(&host, &root, BodySize::Cumulative);
    let parts = chunked(br#"{"limit":"25"}"#, &[3, 8]);
    assert_eq!(parts.len(), 3);
    let headers = request_headers(14, true, 1);
    for s in steps(Term::Complete, parts.len()) {
        exec(&mut env, &s, &parts, &headers);
    }
    assert_eq!(env.actions, vec![Action::Pause, Action::Pause, Action::Pause, Action::Continue]);
    assert_eq!(env.upstream_body, br#"{"limit":25}"#);
}
