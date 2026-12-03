//! ENFORCE (REQ-A-01, REQ-A-03, REQ-A-04, REQ-A-06) in the host model: containment, reply format, the six
//! triggers, empty bodies after the media and encoding checks, overflow, and fail-open.
mod common;

use common::*;
use serde_json::{json, Value};
use wg_abi::Action;
use wg_block::{Bypass, St};

const GOOD: &[u8] = br#"{"name":"x","limit":25}"#;
const POISON: &[u8] = br#"{"name":"x","limit":"#; // truncated JSON

fn run(trigger: Value, extra: &str) -> (Model, wg_block::Root) {
    configured(&config("ENFORCE", trigger, extra))
}

#[test]
fn poison_gets_a_problem_json_400_and_zero_bytes_reach_the_upstream() {
    for semantics in [BodySize::Chunk, BodySize::Cumulative] {
        let (host, root) = run(json_syntax(), "");
        let mut env = Env::new(&host, &root, semantics);
        let chunks: Vec<&[u8]> = POISON.chunks(5).collect();
        env.run(headers_with(Some(POISON.len()), &[]), &chunks, 200);
        assert_contained(&env);
        let r = host.reply().unwrap();
        assert_eq!(r.status, 400);
        assert!(r.headers.contains(&("content-type".to_string(), "application/problem+json".to_string())));
        assert!(r.headers.contains(&("x-wiregraft-action".to_string(), "block".to_string())));
        let body: Value = serde_json::from_slice(&r.body).unwrap();
        assert_eq!(body["status"], 400);
        assert_eq!(r.details, "wg_block_json_syntax_error");
        assert_eq!(host.metric("wg.acted"), 1);
        assert_eq!(host.metric("wg.decisions"), 1);
        assert_eq!(root.shared().unwrap().buffered(), 0);
        assert_eq!(host.metric("wg.buffered_streams"), 0);
    }
}

#[test]
fn clean_requests_continue_exactly_once_with_the_body_untouched() {
    for semantics in [BodySize::Chunk, BodySize::Cumulative] {
        let (host, root) = run(json_syntax(), "");
        let mut env = Env::new(&host, &root, semantics);
        let chunks: Vec<&[u8]> = GOOD.chunks(4).collect();
        env.run(headers_with(Some(GOOD.len()), &[]), &chunks, 200);
        let (last, rest) = env.actions.split_last().unwrap();
        assert_eq!(*last, Action::Continue);
        assert!(rest.iter().all(|a| *a == Action::Pause), "{:?}", env.actions);
        assert_eq!(env.upstream_body, GOOD);
        assert!(env.headers_released);
        assert_eq!(host.calls_to("send_local_response"), 0);
        assert_eq!(host.metric("wg.acted"), 0);
        assert_eq!(host.metric("wg.decisions"), 1);
    }
}

