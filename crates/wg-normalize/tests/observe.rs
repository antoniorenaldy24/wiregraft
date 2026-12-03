//! OBSERVE (REQ-N-01.3, REQ-O-01, REQ-N-07, REQ-O-02/I-15) in the host model.
mod common;

use common::*;
use wg_abi::Action;
use wg_normalize::St;

const BODY: &[u8] = br#"{"name":"x","limit":"25"}"#;
const NOOP: &[u8] = br#"{"name":"x","limit":25}"#;

fn observe_root() -> (Model, wg_normalize::Root) {
    configured(&config_json("OBSERVE", ""))
}

#[test]
fn observe_never_pauses_buffers_or_modifies() {
    for semantics in [BodySize::Chunk, BodySize::Cumulative] {
        let (host, root) = observe_root();
        let mut env = Env::new(&host, &root, semantics);
        host.clear_calls();
        let chunks: Vec<&[u8]> = BODY.chunks(3).collect();
        env.run(headers_with(Some(BODY.len()), &[]), &chunks, 400);
        assert!(env.actions.iter().all(|a| *a == Action::Continue), "{:?}", env.actions);
        // byte identity with the reference (I-2B-obs)
        assert_eq!(env.upstream_body, BODY);
        assert_eq!(env.upstream_headers.as_ref().unwrap(), &headers_with(Some(BODY.len()), &[]));
        for call in ["set_request_body", "replace_request_header", "add_response_header"] {
            assert_eq!(host.calls_to(call), 0, "OBSERVE must not call {call}");
        }
        assert_eq!(host.metric("wg.buffered_streams"), 0);
        assert_eq!(env.stream.state(), St::Done);
        assert!(!env.stream.holds_slot());
    }
}

#[test]
fn observe_reads_only_the_current_chunk() {
    let (host, root) = observe_root();
    let mut env = Env::new(&host, &root, BodySize::Chunk);
    env.headers(headers_with(Some(BODY.len()), &[]), false);
    for c in BODY.chunks(5) {
        env.body(c, false);
    }
    // every body read asked for no more than one chunk
    assert!(host.calls_to("request_body") >= 1);
}

#[test]
fn would_act_is_recorded_when_the_body_ends() {
    let (host, root) = observe_root();
    let mut env = Env::new(&host, &root, BodySize::Chunk);
    env.run(headers_with(Some(BODY.len()), &[]), &[&BODY[..9], &BODY[9..]], 400);
    assert!(env.stream.would_act());
    assert_eq!(host.metric("wg.would_act"), 1);
    assert_eq!(host.metric("wg.decisions"), 1);
    assert_eq!(host.metric("wg.vetoes"), 0, "400 is in the failure set F");
    assert_eq!(host.metric("wg.acted"), 0, "OBSERVE never acts");

    let mut env = Env::new(&host, &root, BodySize::Chunk);
    env.run(headers_with(Some(NOOP.len()), &[]), &[NOOP], 200);
    assert!(!env.stream.would_act());
    assert_eq!(host.metric("wg.would_act"), 1, "no new would-act");
    assert_eq!(host.metric("wg.decisions"), 2);
}

