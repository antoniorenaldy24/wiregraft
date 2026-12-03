//! OBSERVE never replies (REQ-A-05), and buffer accounting, caps and self-expiry (REQ-A-06 -> REQ-S-01..03).
mod common;

use common::*;
use serde_json::Value;
use wg_abi::Action;
use wg_block::St;

const GOOD: &[u8] = br#"{"name":"x","limit":25}"#;
const POISON: &[u8] = br#"{"name":"x","limit":"#;

fn observe(trigger: Value) -> (Model, wg_block::Root) {
    configured(&config("OBSERVE", trigger, ""))
}

fn enforce(trigger: Value, extra: &str) -> (Model, wg_block::Root) {
    configured(&config("ENFORCE", trigger, extra))
}

// ---------------------------------------------------------------- OBSERVE

#[test]
fn observe_records_the_decision_and_never_replies_pauses_or_reads_more_than_a_chunk() {
    let triggers: Vec<(Value, &[u8], &[u8])> = vec![
        (json_syntax(), POISON, GOOD),
        (invalid_utf8(), b"{\"a\":\"\xff\"}", GOOD),
        (nul_at("/name"), br#"{"name":"a\u0000b"}"#, GOOD),
        (depth_over(2), br#"[[[1]]]"#, GOOD),
        (body_over(10), br#"{"name":"xxxxxxxxxxxxxxxx"}"#, br#"{"a":1}"#),
    ];
    for (trigger, poison, good) in triggers {
        for semantics in [BodySize::Chunk, BodySize::Cumulative] {
            for (body, expect) in [(poison, true), (good, false)] {
                let (host, root) = observe(trigger.clone());
                let mut env = Env::new(&host, &root, semantics);
                let chunks: Vec<&[u8]> = body.chunks(3).collect();
                host.clear_calls();
                env.run(headers_with(Some(body.len()), &[]), &chunks, 400);
                let what = format!("{trigger} {} {semantics:?}", String::from_utf8_lossy(body));
                assert!(env.actions.iter().all(|a| *a == Action::Continue), "{what}: {:?}", env.actions);
                assert_eq!(host.calls_to("send_local_response"), 0, "{what}");
                assert!(!env.replied(), "{what}");
                assert_eq!(env.stream.would_act(), expect, "{what}");
                assert_eq!(env.upstream_body, body, "{what}: byte identity (I-2B-obs)");
                assert!(env.headers_released);
                assert_eq!(host.metric("wg.buffered_streams"), 0);
                assert_eq!(host.metric("wg.acted"), 0, "{what}: OBSERVE never acts");
                assert_eq!(host.metric("wg.would_act"), i64::from(expect), "{what}");
                assert_eq!(host.metric("wg.decisions"), 1, "{what}");
            }
        }
    }
}

#[test]
fn observe_decides_header_time_triggers_without_replying() {
    let (host, root) = observe(encoding());
    let mut env = Env::new(&host, &root, BodySize::Chunk);
    assert_eq!(env.headers(headers_with(Some(5), &[("content-encoding", "gzip")]), false), Action::Continue);
    assert!(env.stream.would_act());
    env.body(b"12345", true); // ignored after the decision
    env.respond(415);
    env.end(End::Normal);
    assert_eq!(host.calls_to("send_local_response"), 0);
    assert_eq!(host.metric("wg.would_act"), 1);
    assert_eq!(host.metric("wg.vetoes"), 1, "415 is not in F (400, 422, 500)");

    let (host, root) = observe(body_over(10));
    let mut env = Env::new(&host, &root, BodySize::Chunk);
    assert_eq!(env.headers(headers_with(Some(11), &[]), false), Action::Continue);
    assert!(env.stream.would_act());
    env.end(End::Normal);
}

#[test]
fn observe_empty_body_follows_the_same_rule_as_enforce() {
    let (host, root) = observe(json_syntax());
    let mut env = Env::new(&host, &root, BodySize::Chunk);
    assert_eq!(env.headers(headers_with(Some(0), &[]), true), Action::Continue);
    assert!(env.stream.would_act());
    env.respond(400);
    env.end(End::Normal);
    assert_eq!(host.metric("wg.would_act"), 1);
    assert_eq!(host.metric("wg.vetoes"), 0);
    assert_eq!(host.calls_to("request_body"), 0);
    let (host, root) = configured(&config("OBSERVE", json_syntax(), r#""requires_body":false"#));
    let mut env = Env::new(&host, &root, BodySize::Chunk);
    env.headers(headers_with(Some(0), &[]), true);
    assert!(!env.stream.would_act());
}

#[test]
fn veto_when_a_would_act_request_succeeds_upstream() {
    for (status, vetoed) in [(200, 1), (404, 1), (400, 0), (422, 0), (500, 0)] {
        let (host, root) = observe(json_syntax());
        let mut env = Env::new(&host, &root, BodySize::Chunk);
        env.run(headers_with(Some(POISON.len()), &[]), &[POISON], status);
        assert_eq!(host.metric("wg.vetoes"), vetoed, "status {status}");
    }
}

#[test]
fn correlation_classes() {
    // response before the decision: undetermined
    let (host, root) = observe(json_syntax());
    let mut env = Env::new(&host, &root, BodySize::Chunk);
    env.headers(headers_with(Some(POISON.len()), &[]), false);
    env.body(&POISON[..5], false);
    env.respond(400);
    env.body(&POISON[5..], true);
    env.end(End::Normal);
    assert_eq!(host.metric("wg.undetermined"), 1);
    assert_eq!(host.metric("wg.vetoes"), 0);
    // request never ends: aborted, on every end path
    for how in [End::Normal, End::DoneDelete, End::DeleteOnly] {
        let (host, root) = observe(json_syntax());
        let mut env = Env::new(&host, &root, BodySize::Chunk);
        env.headers(headers_with(Some(10), &[]), false);
        env.body(b"{\"a\"", false);
        env.end(how);
        assert_eq!(host.metric("wg.aborted"), 1, "{how:?}");
    }
    // finished but no response at all: aborted
    let (host, root) = observe(json_syntax());
    let mut env = Env::new(&host, &root, BodySize::Chunk);
    env.headers(headers_with(Some(GOOD.len()), &[]), false);
    env.body(GOOD, true);
    env.end(End::Normal);
    assert_eq!(host.metric("wg.aborted"), 1);
    // classified once
    let (host, root) = observe(json_syntax());
    let mut env = Env::new(&host, &root, BodySize::Chunk);
    env.run(headers_with(Some(GOOD.len()), &[]), &[GOOD], 200);
    env.stream.on_log(&host);
    env.stream.on_delete(&host);
    assert_eq!(host.metric("wg.decisions"), 1);
}

#[test]
fn observe_and_enforce_reach_the_same_decision_for_every_split() {
    let bodies: &[&[u8]] = &[GOOD, POISON, b"", br#"{"a":1}x"#, b"{\"a\":\"\xff\"}", br#"[[[[1]]]]"#, br#"{"name":"a\u0000"}"#];
    let triggers = [json_syntax(), invalid_utf8(), nul_at("/name"), depth_over(2), body_over(8)];
    for trigger in triggers {
        // one signed configuration per trigger and mode: signing in a debug build is the slow part
        let (observe_cfg, enforce_cfg) = (config("OBSERVE", trigger.clone(), ""), config("ENFORCE", trigger.clone(), ""));
        for body in bodies {
            for size in 1..=body.len().max(1) {
                let chunks: Vec<&[u8]> = body.chunks(size).collect();
                let (oh, or) = configured(&observe_cfg);
                let mut o = Env::new(&oh, &or, BodySize::Chunk);
                o.run(headers_with(Some(body.len()), &[]), &chunks, 400);
                let (eh, er) = configured(&enforce_cfg);
                let mut e = Env::new(&eh, &er, BodySize::Cumulative);
                e.run(headers_with(Some(body.len()), &[]), &chunks, 400);
                assert_eq!(o.stream.would_act(), e.replied(), "{trigger} {} chunk {size}", String::from_utf8_lossy(body));
            }
        }
    }
}

#[test]
fn observe_overflow_is_a_bypass_with_no_decision() {
    let (host, root) = configured(&config("OBSERVE", json_syntax(), r#""limits":{"max_body":20}"#));
    let mut env = Env::new(&host, &root, BodySize::Chunk);
    env.headers(headers_with(None, &[("transfer-encoding", "chunked")]), false);
    let big = br#"{"name":"xxxxxxxxxxxxxxxxxxxxxxxxxxxxxx","limit":"#;
    let chunks: Vec<&[u8]> = big.chunks(10).collect();
    for (i, c) in chunks.iter().enumerate() {
        assert_eq!(env.body(c, i + 1 == chunks.len()), Action::Continue);
    }
    env.respond(400);
    env.end(End::Normal);
    assert_eq!(host.metric("wg.overflow_bypass"), 1);
    assert_eq!(host.metric("wg.decisions") + host.metric("wg.aborted") + host.metric("wg.undetermined"), 0);
    assert_eq!(env.upstream_body, big.to_vec());
}

#[test]
fn observe_ignores_reject_503() {
    let (host, root) = configured(&config_with_overflow("OBSERVE", json_syntax(), "REJECT_503", r#""limits":{"max_body":20}"#));
    let mut env = Env::new(&host, &root, BodySize::Chunk);
    assert_eq!(env.headers(headers_with(Some(99), &[]), false), Action::Continue);
    assert_eq!(host.calls_to("send_local_response"), 0);
    assert_eq!(host.metric("wg.overflow_bypass"), 1);
}

// ---------------------------------------------------------------- buffer accounting (REQ-S-01, I-16)

fn assert_consistent(host: &Model, root: &wg_block::Root) {
    assert_eq!(host.metric("wg.buffered_streams"), i64::from(root.shared().unwrap().buffered()));
}

#[test]
fn every_termination_path_gives_the_slot_back_exactly_once() {
    #[derive(Debug, Clone, Copy)]
    enum Stop {
        Reset(usize),
        CancelledExpect,
        LocalReplyByAnotherFilter(usize),
        Trap(usize),
        DoneDelete(usize),
        Complete,
        /// Our own reply releases the slot at once.
        OurReply,
    }
    for stop in [Stop::Reset(0), Stop::Reset(2), Stop::CancelledExpect, Stop::LocalReplyByAnotherFilter(1), Stop::Trap(0), Stop::Trap(2), Stop::DoneDelete(1), Stop::Complete, Stop::OurReply] {
        for semantics in [BodySize::Chunk, BodySize::Cumulative] {
            let (host, root) = enforce(json_syntax(), "");
            let mut env = Env::new(&host, &root, semantics);
            let body: &[u8] = if matches!(stop, Stop::OurReply) { POISON } else { GOOD };
            env.headers(headers_with(Some(body.len()), &[]), false);
            assert_eq!(root.shared().unwrap().buffered(), 1);
            assert_consistent(&host, &root);
            let chunks: Vec<&[u8]> = body.chunks(4).collect();
            match stop {
                Stop::Reset(k) | Stop::Trap(k) | Stop::DoneDelete(k) | Stop::LocalReplyByAnotherFilter(k) => {
                    for c in chunks.iter().take(k) {
                        env.body(c, false);
                    }
                    if let Stop::LocalReplyByAnotherFilter(_) = stop {
                        env.respond(503);
                    }
                    env.end(match stop {
                        Stop::Trap(_) => End::DeleteOnly,
                        Stop::DoneDelete(_) => End::DoneDelete,
                        _ => End::Normal,
                    });
                }
                Stop::CancelledExpect => env.end(End::Normal),
                Stop::Complete | Stop::OurReply => {
                    for (i, c) in chunks.iter().enumerate() {
                        env.body(c, i + 1 == chunks.len());
                    }
                    if matches!(stop, Stop::OurReply) {
                        assert!(env.replied());
                        assert_eq!(root.shared().unwrap().buffered(), 0, "released at the reply, before on_done");
                    }
                    env.respond(200);
                    env.end(End::Normal);
                }
            }
            assert_eq!(root.shared().unwrap().buffered(), 0, "{stop:?} {semantics:?}");
            assert_eq!(root.shared().unwrap().tracked_sources(), 0);
            assert_eq!(host.metric("wg.buffered_streams"), 0, "{stop:?}: gauge returns to its prior value");
            assert!(!env.stream.holds_slot());
        }
    }
}

#[test]
fn ten_thousand_aborted_streams_leave_the_gauge_at_zero() {
    let (host, root) = enforce(json_syntax(), r#""limits":{"max_buffered_streams":1000000,"max_per_source":1000000}"#);
    for i in 0..10_000u32 {
        let mut env = Env::new(&host, &root, BodySize::Cumulative);
        env.headers(headers_with(Some(GOOD.len()), &[("x-envoy-external-address", if i % 2 == 0 { "198.51.100.1" } else { "198.51.100.2" })]), false);
        env.body(&GOOD[..(1 + (i as usize % 20))], false);
        env.end(match i % 3 {
            0 => End::Normal,
            1 => End::DoneDelete,
            _ => End::DeleteOnly,
        });
    }
    assert_eq!(host.metric("wg.buffered_streams"), 0);
    assert_eq!(root.shared().unwrap().buffered(), 0);
    assert_eq!(root.shared().unwrap().tracked_sources(), 0);
}

// ---------------------------------------------------------------- caps (REQ-S-02)

#[test]
fn global_and_per_source_caps_bypass() {
    let (host, root) = enforce(json_syntax(), r#""limits":{"max_buffered_streams":3,"max_per_source":2}"#);
    let mut envs = Vec::new();
    let sources = ["198.51.100.1", "198.51.100.1", "198.51.100.1", "198.51.100.2", "198.51.100.3", "198.51.100.4"];
    let mut actions = Vec::new();
    for ip in sources {
        let mut env = Env::new(&host, &root, BodySize::Cumulative);
        actions.push(env.headers(headers_with(Some(GOOD.len()), &[("x-envoy-external-address", ip)]), false));
        envs.push(env);
        assert_consistent(&host, &root);
    }
    // 1st, 2nd (same source, limit 2) and the 4th take slots; the 3rd hits the per-source cap; the 5th and 6th the global cap
    assert_eq!(actions, [Action::Pause, Action::Pause, Action::Continue, Action::Pause, Action::Continue, Action::Continue]);
    assert_eq!(host.metric("wg.cap_bypass"), 3);
    assert_eq!(root.shared().unwrap().buffered(), 3);
    for env in envs.iter_mut() {
        env.end(End::Normal);
    }
    assert_eq!(root.shared().unwrap().buffered(), 0);
    assert_eq!(root.shared().unwrap().tracked_sources(), 0);
    assert_eq!(host.metric("wg.buffered_streams"), 0);
}

// ---------------------------------------------------------------- self-expiry (REQ-S-03, I-8)

#[test]
fn after_expiry_the_module_behaves_exactly_like_off() {
    let (host, root) = enforce(json_syntax(), r#""expires_at_ns":1000"#);
    host.s.borrow_mut().now_ns = 999;
    let mut live = Env::new(&host, &root, BodySize::Cumulative);
    live.run(headers_with(Some(POISON.len()), &[]), &[POISON], 200);
    assert!(live.replied(), "active just before expiry");
    for now in [1000u64, 1001, u64::MAX] {
        host.s.borrow_mut().now_ns = now;
        host.clear_calls();
        let mut env = Env::new(&host, &root, BodySize::Cumulative);
        env.run(headers_with(Some(POISON.len()), &[]), &[POISON], 200);
        assert!(!env.replied(), "now={now}");
        assert!(env.actions.iter().all(|a| *a == Action::Continue));
        assert_eq!(env.upstream_body, POISON);
        for call in ["request_headers", "request_body", "send_local_response"] {
            assert_eq!(host.calls_to(call), 0, "expired: {call} (now={now})");
        }
    }
    assert_eq!(host.metric("wg.expired"), 3);
    assert_eq!(host.metric("wg.buffered_streams"), 0);
}

#[test]
fn expiry_between_headers_and_end_of_body_lets_the_request_through() {
    let (host, root) = enforce(json_syntax(), r#""expires_at_ns":1000"#);
    host.s.borrow_mut().now_ns = 10;
    let mut env = Env::new(&host, &root, BodySize::Cumulative);
    assert_eq!(env.headers(headers_with(Some(POISON.len()), &[]), false), Action::Pause);
    env.body(&POISON[..5], false);
    host.s.borrow_mut().now_ns = 2000;
    assert_eq!(env.body(&POISON[5..], true), Action::Continue);
    assert_eq!(env.upstream_body, POISON);
    assert!(!env.replied());
    env.end(End::Normal);
    assert_eq!(root.shared().unwrap().buffered(), 0);
}

#[test]
fn a_broken_clock_fails_towards_off() {
    let (host, root) = enforce(json_syntax(), r#""expires_at_ns":1000"#);
    host.s.borrow_mut().clock_fails = true;
    let mut env = Env::new(&host, &root, BodySize::Cumulative);
    env.run(headers_with(Some(POISON.len()), &[]), &[POISON], 200);
    assert!(!env.replied());
    assert_eq!(host.metric("wg.expired"), 1);
    // without an expiry configured the clock is never read
    let (host, root) = enforce(json_syntax(), "");
    host.s.borrow_mut().clock_fails = true;
    let mut env = Env::new(&host, &root, BodySize::Cumulative);
    env.run(headers_with(Some(POISON.len()), &[]), &[POISON], 200);
    assert!(env.replied());
    assert_eq!(host.calls_to("now_ns"), 0);
}

#[test]
fn on_configure_counts_and_rejects_bad_configurations() {
    let host = Model::with_config(&config("OFF", json_syntax(), ""));
    let mut root = wg_block::Root::new();
    assert!(root.on_configure(&host));
    assert!(root.on_configure(&host));
    assert_eq!(host.metric("wg.on_configure"), 2);
    host.s.borrow_mut().plugin_config = Some(b"{bad".to_vec());
    assert!(!root.on_configure(&host));
    assert_eq!(host.metric("wg.on_configure"), 3);
    assert!(root.new_stream().is_none());
    // an A2 IR without a trusted approver is refused at configure time
    let a2_untrusted = format!(r#"{{"mode":"ENFORCE","ir":{}}}"#, ir_value(depth_over(3), "PASSTHROUGH"));
    host.s.borrow_mut().plugin_config = Some(a2_untrusted.into_bytes());
    assert!(!root.on_configure(&host));
    assert!(root.new_stream().is_none());
    assert_eq!(St::Idle, St::Idle);
}