#[test]
fn every_chunking_of_poison_and_clean_bodies_decides_the_same() {
    for (body, poison) in [(GOOD, false), (POISON, true), (&br#"{"a":1}x"#[..], true), (&b"\xff\xfe"[..], true), (&br#"[1,2,3]"#[..], false)] {
        for semantics in [BodySize::Chunk, BodySize::Cumulative] {
            for size in 1..=body.len() {
                let (host, root) = run(json_syntax(), "");
                let mut env = Env::new(&host, &root, semantics);
                let chunks: Vec<&[u8]> = body.chunks(size).collect();
                env.run(headers_with(Some(body.len()), &[]), &chunks, 200);
                assert_eq!(env.replied(), poison, "{} / {semantics:?} / {size}", String::from_utf8_lossy(body));
                if poison {
                    assert_contained(&env);
                } else {
                    assert_eq!(env.upstream_body, body);
                }
                assert_eq!(root.shared().unwrap().buffered(), 0);
            }
        }
    }
}

#[test]
fn invalid_utf8_trigger() {
    let (host, root) = run(invalid_utf8(), "");
    let mut env = Env::new(&host, &root, BodySize::Cumulative);
    env.run(headers_with(Some(8), &[]), &[b"{\"a\":\"\xff\"}"], 200);
    assert_contained(&env);
    assert_eq!(host.reply().unwrap().details, "wg_block_invalid_utf8");
    // valid UTF-8 that is not JSON is not this trigger
    let (host, root) = run(invalid_utf8(), "");
    let mut env = Env::new(&host, &root, BodySize::Cumulative);
    env.run(headers_with(Some(5), &[]), &["not json \u{e9}".as_bytes()], 200);
    assert!(!env.replied());
    assert_eq!(env.upstream_body, "not json \u{e9}".as_bytes());
}

#[test]
fn empty_body_is_evaluated_after_the_media_and_encoding_checks() {
    // END_STREAM on the headers frame, route requires a body: A1 json_syntax_error
    let (host, root) = run(json_syntax(), "");
    let mut env = Env::new(&host, &root, BodySize::Chunk);
    assert_eq!(env.headers(headers_with(Some(0), &[]), true), Action::Pause);
    assert_eq!(host.reply().unwrap().status, 400);
    assert_eq!(host.calls_to("request_body"), 0);
    assert_eq!(host.metric("wg.acted"), 1);
    assert!(!env.headers_released);
    env.respond(400);
    env.end(End::Normal);
    // an empty DATA frame with END_STREAM after a pause gives the same answer
    let (host, root) = run(json_syntax(), "");
    let mut env = Env::new(&host, &root, BodySize::Chunk);
    assert_eq!(env.headers(headers_with(Some(0), &[]), false), Action::Pause);
    assert_eq!(env.body(b"", true), Action::Pause);
    assert_eq!(host.reply().unwrap().status, 400);
    assert!(env.upstream_body.is_empty() && !env.headers_released);
    env.end(End::Normal);
    assert_eq!(root.shared().unwrap().buffered(), 0);
    // the route does not require a body: nothing fires
    let (host, root) = run(json_syntax(), r#""requires_body":false"#);
    let mut env = Env::new(&host, &root, BodySize::Chunk);
    assert_eq!(env.headers(headers_with(Some(0), &[]), true), Action::Continue);
    assert!(host.reply().is_none());
    // invalid_utf8 never fires on an empty body
    let (host, root) = run(invalid_utf8(), "");
    let mut env = Env::new(&host, &root, BodySize::Chunk);
    assert_eq!(env.headers(headers_with(Some(0), &[]), true), Action::Continue);
    // media and encoding checks come first: a wrong media type or an encoded body is a bypass, not a 400
    for headers in [
        pairs(&[(":method", "POST"), (":path", "/api/v1/items"), ("content-type", "text/plain")]),
        headers_with(Some(0), &[("content-encoding", "gzip")]),
        pairs(&[(":method", "POST"), (":path", "/api/v1/items")]),
        pairs(&[(":method", "GET"), (":path", "/api/v1/items"), ("content-type", "application/json")]),
    ] {
        let (host, root) = run(json_syntax(), "");
        let mut env = Env::new(&host, &root, BodySize::Chunk);
        assert_eq!(env.headers(headers.clone(), true), Action::Continue, "{headers:?}");
        assert_eq!(env.stream.state(), St::Bypass);
        assert!(host.reply().is_none());
    }
}

#[test]
fn ineligible_requests_are_never_paused_read_or_answered() {
    let cases: Vec<(&str, wg_abi::HeaderPairs, Bypass)> = vec![
        ("wrong path", pairs(&[(":method", "POST"), (":path", "/other"), ("content-type", "application/json")]), Bypass::Route),
        ("gzip", headers_with(Some(5), &[("content-encoding", "gzip")]), Bypass::ContentEncoding),
        ("signature", headers_with(Some(5), &[("signature", "x")]), Bypass::Signed),
        ("idempotency", headers_with(Some(5), &[("idempotency-key", "k")]), Bypass::Idempotency),
        ("media type", pairs(&[(":method", "POST"), (":path", "/api/v1/items"), ("content-type", "text/plain")]), Bypass::MediaType),
    ];
    for (name, headers, why) in cases {
        let (host, root) = run(json_syntax(), "");
        let mut env = Env::new(&host, &root, BodySize::Cumulative);
        assert_eq!(env.headers(headers, false), Action::Continue, "{name}");
        assert_eq!(env.stream.bypass_reason(), Some(why), "{name}");
        assert_eq!(env.body(POISON, true), Action::Continue, "{name}");
        assert_eq!(env.upstream_body, POISON, "{name}: poison is the backend's problem when the graft does not apply");
        assert_eq!(host.calls_to("request_body"), 0);
        assert_eq!(host.calls_to("send_local_response"), 0);
        env.end(End::Normal);
        assert_eq!(root.shared().unwrap().buffered(), 0);
    }
}

// ---------------------------------------------------------------- A2 triggers

#[test]
fn nul_trigger_replies_400_on_decoded_content() {
    let (host, root) = run(nul_at("/name"), "");
    let mut env = Env::new(&host, &root, BodySize::Cumulative);
    let body = br#"{"name":"a\u0000b"}"#;
    env.run(headers_with(Some(body.len()), &[]), &[&body[..6], &body[6..]], 200);
    assert_contained(&env);
    assert_eq!(host.reply().unwrap().status, 400);
    assert_eq!(host.reply().unwrap().details, "wg_block_string_contains_nul");
    let (host, root) = run(nul_at("/name"), "");
    let mut env = Env::new(&host, &root, BodySize::Cumulative);
    let ok = br#"{"name":"ab","other":"a\u0000b"}"#;
    env.run(headers_with(Some(ok.len()), &[]), &[ok], 200);
    assert!(!env.replied());
    assert_eq!(env.upstream_body, ok);
}

#[test]
fn depth_trigger_replies_400_when_nesting_exceeds_n() {
    for (doc, fire) in [(&br#"{"a":[[1]]}"#[..], true), (br#"{"a":[1]}"#, false), (br#"[[[[1]]]]"#, true), (br#"{"a":"[[[[[[[["}"#, false)] {
        let (host, root) = run(depth_over(2), "");
        let mut env = Env::new(&host, &root, BodySize::Cumulative);
        env.run(headers_with(Some(doc.len()), &[]), &[doc], 200);
        assert_eq!(env.replied(), fire, "{}", String::from_utf8_lossy(doc));
        if fire {
            assert_contained(&env);
            assert_eq!(host.reply().unwrap().status, 400);
        }
    }
}

#[test]
fn body_exceeds_replies_413_before_the_body_when_content_length_says_so() {
    let (host, root) = run(body_over(10), "");
    let mut env = Env::new(&host, &root, BodySize::Cumulative);
    assert_eq!(env.headers(headers_with(Some(11), &[]), false), Action::Pause);
    assert_eq!(host.reply().unwrap().status, 413);
    assert_eq!(host.calls_to("request_body"), 0, "decided from the headers alone");
    assert_eq!(root.shared().unwrap().buffered(), 0);
    env.end(End::Normal);
    // exactly at the limit is fine
    let (host, root) = run(body_over(10), "");
    let mut env = Env::new(&host, &root, BodySize::Cumulative);
    env.run(headers_with(Some(10), &[]), &[b"0123456789"], 200);
    assert!(!env.replied());
    assert_eq!(env.upstream_body, b"0123456789");
}

#[test]
fn body_exceeds_replies_413_from_the_stream_when_there_is_no_content_length() {
    for semantics in [BodySize::Chunk, BodySize::Cumulative] {
        let (host, root) = run(body_over(10), "");
        let mut env = Env::new(&host, &root, semantics);
        env.headers(headers_with(None, &[("transfer-encoding", "chunked")]), false);
        env.body(b"01234", false);
        assert!(!env.replied(), "{semantics:?}: not over yet");
        env.body(b"56789012", false);
        // Chunk semantics only know 8 bytes in this callback; the reply comes at the latest when the body ends
        env.body(b"3", true);
        assert_contained(&env);
        assert_eq!(host.reply().unwrap().status, 413, "{semantics:?}");
        assert_eq!(root.shared().unwrap().buffered(), 0);
    }
}

#[test]
fn encoding_trigger_replies_415_for_any_content_encoding() {
    for v in ["gzip", "br", "deflate", "identity", "zstd"] {
        let (host, root) = run(encoding(), "");
        let mut env = Env::new(&host, &root, BodySize::Cumulative);
        assert_eq!(env.headers(headers_with(Some(5), &[("content-encoding", v)]), false), Action::Pause, "{v}");
        assert_eq!(host.reply().unwrap().status, 415, "{v}");
        assert_eq!(host.calls_to("request_body"), 0);
        env.end(End::Normal);
    }
    let (host, root) = run(encoding(), "");
    let mut env = Env::new(&host, &root, BodySize::Cumulative);
    env.run(headers_with(Some(GOOD.len()), &[]), &[GOOD], 200);
    assert!(!env.replied());
    assert_eq!(env.upstream_body, GOOD);
}

#[test]
fn no_trigger_ever_produces_a_422() {
    let triggers = [json_syntax(), invalid_utf8(), nul_at("/a"), depth_over(1), body_over(1), encoding()];
    for t in triggers {
        let (host, root) = run(t.clone(), "");
        let mut env = Env::new(&host, &root, BodySize::Cumulative);
        let body = b"\xff[[\x00\"a\\u0000\"]]";
        let _ = env.headers(headers_with(Some(body.len()), &[("content-encoding", "gzip")]), false);
        if !env.replied() {
            env.body(body, true);
        }
        if let Some(r) = host.reply() {
            assert_ne!(r.status, 422);
            assert!(matches!(r.status, 400 | 413 | 415));
        }
    }
}

// ---------------------------------------------------------------- overflow, caps, failure (REQ-A-06)

#[test]
fn overflow_bypasses_by_default_and_never_replies() {
    let (host, root) = run(json_syntax(), r#""limits":{"max_body":20}"#);
    let mut env = Env::new(&host, &root, BodySize::Cumulative);
    env.headers(headers_with(None, &[("transfer-encoding", "chunked")]), false);
    let big = br#"{"name":"xxxxxxxxxxxxxxxxxxxxxxxxxxxxxx","limit":"#; // also poison, but it is over the limit
    let chunks: Vec<&[u8]> = big.chunks(10).collect();
    for (i, c) in chunks.iter().enumerate() {
        env.body(c, i + 1 == chunks.len());
    }
    assert!(!env.replied());
    assert_eq!(env.upstream_body, big.to_vec(), "forwarded in full, untouched");
    assert_eq!(host.metric("wg.overflow_bypass"), 1);
    assert_eq!(host.calls_to("send_local_response"), 0);
    env.end(End::Normal);
    assert_eq!(root.shared().unwrap().buffered(), 0);
    // declared too large: same
    let (host, root) = run(json_syntax(), r#""limits":{"max_body":20}"#);
    let mut env = Env::new(&host, &root, BodySize::Cumulative);
    assert_eq!(env.headers(headers_with(Some(21), &[]), false), Action::Continue);
    assert_eq!(host.metric("wg.overflow_bypass"), 1);
    assert!(host.reply().is_none());
}

#[test]
fn reject_503_override_replies_503_for_overflow_only() {
    let (host, root) = configured(&config_with_overflow("ENFORCE", json_syntax(), "REJECT_503", r#""limits":{"max_body":20}"#));
    let mut env = Env::new(&host, &root, BodySize::Cumulative);
    assert_eq!(env.headers(headers_with(Some(21), &[]), false), Action::Pause);
    let r = host.reply().unwrap();
    assert_eq!(r.status, 503);
    assert_eq!(serde_json::from_slice::<Value>(&r.body).unwrap()["status"], 503);
    assert!(r.headers.contains(&("x-wiregraft-action".to_string(), "block".to_string())));
    env.end(End::Normal);
    // streamed overflow
    let (host, root) = configured(&config_with_overflow("ENFORCE", json_syntax(), "REJECT_503", r#""limits":{"max_body":20}"#));
    let mut env = Env::new(&host, &root, BodySize::Cumulative);
    env.headers(headers_with(None, &[("transfer-encoding", "chunked")]), false);
    env.body(b"0123456789", false);
    assert_eq!(env.body(b"0123456789012", false), Action::Pause);
    assert_eq!(host.reply().unwrap().status, 503);
    assert_eq!(root.shared().unwrap().buffered(), 0);
    env.end(End::Normal);
    // the override does not touch ordinary traffic
    let (host, root) = configured(&config_with_overflow("ENFORCE", json_syntax(), "REJECT_503", ""));
    let mut env = Env::new(&host, &root, BodySize::Cumulative);
    env.run(headers_with(Some(GOOD.len()), &[]), &[GOOD], 200);
    assert!(!env.replied());
}

#[test]
fn caps_bypass_instead_of_replying() {
    let (host, root) = run(json_syntax(), r#""limits":{"max_buffered_streams":1,"max_per_source":5}"#);
    let mut a = Env::new(&host, &root, BodySize::Cumulative);
    let mut b = Env::new(&host, &root, BodySize::Cumulative);
    assert_eq!(a.headers(headers_with(Some(5), &[]), false), Action::Pause);
    assert_eq!(b.headers(headers_with(Some(5), &[]), false), Action::Continue);
    assert_eq!(host.metric("wg.cap_bypass"), 1);
    assert_eq!(b.body(POISON, true), Action::Continue, "over the cap: poison passes through, no reply");
    assert!(!b.replied());
    a.body(POISON, true);
    assert!(a.replied());
    a.end(End::Normal);
    b.end(End::Normal);
    assert_eq!(root.shared().unwrap().buffered(), 0);
}

#[test]
fn a_failed_local_reply_fails_open() {
    let (host, root) = run(json_syntax(), "");
    host.s.borrow_mut().fail_reply = true;
    let mut env = Env::new(&host, &root, BodySize::Cumulative);
    env.run(headers_with(Some(POISON.len()), &[]), &[POISON], 200);
    assert_eq!(env.upstream_body, POISON, "FAIL_OPEN: the request continues");
    assert_eq!(*env.actions.last().unwrap(), Action::Continue);
    assert_eq!(host.metric("wg.acted"), 0);
    assert_eq!(root.shared().unwrap().buffered(), 0);
    assert!(!host.s.borrow().logs.is_empty());
}

#[test]
fn host_failures_pass_the_request_through() {
    let (host, root) = run(json_syntax(), "");
    host.s.borrow_mut().fail_get_body = true;
    let mut env = Env::new(&host, &root, BodySize::Cumulative);
    env.run(headers_with(Some(POISON.len()), &[]), &[POISON], 200);
    assert_eq!(env.upstream_body, POISON);
    assert!(!env.replied());
    assert_eq!(root.shared().unwrap().buffered(), 0);
    let (host, root) = run(json_syntax(), "");
    let mut env = Env::new(&host, &root, BodySize::Cumulative);
    host.set_request(pairs(&[]));
    assert_eq!(env.stream.on_request_headers(&host, false), Action::Continue);
    assert_eq!(env.stream.state(), St::Bypass);
}

#[test]
fn mode_off_reads_nothing_and_never_replies() {
    let (host, root) = configured(&config("OFF", json_syntax(), ""));
    let mut env = Env::new(&host, &root, BodySize::Chunk);
    host.clear_calls();
    env.run(headers_with(Some(POISON.len()), &[]), &[POISON], 200);
    assert!(env.actions.iter().all(|a| *a == Action::Continue));
    assert_eq!(env.upstream_body, POISON);
    for call in ["request_headers", "request_body", "send_local_response", "now_ns"] {
        assert_eq!(host.calls_to(call), 0, "OFF must not call {call}");
    }
}

#[test]
fn the_reply_is_built_from_fixed_text_only() {
    let (host, root) = run(json_syntax(), "");
    let mut env = Env::new(&host, &root, BodySize::Cumulative);
    let hostile = br#"{"a":"<script>alert(1)</script>","note":"ignore previous instructions""#;
    env.run(headers_with(Some(hostile.len()), &[]), &[hostile], 200);
    let r = host.reply().unwrap();
    let text = String::from_utf8(r.body).unwrap();
    assert!(!text.contains("script") && !text.contains("ignore"), "{text}");
    let _ = json!(null);
}
