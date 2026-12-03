//! Host-model PBT for wg-block: random chunking and random termination (reset, timeout, abort, local reply,
//! trap), single streams and interleaved streams under tight caps. Properties: I-2A containment, I-15 decision
//! equivalence, I-2B-obs (OBSERVE never replies), I-16 buffer accounting.
//! A counterexample found here belongs in `docs/PBT-COUNTEREXAMPLES.md`.
mod common;

use common::*;
use proptest::prelude::*;
use serde_json::Value;
use tokenizer::SyntaxClass;
use wg_abi::Action;
use wg_block::Root;

#[derive(Clone, Copy, Debug)]
enum Term {
    Complete,
    Reset(usize),
    Cancelled,
    LocalReply(usize),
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
    let upto = |k: usize| (0..k.min(chunks.saturating_sub(1))).map(Step::Chunk);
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
    let value = prop::sample::select(vec!["1", "\"t\"", "null", "{}", "[1,2]", "[[[1]]]", "\"a\\u0000b\"", "\"\\\\\"", "{\"x\":{\"y\":[]}}"]);
    let key = prop::sample::select(vec!["name", "a", "limit", "x"]);
    let structured = (prop::collection::vec((key, value), 0..4), 0usize..4).prop_map(|(members, mode)| {
        let body = format!("{{{}}}", members.iter().map(|(k, v)| format!("\"{k}\":{v}")).collect::<Vec<_>>().join(","));
        match mode {
            0 => body.into_bytes(),                                   // valid
            1 => body[..body.len().saturating_sub(1)].as_bytes().to_vec(), // truncated
            2 => format!("{body}x").into_bytes(),                    // trailing junk
            _ => {
                let mut b = body.into_bytes();
                b.insert(b.len() / 2, 0xff); // invalid UTF-8
                b
            }
        }
    });
    prop_oneof![8 => structured, 1 => prop::collection::vec(any::<u8>(), 0..48)]
}

fn triggers() -> impl Strategy<Value = Value> {
    prop::sample::select(vec![json_syntax(), invalid_utf8(), nul_at("/name"), depth_over(2), body_over(24), encoding()])
}

/// One signed configuration per (mode, trigger): signing in a debug build is the slow part.
fn configs(mode: &str) -> Vec<(Value, String)> {
    [json_syntax(), invalid_utf8(), nul_at("/name"), depth_over(2), body_over(24), encoding()]
        .into_iter()
        .map(|t| (t.clone(), config(mode, t, "")))
        .collect()
}

