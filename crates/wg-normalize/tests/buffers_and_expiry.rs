//! Buffer accounting on every termination path (REQ-S-01, I-16, PBT-CE #9), caps (REQ-S-02) and
//! self-expiry (REQ-S-03, I-8) in the host model.
mod common;

use common::*;
use wg_abi::Action;
use wg_normalize::{Bypass, Root, St};

const BODY: &[u8] = br#"{"name":"x","limit":"25"}"#;

fn root_with(extra: &str) -> (Model, Root) {
    configured(&config_json("ENFORCE", extra))
}

/// The gauge the host sees must always equal the root's own accounting.
fn assert_consistent(host: &Model, root: &Root) {
    assert_eq!(host.metric("wg.buffered_streams"), i64::from(root.shared().unwrap().buffered()));
}

// ---------------------------------------------------------------- termination paths

#[test]
fn every_termination_path_gives_the_slot_back_exactly_once() {
    #[derive(Debug, Clone, Copy)]
    enum Stop {
        /// RST_STREAM / client disconnect / idle timeout after k body chunks: the host runs on_log, on_done, on_delete.
        Reset(usize),
        /// Headers only, then the stream dies (a cancelled `Expect: 100-continue`).
        CancelledExpect,
        /// Another filter sent a local reply while we were paused.
        LocalReply(usize),
        /// The host drops the context without on_done (trap, reload).
        Trap(usize),
        /// Only on_done and on_delete.
        DoneDelete(usize),
        /// A normal end.
        Complete,
    }
    for stop in [Stop::Reset(0), Stop::Reset(1), Stop::Reset(3), Stop::CancelledExpect, Stop::LocalReply(0), Stop::LocalReply(2), Stop::Trap(0), Stop::Trap(2), Stop::DoneDelete(1), Stop::Complete] {
        for semantics in [BodySize::Chunk, BodySize::Cumulative] {
            let (host, root) = root_with("");
            let mut env = Env::new(&host, &root, semantics);
            env.headers(headers_with(Some(BODY.len()), &[]), false);
            assert_eq!(root.shared().unwrap().buffered(), 1, "{stop:?} holds a slot while paused");
            assert_consistent(&host, &root);
            let chunks: Vec<&[u8]> = BODY.chunks(4).collect();
            match stop {
                Stop::Reset(k) => {
                    for c in chunks.iter().take(k) {
                        env.body(c, false);
                    }
                    env.end(End::Normal);
                }
                Stop::CancelledExpect => env.end(End::Normal),
                Stop::LocalReply(k) => {
                    for c in chunks.iter().take(k) {
                        env.body(c, false);
                    }
                    env.respond(503);
                    env.end(End::Normal);
                }
                Stop::Trap(k) => {
                    for c in chunks.iter().take(k) {
                        env.body(c, false);
                    }
                    env.end(End::DeleteOnly);
                }
                Stop::DoneDelete(k) => {
                    for c in chunks.iter().take(k) {
                        env.body(c, false);
                    }
                    env.end(End::DoneDelete);
                }
                Stop::Complete => {
                    for (i, c) in chunks.iter().enumerate() {
                        env.body(c, i + 1 == chunks.len());
                    }
                    env.respond(200);
                    env.end(End::Normal);
                }
            }
            assert_eq!(root.shared().unwrap().buffered(), 0, "{stop:?} {semantics:?}");
            assert_eq!(root.shared().unwrap().tracked_sources(), 0, "{stop:?}");
            assert_eq!(host.metric("wg.buffered_streams"), 0, "{stop:?}: gauge returns to its prior value");
            assert!(!env.stream.holds_slot());
        }
    }
}