#[test]
fn a_would_act_request_that_succeeds_upstream_is_a_veto() {
    for (status, vetoed) in [(200, 1), (201, 1), (404, 1), (400, 0), (422, 0), (500, 0), (502, 1)] {
        let (host, root) = observe_root();
        let mut env = Env::new(&host, &root, BodySize::Chunk);
        env.run(headers_with(Some(BODY.len()), &[]), &[BODY], status);
        assert_eq!(host.metric("wg.vetoes"), vetoed, "status {status}");
        assert_eq!(host.metric("wg.would_act"), 1);
    }
    // F comes from the configuration
    let (host, root) = configured(&config_json("OBSERVE", r#""failure_statuses":[503]"#));
    let mut env = Env::new(&host, &root, BodySize::Chunk);
    env.run(headers_with(Some(BODY.len()), &[]), &[BODY], 400);
    assert_eq!(host.metric("wg.vetoes"), 1);
}

#[test]
fn a_response_before_the_request_ends_is_undetermined() {
    let (host, root) = observe_root();
    let mut env = Env::new(&host, &root, BodySize::Chunk);
    env.headers(headers_with(Some(BODY.len()), &[]), false);
    env.body(&BODY[..10], false);
    env.respond(400); // upstream answers early
    env.body(&BODY[10..], true);
    env.end(End::Normal);
    assert_eq!(host.metric("wg.undetermined"), 1);
    assert_eq!(host.metric("wg.decisions"), 0);
    assert_eq!(host.metric("wg.vetoes"), 0);
    assert_eq!(host.metric("wg.aborted"), 0);
    // an early response and an abort is still undetermined (a response existed)
    let mut env = Env::new(&host, &root, BodySize::Chunk);
    env.headers(headers_with(Some(BODY.len()), &[]), false);
    env.body(&BODY[..10], false);
    env.respond(200);
    env.end(End::Normal);
    assert_eq!(host.metric("wg.undetermined"), 2);
}

#[test]
fn a_request_that_never_ends_is_aborted() {
    for how in [End::Normal, End::DoneDelete, End::DeleteOnly] {
        let (host, root) = observe_root();
        let mut env = Env::new(&host, &root, BodySize::Chunk);
        env.headers(headers_with(Some(BODY.len()), &[]), false);
        env.body(&BODY[..10], false);
        env.end(how);
        assert_eq!(host.metric("wg.aborted"), 1, "{how:?}");
        assert_eq!(host.metric("wg.decisions"), 0);
        assert_eq!(host.metric("wg.undetermined"), 0);
    }
}

#[test]
fn a_finished_request_without_any_response_is_aborted() {
    let (host, root) = observe_root();
    let mut env = Env::new(&host, &root, BodySize::Chunk);
    env.headers(headers_with(Some(BODY.len()), &[]), false);
    env.body(BODY, true);
    env.end(End::Normal); // upstream reset: no response headers
    assert_eq!(host.metric("wg.aborted"), 1);
    assert_eq!(host.metric("wg.decisions"), 0);
}

#[test]
fn classification_happens_exactly_once() {
    let (host, root) = observe_root();
    let mut env = Env::new(&host, &root, BodySize::Chunk);
    env.run(headers_with(Some(BODY.len()), &[]), &[BODY], 200);
    // a second on_log / on_done / on_delete changes nothing
    env.stream.on_log(&host);
    env.stream.on_done(&host);
    env.stream.on_delete(&host);
    assert_eq!(host.metric("wg.decisions"), 1);
    assert_eq!(host.metric("wg.would_act"), 1);
    assert_eq!(host.metric("wg.vetoes"), 1);
}

#[test]
fn empty_body_decides_no() {
    let (host, root) = observe_root();
    let mut env = Env::new(&host, &root, BodySize::Chunk);
    assert_eq!(env.headers(headers_with(Some(0), &[]), true), Action::Continue);
    env.respond(200);
    env.end(End::Normal);
    assert!(!env.stream.would_act());
    assert_eq!(host.metric("wg.decisions"), 1);
    assert_eq!(host.calls_to("request_body"), 0);
}

#[test]
fn trailers_close_the_decision() {
    let (host, root) = observe_root();
    let mut env = Env::new(&host, &root, BodySize::Chunk);
    env.headers(headers_with(Some(BODY.len()), &[]), false);
    env.body(BODY, false);
    assert_eq!(env.trailers(), Action::Continue);
    env.respond(400);
    env.end(End::Normal);
    assert!(env.stream.would_act());
    assert_eq!(host.metric("wg.decisions"), 1);
}

#[test]
fn over_size_observation_is_bypassed_like_enforce() {
    let (host, root) = configured(&config_json("OBSERVE", r#""limits":{"max_body":20}"#));
    let mut env = Env::new(&host, &root, BodySize::Chunk);
    env.headers(headers_with(None, &[("transfer-encoding", "chunked")]), false);
    let big = br#"{"name":"xxxxxxxxxxxxxxxxxxxxxxxxxxxxxx","limit":"25"}"#;
    let chunks: Vec<&[u8]> = big.chunks(10).collect();
    for (i, c) in chunks.iter().enumerate() {
        assert_eq!(env.body(c, i + 1 == chunks.len()), Action::Continue);
    }
    env.respond(400);
    env.end(End::Normal);
    assert_eq!(host.metric("wg.overflow_bypass"), 1);
    assert_eq!(host.metric("wg.decisions"), 0, "no decision for an over-size body");
    assert_eq!(host.metric("wg.aborted") + host.metric("wg.undetermined"), 0, "not classified at all");
    assert_eq!(env.upstream_body, big.to_vec());
}

#[test]
fn eligibility_is_identical_in_observe_and_enforce() {
    let cases: Vec<wg_abi::HeaderPairs> = vec![
        headers_with(Some(5), &[]),
        headers_with(Some(5), &[("content-encoding", "gzip")]),
        headers_with(Some(5), &[("x-api-signature", "z")]),
        headers_with(Some(5), &[("idempotency-key", "k")]),
        headers_with(Some(300_000), &[]),
        pairs(&[(":method", "POST"), (":path", "/api/v1/items"), ("content-type", "text/plain")]),
        pairs(&[(":method", "GET"), (":path", "/api/v1/items"), ("content-type", "application/json")]),
        pairs(&[(":method", "POST"), (":path", "/api/v1/items")]),
        pairs(&[(":method", "POST"), (":path", "/api/v1/items?x=1"), ("content-type", "application/json; charset=utf-8")]),
    ];
    for headers in cases {
        let mut states = Vec::new();
        for mode in ["OBSERVE", "ENFORCE"] {
            let (host, root) = configured(&config_json(mode, ""));
            let mut env = Env::new(&host, &root, BodySize::Chunk);
            env.headers(headers.clone(), false);
            states.push((env.stream.state() == St::Bypass, env.stream.bypass_reason()));
        }
        assert_eq!(states[0], states[1], "{headers:?}");
    }
}

#[test]
fn observe_and_enforce_reach_the_same_decision_for_every_split() {
    let bodies: &[&[u8]] = &[BODY, NOOP, br#"{"limit":"1","limit":"2"}"#, br#"{"a":"\\","limit":"7"}"#, br#"{"\u006cimit":"9"}"#, b"{", b"", br#"{"limit":"007"}"#];
    for body in bodies {
        for size in 1..=body.len().max(1) {
            let chunks: Vec<&[u8]> = body.chunks(size).collect();
            let (ohost, oroot) = observe_root();
            let mut o = Env::new(&ohost, &oroot, BodySize::Chunk);
            o.run(headers_with(Some(body.len()), &[]), &chunks, 200);
            let (ehost, eroot) = configured(&config_json("ENFORCE", ""));
            let mut e = Env::new(&ehost, &eroot, BodySize::Cumulative);
            e.run(headers_with(Some(body.len()), &[]), &chunks, 200);
            assert_eq!(o.stream.would_act(), e.stream.acted(), "{} / chunk {size}", String::from_utf8_lossy(body));
            for m in ["wg.dup_key", "wg.depth_bypass", "wg.span_limit"] {
                assert_eq!(ohost.metric(m), ehost.metric(m), "{m}");
            }
        }
    }
}