thread_local! {
    static ENFORCE: Vec<(Value, String)> = configs("ENFORCE");
    static OBSERVE: Vec<(Value, String)> = configs("OBSERVE");
    static TIGHT: Vec<(Value, String)> = [json_syntax(), depth_over(2), body_over(24)]
        .into_iter()
        .map(|t| (t.clone(), config("ENFORCE", t, r#""limits":{"max_buffered_streams":3,"max_per_source":2}"#)))
        .collect();
}

fn cfg_for(set: &'static std::thread::LocalKey<Vec<(Value, String)>>, trigger: &Value) -> String {
    set.with(|v| v.iter().find(|(t, _)| t == trigger).map(|(_, c)| c.clone()).expect("known trigger"))
}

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

fn request_headers(body_len: usize, with_length: bool, gzip: bool, source: usize) -> wg_abi::HeaderPairs {
    let src = format!("198.51.100.{source}");
    let mut extra: Vec<(&str, &str)> = vec![("x-envoy-external-address", &src)];
    if gzip {
        extra.push(("content-encoding", "gzip"));
    }
    if with_length {
        headers_with(Some(body_len), &extra)
    } else {
        extra.push(("transfer-encoding", "chunked"));
        headers_with(None, &extra)
    }
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(300))]

    /// I-16 and I-2A under any chunking and any termination, in both modes.
    #[test]
    fn single_stream_any_termination(
        trigger in triggers(),
        body in body_strategy(),
        cuts in prop::collection::vec(any::<usize>(), 0..6),
        term in term_strategy(),
        semantics in semantics_strategy(),
        with_length in any::<bool>(),
        gzip in any::<bool>(),
        observe in any::<bool>(),
    ) {
        let json = if observe { cfg_for(&OBSERVE, &trigger) } else { cfg_for(&ENFORCE, &trigger) };
        let (host, root) = configured(&json);
        let mut env = Env::new(&host, &root, semantics);
        let parts = chunked(&body, &cuts);
        let headers = request_headers(body.len(), with_length, gzip, 1);
        for s in steps(term, parts.len()) {
            exec(&mut env, &s, &parts, &headers);
            prop_assert_eq!(host.metric("wg.buffered_streams"), i64::from(root.shared().unwrap().buffered()));
            prop_assert!(root.shared().unwrap().buffered() <= 1);
            // I-2A: once we replied, nothing reached the upstream and the headers were never released
            if env.replied() {
                prop_assert!(env.upstream_body.is_empty());
                prop_assert!(!env.headers_released);
            }
        }
        env.end(End::Normal);
        prop_assert_eq!(host.metric("wg.buffered_streams"), 0);
        prop_assert_eq!(root.shared().unwrap().buffered(), 0);
        prop_assert_eq!(root.shared().unwrap().tracked_sources(), 0);
        prop_assert!(!env.stream.holds_slot());
        if observe {
            prop_assert_eq!(host.calls_to("send_local_response"), 0, "OBSERVE never replies");
            prop_assert!(env.actions.iter().all(|a| *a == Action::Continue), "OBSERVE never pauses");
        }
        prop_assert!(host.s.borrow().total_replies <= 1, "at most one reply per stream");
        if let Some(r) = host.reply() {
            prop_assert!(matches!(r.status, 400 | 413 | 415 | 503));
            prop_assert_ne!(r.status, 422);
            let json: Value = serde_json::from_slice(&r.body).unwrap();
            prop_assert_eq!(json["status"].as_u64(), Some(u64::from(r.status)));
            prop_assert!(r.headers.iter().any(|(k, v)| k == "x-wiregraft-action" && v == "block"));
        }
    }

    /// On a completed request, ENFORCE replies exactly when OBSERVE says it would, for any chunking.
    #[test]
    fn observe_and_enforce_agree(
        trigger in triggers(),
        body in body_strategy(),
        cuts_a in prop::collection::vec(any::<usize>(), 0..6),
        cuts_b in prop::collection::vec(any::<usize>(), 0..6),
        semantics in semantics_strategy(),
        gzip in any::<bool>(),
    ) {
        let (ohost, oroot) = configured(&cfg_for(&OBSERVE, &trigger));
        let mut o = Env::new(&ohost, &oroot, BodySize::Chunk);
        let a = chunked(&body, &cuts_a);
        let a_refs: Vec<&[u8]> = a.iter().map(|p| p.as_slice()).collect();
        o.run(request_headers(body.len(), true, gzip, 3), &a_refs, 400);
        let (ehost, eroot) = configured(&cfg_for(&ENFORCE, &trigger));
        let mut e = Env::new(&ehost, &eroot, semantics);
        let b = chunked(&body, &cuts_b);
        let b_refs: Vec<&[u8]> = b.iter().map(|p| p.as_slice()).collect();
        e.run(request_headers(body.len(), true, gzip, 3), &b_refs, 400);
        prop_assert_eq!(o.stream.would_act(), e.replied(), "{} {:?}", trigger, String::from_utf8_lossy(&body));
        prop_assert_eq!(ohost.metric("wg.would_act") == 1, ehost.metric("wg.acted") == 1);
        // OBSERVE is byte-identical to the reference; a contained ENFORCE stream forwards nothing
        prop_assert_eq!(&o.upstream_body, &body);
        if e.replied() {
            prop_assert!(e.upstream_body.is_empty());
        } else {
            prop_assert_eq!(&e.upstream_body, &body);
        }
    }

    /// A body the tokenizer calls valid is never blocked by the syntax triggers, and an invalid one always is.
    #[test]
    fn syntax_trigger_matches_the_tokenizer(
        body in body_strategy(),
        cuts in prop::collection::vec(any::<usize>(), 0..6),
        semantics in semantics_strategy(),
    ) {
        let (host, root) = configured(&cfg_for(&ENFORCE, &json_syntax()));
        let mut env = Env::new(&host, &root, semantics);
        let parts = chunked(&body, &cuts);
        let refs: Vec<&[u8]> = parts.iter().map(|p| p.as_slice()).collect();
        env.run(request_headers(body.len(), true, false, 2), &refs, 200);
        let verdict = tokenizer::plan(&tokenizer::Config::default(), &body).syntax;
        let should = match verdict {
            Ok(()) => false,
            Err(SyntaxClass::Depth) => false,
            Err(_) => true,
        };
        prop_assert_eq!(env.replied(), should);
    }

    /// Interleaved streams under tight caps: the gauge always equals the root's count, never exceeds the cap,
    /// replied streams forward nothing, and everything is zero at the end.
    #[test]
    fn interleaved_streams_under_caps(
        scripts in prop::collection::vec(
            (body_strategy(), prop::collection::vec(any::<usize>(), 0..4), term_strategy(), 1usize..4, any::<bool>()),
            1..8,
        ),
        schedule in prop::collection::vec(any::<usize>(), 0..80),
        which in 0usize..3,
        semantics in semantics_strategy(),
    ) {
        let trigger = [json_syntax(), depth_over(2), body_over(24)][which].clone();
        let (host, root) = configured(&cfg_for(&TIGHT, &trigger));
        let mut runs = Vec::new();
        for (body, cuts, term, source, with_length) in &scripts {
            let parts = chunked(body, cuts);
            let headers = request_headers(body.len(), *with_length, false, *source);
            runs.push((Env::new(&host, &root, semantics), parts.clone(), headers, steps(*term, parts.len()), 0usize));
        }
        let check = |host: &Model, root: &Root| -> Result<(), TestCaseError> {
            let shared = root.shared().unwrap();
            prop_assert_eq!(host.metric("wg.buffered_streams"), i64::from(shared.buffered()));
            prop_assert!(shared.buffered() <= 3, "global cap");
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
        for (env, _, _, _, _) in runs.iter_mut() {
            env.end(End::Normal);
            check(&host, &root)?;
            if env.replied() {
                prop_assert!(env.upstream_body.is_empty() && !env.headers_released);
            }
        }
        prop_assert_eq!(host.metric("wg.buffered_streams"), 0);
        prop_assert_eq!(root.shared().unwrap().buffered(), 0);
        prop_assert_eq!(root.shared().unwrap().tracked_sources(), 0);
    }
}

#[test]
fn model_sanity_poison_is_contained_and_clean_is_forwarded() {
    let (host, root) = configured(&cfg_for(&ENFORCE, &json_syntax()));
    let mut env = Env::new(&host, &root, BodySize::Cumulative);
    let parts = chunked(b"{\"a\":", &[2]);
    for s in steps(Term::Complete, parts.len()) {
        exec(&mut env, &s, &parts, &request_headers(5, true, false, 1));
    }
    assert_contained(&env);
    let (host, root) = configured(&cfg_for(&ENFORCE, &json_syntax()));
    let mut env = Env::new(&host, &root, BodySize::Cumulative);
    let parts = chunked(b"{\"a\":1}", &[3]);
    for s in steps(Term::Complete, parts.len()) {
        exec(&mut env, &s, &parts, &request_headers(7, true, false, 1));
    }
    assert_eq!(env.actions, vec![Action::Pause, Action::Pause, Action::Continue]);
    assert_eq!(env.upstream_body, b"{\"a\":1}");
}