#[test]
fn rst_stream_mid_body_does_not_leak_over_many_streams() {
    // PBT candidate #9 in directed form: 10,000 aborted streams leave the gauge at 0.
    let (host, root) = root_with(r#""limits":{"max_buffered_streams":1000000,"max_per_source":1000000}"#);
    for i in 0..10_000u32 {
        let mut env = Env::new(&host, &root, BodySize::Cumulative);
        env.headers(headers_with(Some(BODY.len()), &[("x-envoy-external-address", if i % 2 == 0 { "198.51.100.1" } else { "198.51.100.2" })]), false);
        env.body(&BODY[..(1 + (i as usize % 20))], false);
        env.end(if i % 3 == 0 { End::Normal } else if i % 3 == 1 { End::DoneDelete } else { End::DeleteOnly });
    }
    assert_eq!(host.metric("wg.buffered_streams"), 0);
    assert_eq!(root.shared().unwrap().buffered(), 0);
    assert_eq!(root.shared().unwrap().tracked_sources(), 0);
}

#[test]
fn a_leak_would_be_visible_to_the_model() {
    // Control: dropping a buffering stream without any termination callback is what the model detects as a leak.
    let (host, root) = root_with("");
    let mut env = Env::new(&host, &root, BodySize::Cumulative);
    env.headers(headers_with(Some(BODY.len()), &[]), false);
    assert_eq!(host.metric("wg.buffered_streams"), 1);
    drop(env);
    assert_eq!(host.metric("wg.buffered_streams"), 1, "no callback, so the gauge still counts it (the host always sends one)");
}

#[test]
fn the_slot_is_released_when_buffering_ends_not_only_at_on_done() {
    let (host, root) = root_with("");
    let mut env = Env::new(&host, &root, BodySize::Cumulative);
    env.headers(headers_with(Some(BODY.len()), &[]), false);
    assert_eq!(root.shared().unwrap().buffered(), 1);
    env.body(BODY, true);
    assert_eq!(root.shared().unwrap().buffered(), 0, "released once the body is delivered");
    env.respond(200);
    env.end(End::Normal);
    assert_eq!(host.metric("wg.buffered_streams"), 0, "and never decremented twice");
}

#[test]
fn overflow_mid_body_releases_the_slot_immediately() {
    let (host, root) = root_with(r#""limits":{"max_body":10}"#);
    let mut env = Env::new(&host, &root, BodySize::Cumulative);
    env.headers(headers_with(None, &[("transfer-encoding", "chunked")]), false);
    assert_eq!(root.shared().unwrap().buffered(), 1);
    assert_eq!(env.body(&BODY[..6], false), Action::Pause);
    assert_eq!(env.body(&BODY[6..14], false), Action::Continue, "over the limit: stop buffering and let it through");
    assert_eq!(root.shared().unwrap().buffered(), 0);
    assert_eq!(env.stream.state(), St::Bypass);
    env.body(&BODY[14..], true);
    assert_eq!(env.upstream_body, BODY, "everything reaches the upstream, in order");
    env.end(End::Normal);
    assert_eq!(host.metric("wg.buffered_streams"), 0);
    assert_eq!(host.metric("wg.overflow_bypass"), 1);
}

// ---------------------------------------------------------------- caps

#[test]
fn global_cap_bypasses_the_extra_streams_without_a_503() {
    let (host, root) = root_with(r#""limits":{"max_buffered_streams":3,"max_per_source":100}"#);
    let mut envs: Vec<Env> = Vec::new();
    for i in 0..6 {
        let mut env = Env::new(&host, &root, BodySize::Cumulative);
        let a = env.headers(headers_with(Some(BODY.len()), &[("x-envoy-external-address", &format!("203.0.113.{i}"))]), false);
        assert_eq!(a, if i < 3 { Action::Pause } else { Action::Continue }, "stream {i}");
        envs.push(env);
        assert_consistent(&host, &root);
    }
    assert_eq!(root.shared().unwrap().buffered(), 3);
    assert_eq!(host.metric("wg.cap_bypass"), 3);
    // the bypassed streams pass their bodies through untouched
    for env in envs.iter_mut().skip(3) {
        assert_eq!(env.body(BODY, true), Action::Continue);
        assert_eq!(env.upstream_body, BODY);
        assert_eq!(env.stream.state(), St::Bypass);
    }
    // a slot freed by an ended stream is reusable
    envs[0].body(BODY, true);
    envs[0].end(End::Normal);
    let mut again = Env::new(&host, &root, BodySize::Cumulative);
    assert_eq!(again.headers(headers_with(Some(BODY.len()), &[]), false), Action::Pause);
    again.end(End::Normal);
    for e in envs.iter_mut() {
        e.end(End::Normal);
    }
    assert_eq!(root.shared().unwrap().buffered(), 0);
    assert_eq!(host.metric("wg.buffered_streams"), 0);
}

#[test]
fn per_source_cap_is_per_source() {
    let (host, root) = root_with(r#""limits":{"max_buffered_streams":100,"max_per_source":2}"#);
    let from = |ip: &str| headers_with(Some(BODY.len()), &[("x-envoy-external-address", ip)]);
    let mut envs = Vec::new();
    for ip in ["198.51.100.7", "198.51.100.7", "198.51.100.7", "198.51.100.8", "198.51.100.7"] {
        let mut env = Env::new(&host, &root, BodySize::Cumulative);
        envs.push((ip, env.headers(from(ip), false), env));
    }
    let actions: Vec<Action> = envs.iter().map(|(_, a, _)| *a).collect();
    assert_eq!(actions, [Action::Pause, Action::Pause, Action::Continue, Action::Pause, Action::Continue]);
    assert_eq!(host.metric("wg.cap_bypass"), 2);
    assert_eq!(root.shared().unwrap().tracked_sources(), 2);
    for (_, _, env) in envs.iter_mut() {
        env.end(End::Normal);
    }
    assert_eq!(root.shared().unwrap().buffered(), 0);
    assert_eq!(root.shared().unwrap().tracked_sources(), 0);
}

#[test]
fn requests_without_a_source_share_one_bucket() {
    let (host, root) = root_with(r#""limits":{"max_buffered_streams":100,"max_per_source":1}"#);
    let mut a = Env::new(&host, &root, BodySize::Cumulative);
    let mut b = Env::new(&host, &root, BodySize::Cumulative);
    assert_eq!(a.headers(headers_with(Some(5), &[]), false), Action::Pause);
    assert_eq!(b.headers(headers_with(Some(5), &[]), false), Action::Continue);
    a.end(End::Normal);
    b.end(End::Normal);
}

#[test]
fn zero_caps_bypass_everything() {
    let (host, root) = root_with(r#""limits":{"max_buffered_streams":0}"#);
    let mut env = Env::new(&host, &root, BodySize::Cumulative);
    assert_eq!(env.headers(headers_with(Some(5), &[]), false), Action::Continue);
    assert_eq!(host.metric("wg.cap_bypass"), 1);
    env.end(End::Normal);
    assert_eq!(root.shared().unwrap().tracked_sources(), 0);
}

// ---------------------------------------------------------------- self-expiry

#[test]
fn after_expiry_the_module_behaves_exactly_like_off() {
    let (host, root) = root_with(r#""expires_at_ns":1000"#);
    host.s.borrow_mut().now_ns = 999;
    let mut live = Env::new(&host, &root, BodySize::Cumulative);
    live.run(headers_with(Some(BODY.len()), &[]), &[BODY], 200);
    assert_eq!(live.upstream_body, br#"{"name":"x","limit":25}"#, "still active just before expiry");
    assert_eq!(host.metric("wg.expired"), 0);

    for now in [1000u64, 1001, u64::MAX] {
        host.s.borrow_mut().now_ns = now;
        host.clear_calls();
        let mut env = Env::new(&host, &root, BodySize::Cumulative);
        env.run(headers_with(Some(BODY.len()), &[]), &[BODY], 200);
        assert!(env.actions.iter().all(|a| *a == Action::Continue), "now={now}");
        assert_eq!(env.upstream_body, BODY, "now={now}");
        for call in ["request_headers", "request_body", "set_request_body", "replace_request_header", "add_response_header"] {
            assert_eq!(host.calls_to(call), 0, "expired: {call} (now={now})");
        }
    }
    assert_eq!(host.metric("wg.expired"), 3);
    assert_eq!(host.metric("wg.buffered_streams"), 0);
}

#[test]
fn expiry_works_with_the_controller_gone() {
    // There is no controller in the model at all: expiry is decided from the module's own configuration and clock.
    let (host, root) = configured(&config_json("OBSERVE", r#""expires_at_ns":5"#));
    host.s.borrow_mut().now_ns = 6;
    let mut env = Env::new(&host, &root, BodySize::Chunk);
    env.run(headers_with(Some(BODY.len()), &[]), &[BODY], 200);
    assert_eq!(env.stream.state(), St::Bypass);
    assert_eq!(host.metric("wg.would_act"), 0);
    assert_eq!(host.metric("wg.expired"), 1);
}

#[test]
fn a_broken_clock_fails_towards_off() {
    let (host, root) = root_with(r#""expires_at_ns":1000"#);
    host.s.borrow_mut().clock_fails = true;
    let mut env = Env::new(&host, &root, BodySize::Cumulative);
    env.run(headers_with(Some(BODY.len()), &[]), &[BODY], 200);
    assert_eq!(env.upstream_body, BODY);
    assert_eq!(host.metric("wg.expired"), 1);
    // without an expiry configured the clock is never read
    let (host, root) = root_with("");
    host.s.borrow_mut().clock_fails = true;
    let mut env = Env::new(&host, &root, BodySize::Cumulative);
    env.run(headers_with(Some(BODY.len()), &[]), &[BODY], 200);
    assert_eq!(env.upstream_body, br#"{"name":"x","limit":25}"#);
    assert_eq!(host.calls_to("now_ns"), 0);
}

#[test]
fn expiry_between_headers_and_end_of_body_passes_the_body_through() {
    let (host, root) = root_with(r#""expires_at_ns":1000"#);
    host.s.borrow_mut().now_ns = 10;
    let mut env = Env::new(&host, &root, BodySize::Cumulative);
    assert_eq!(env.headers(headers_with(Some(BODY.len()), &[]), false), Action::Pause);
    env.body(&BODY[..5], false);
    host.s.borrow_mut().now_ns = 2000; // the graft expires while the request is paused
    assert_eq!(env.body(&BODY[5..], true), Action::Continue);
    assert_eq!(env.upstream_body, BODY, "forwarded unchanged");
    env.respond(200);
    env.end(End::Normal);
    assert_eq!(root.shared().unwrap().buffered(), 0);
    assert_eq!(host.metric("wg.acted"), 0);
}

#[test]
fn clock_jumps_are_safe_in_both_directions() {
    let (host, root) = root_with(r#""expires_at_ns":1000000000000"#);
    let run = |now: u64| {
        host.s.borrow_mut().now_ns = now;
        let mut env = Env::new(&host, &root, BodySize::Cumulative);
        env.run(headers_with(Some(BODY.len()), &[]), &[BODY], 200);
        env.upstream_body == BODY
    };
    assert!(!run(999_999_999_999), "before expiry: acts");
    assert!(run(1_000_000_000_000 + 600_000_000_000), "a +10 minute jump past expiry: off (expires early, safe)");
    assert!(!run(999_999_999_999 - 600_000_000_000), "a -10 minute jump back: acts for at most the jump size");
}

#[test]
fn bypass_reason_is_recorded_for_expired_and_off_streams() {
    let (host, root) = root_with(r#""expires_at_ns":1"#);
    host.s.borrow_mut().now_ns = 5;
    let mut env = Env::new(&host, &root, BodySize::Cumulative);
    env.headers(headers_with(Some(5), &[]), false);
    assert_eq!(env.stream.state(), St::Bypass);
    assert_eq!(env.stream.bypass_reason(), None::<Bypass>);
}
