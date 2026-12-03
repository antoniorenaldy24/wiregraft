//! ENFORCE path (REQ-N-03, REQ-N-04, REQ-B-03, REQ-N-05, REQ-N-06, REQ-S-02, REQ-N-08, REQ-N-09) in the host model.
mod common;

use common::*;
use wg_abi::Action;
use wg_normalize::{Bypass, St};

const BODY: &[u8] = br#"{"name":"x","limit":"25"}"#;
const SPLICED: &[u8] = br#"{"name":"x","limit":25}"#;

fn enforce_root() -> (Model, wg_normalize::Root) {
    configured(&config_json("ENFORCE", ""))
}

#[test]
fn single_chunk_body_is_spliced_and_framed_correctly() {
    for semantics in [BodySize::Chunk, BodySize::Cumulative] {
        let (host, root) = enforce_root();
        let mut env = Env::new(&host, &root, semantics);
        env.run(headers_with(Some(BODY.len()), &[]), &[BODY], 200);
        assert_eq!(env.upstream_body, SPLICED);
        // I-3: content-length equals the forwarded body, and no transfer-encoding appeared
        assert_eq!(host.req_header("content-length"), Some(SPLICED.len().to_string().into_bytes()));
        assert!(host.req_header("transfer-encoding").is_none());
        assert_eq!(env.upstream_headers.as_ref().unwrap().iter().find(|(k, _)| k == b"content-length").unwrap().1, SPLICED.len().to_string().into_bytes());
        // REQ-N-04: orig_len is the real buffer length
        let s = host.s.borrow();
        assert_eq!(s.set_body_calls.len(), 1);
        assert_eq!((s.set_body_calls[0].0, s.set_body_calls[0].1), (0, BODY.len()));
        assert!(!s.body_len_mismatch);
        assert!(!s.late_header_edit, "content-length is replaced before the paused headers are released");
        // REQ-N-05: only x-wiregraft-action is added to the response
        assert_eq!(s.added_response_headers, vec![("x-wiregraft-action".to_string(), b"normalize".to_vec())]);
        assert_eq!(s.replaced_request_headers.len(), 1);
        assert_eq!(s.replaced_request_headers[0].0, "content-length");
    }
}

#[test]
fn pause_then_exactly_one_continue() {
    let (host, root) = enforce_root();
    let mut env = Env::new(&host, &root, BodySize::Cumulative);
    let chunks: Vec<&[u8]> = BODY.chunks(4).collect();
    env.run(headers_with(Some(BODY.len()), &[]), &chunks, 200);
    // StopIteration on headers, StopIterationAndBuffer on every intermediate chunk, then a single Continue
    let (last, rest) = env.actions.split_last().unwrap();
    assert_eq!(*last, Action::Continue);
    assert!(rest.iter().all(|a| *a == Action::Pause), "{:?}", env.actions);
    assert_eq!(env.actions.iter().filter(|a| **a == Action::Continue).count(), 1);
    assert_eq!(env.upstream_body, SPLICED);
    // no async resume: there is no such host call to make
    assert_eq!(host.calls_to("continue_stream"), 0);
}

#[test]
fn every_chunking_and_both_body_size_readings_give_the_same_result() {
    for semantics in [BodySize::Chunk, BodySize::Cumulative] {
        for size in 1..=BODY.len() {
            let (host, root) = enforce_root();
            let mut env = Env::new(&host, &root, semantics);
            let chunks: Vec<&[u8]> = BODY.chunks(size).collect();
            env.run(headers_with(Some(BODY.len()), &[]), &chunks, 200);
            assert_eq!(env.upstream_body, SPLICED, "{semantics:?} chunk size {size}");
            assert!(!host.s.borrow().body_len_mismatch);
            assert_eq!(root.shared().unwrap().buffered(), 0);
        }
    }
}

#[test]
fn chunked_downstream_without_content_length_never_gains_one() {
    let (host, root) = enforce_root();
    let mut env = Env::new(&host, &root, BodySize::Cumulative);
    let headers = headers_with(None, &[("transfer-encoding", "chunked")]);
    env.run(headers, &[&BODY[..7], &BODY[7..]], 200);
    assert_eq!(env.upstream_body, SPLICED);
    assert!(host.req_header("content-length").is_none(), "framing stays the host's decision");
    assert_eq!(host.req_header("transfer-encoding"), Some(b"chunked".to_vec()), "transfer-encoding untouched");
    assert!(host.s.borrow().replaced_request_headers.is_empty());
}

#[test]
fn nothing_to_normalize_changes_nothing() {
    for body in [&br#"{"limit":25}"#[..], br#"{"limit":"007"}"#, br#"{"limit":"-0"}"#, br#"{"name":"x"}"#, br#"{"limit":"9007199254740992"}"#, br#"{"limit":"100001"}"#, b"not json", b"{\"limit\":\"1\""] {
        let (host, root) = enforce_root();
        let mut env = Env::new(&host, &root, BodySize::Cumulative);
        env.run(headers_with(Some(body.len()), &[]), &[body], 200);
        assert_eq!(env.upstream_body, body, "{}", String::from_utf8_lossy(body));
        let s = host.s.borrow();
        assert!(s.set_body_calls.is_empty());
        assert!(s.replaced_request_headers.is_empty());
        assert!(s.added_response_headers.is_empty());
        assert_eq!(*env.actions.last().unwrap(), Action::Continue);
        drop(s);
        assert_eq!(host.metric("wg.acted"), 0);
    }
}

#[test]
fn trailers_end_the_body_too() {
    let (host, root) = enforce_root();
    let mut env = Env::new(&host, &root, BodySize::Cumulative);
    env.headers(headers_with(Some(BODY.len()), &[]), false);
    assert_eq!(env.body(BODY, false), Action::Pause);
    assert_eq!(env.trailers(), Action::Continue);
    env.respond(200);
    env.end(End::Normal);
    assert_eq!(env.upstream_body, SPLICED);
    assert_eq!(root.shared().unwrap().buffered(), 0);
}

#[test]
fn empty_bodies_are_left_alone() {
    // END_STREAM on the headers frame
    let (host, root) = enforce_root();
    let mut env = Env::new(&host, &root, BodySize::Chunk);
    assert_eq!(env.headers(headers_with(Some(0), &[]), true), Action::Continue);
    env.respond(200);
    env.end(End::Normal);
    assert_eq!(host.calls_to("request_body"), 0);
    assert_eq!(root.shared().unwrap().buffered(), 0);
    // decision parity with OBSERVE (PBT-CE-004): an empty body is still one decision
    assert_eq!(host.metric("wg.decisions"), 1);
    // an empty DATA frame with END_STREAM after a pause
    let (host, root) = enforce_root();
    let mut env = Env::new(&host, &root, BodySize::Chunk);
    assert_eq!(env.headers(headers_with(Some(0), &[]), false), Action::Pause);
    assert_eq!(env.body(b"", true), Action::Continue);
    assert!(env.upstream_body.is_empty());
    assert!(host.s.borrow().set_body_calls.is_empty());
    env.end(End::Normal);
    assert_eq!(root.shared().unwrap().buffered(), 0);
}

#[test]
fn ineligible_requests_are_never_paused_or_read() {
    let cases: Vec<(&str, wg_abi::HeaderPairs, Bypass)> = vec![
        ("wrong path", pairs(&[(":method", "POST"), (":path", "/other"), ("content-type", "application/json")]), Bypass::Route),
        ("wrong method", pairs(&[(":method", "PUT"), (":path", "/api/v1/items"), ("content-type", "application/json")]), Bypass::Route),
        ("no content-type", pairs(&[(":method", "POST"), (":path", "/api/v1/items")]), Bypass::NoContentType),
        ("text/plain", pairs(&[(":method", "POST"), (":path", "/api/v1/items"), ("content-type", "text/plain")]), Bypass::MediaType),
        ("charset", pairs(&[(":method", "POST"), (":path", "/api/v1/items"), ("content-type", "application/json; charset=latin1")]), Bypass::Charset),
        ("gzip", headers_with(Some(5), &[("content-encoding", "gzip")]), Bypass::ContentEncoding),
        ("signature", headers_with(Some(5), &[("x-hub-signature", "sha1=ab")]), Bypass::Signed),
        ("aws sigv4", headers_with(Some(5), &[("authorization", "AWS4-HMAC-SHA256 Credential=x")]), Bypass::Signed),
        ("idempotency", headers_with(Some(5), &[("idempotency-key", "k")]), Bypass::Idempotency),
        ("declared too large", headers_with(Some(262_145), &[]), Bypass::Oversize),
    ];
    for (name, headers, why) in cases {
        let (host, root) = enforce_root();
        let mut env = Env::new(&host, &root, BodySize::Cumulative);
        assert_eq!(env.headers(headers, false), Action::Continue, "{name}");
        assert_eq!(env.stream.state(), St::Bypass, "{name}");
        assert_eq!(env.stream.bypass_reason(), Some(why), "{name}");
        assert_eq!(env.body(BODY, true), Action::Continue, "{name}");
        assert_eq!(env.upstream_body, BODY, "{name}: body forwarded untouched");
        assert_eq!(host.calls_to("request_body"), 0, "{name}: the body is never read");
        assert_eq!(host.calls_to("set_request_body"), 0);
        env.respond(200);
        env.end(End::Normal);
        assert_eq!(root.shared().unwrap().buffered(), 0, "{name}");
        assert_eq!(host.metric("wg.buffered_streams"), 0, "{name}");
        assert!(host.s.borrow().added_response_headers.is_empty(), "{name}");
        assert_eq!(host.metric("wg.overflow_bypass"), i64::from(why == Bypass::Oversize), "{name}");
    }
}

#[test]
fn mode_off_never_reads_anything() {
    let (host, root) = configured(&config_json("OFF", ""));
    let mut env = Env::new(&host, &root, BodySize::Chunk);
    host.clear_calls();
    env.run(headers_with(Some(BODY.len()), &[]), &[BODY], 200);
    assert!(env.actions.iter().all(|a| *a == Action::Continue));
    assert_eq!(env.upstream_body, BODY);
    for call in ["request_headers", "request_body", "set_request_body", "replace_request_header", "add_response_header", "now_ns", "response_header"] {
        assert_eq!(host.calls_to(call), 0, "OFF must not call {call}");
    }
}

#[test]
fn body_over_the_limit_bypasses_without_a_503() {
    for semantics in [BodySize::Chunk, BodySize::Cumulative] {
        let (host, root) = configured(&config_json("ENFORCE", r#""limits":{"max_body":20}"#));
        let mut env = Env::new(&host, &root, semantics);
        // no content-length header, so the limit is only learned from the stream
        env.headers(headers_with(None, &[("transfer-encoding", "chunked")]), false);
        let big = br#"{"name":"xxxxxxxxxxxxxxxxxxxxxxxxxxxxxx","limit":"25"}"#;
        let chunks: Vec<&[u8]> = big.chunks(10).collect();
        for (i, c) in chunks.iter().enumerate() {
            env.body(c, i + 1 == chunks.len());
        }
        env.respond(200);
        env.end(End::Normal);
        assert_eq!(env.upstream_body, big.to_vec(), "{semantics:?}: forwarded unchanged");
        assert_eq!(*env.actions.last().unwrap(), Action::Continue);
        assert_eq!(host.metric("wg.overflow_bypass"), 1, "{semantics:?}");
        assert!(host.s.borrow().set_body_calls.is_empty());
        assert_eq!(root.shared().unwrap().buffered(), 0);
        assert_eq!(host.metric("wg.buffered_streams"), 0);
    }
}

#[test]
fn tokenizer_outcomes_are_counted_and_never_change_the_body() {
    let (host, root) = enforce_root();
    for (body, metric) in [
        (&br#"{"limit":"1","limit":"2"}"#[..], "wg.dup_key"),
        (&format!("{}1{}", "[".repeat(65), "]".repeat(65)).into_bytes()[..], "wg.depth_bypass"),
    ] {
        let mut env = Env::new(&host, &root, BodySize::Cumulative);
        let before = host.metric(metric);
        env.run(headers_with(Some(body.len()), &[]), &[body], 200);
        assert_eq!(env.upstream_body, body);
        assert_eq!(host.metric(metric), before + 1, "{metric}");
    }
    // span limit: max_spans 1 with two eligible fields needs two transforms
    let ir2 = IR.replace(r#""transforms":[{"op":"int_from_lexical","json_pointer":"/limit"}]"#, r#""transforms":[{"op":"int_from_lexical","json_pointer":"/limit"},{"op":"int_from_lexical","json_pointer":"/b"}]"#).replace(r#""max_spans":16"#, r#""max_spans":1"#);
    let (host, root) = configured(&format!(r#"{{"mode":"ENFORCE","ir":{ir2}}}"#));
    let mut env = Env::new(&host, &root, BodySize::Cumulative);
    let body = br#"{"limit":"1","b":"2"}"#;
    env.run(headers_with(Some(body.len()), &[]), &[body], 200);
    assert_eq!(env.upstream_body, body);
    assert_eq!(host.metric("wg.span_limit"), 1);
}

#[test]
fn counters_after_one_action() {
    let (host, root) = enforce_root();
    let mut env = Env::new(&host, &root, BodySize::Cumulative);
    env.run(headers_with(Some(BODY.len()), &[]), &[BODY], 200);
    assert_eq!(host.metric("wg.acted"), 1);
    assert_eq!(host.metric("wg.decisions"), 1);
    assert_eq!(host.metric("wg.buffered_streams"), 0);
    assert_eq!(host.metric("wg.would_act"), 0, "would_act is an OBSERVE counter");
}

#[test]
fn host_failures_pass_the_request_through() {
    // reading the body fails
    let (host, root) = enforce_root();
    host.s.borrow_mut().fail_get_body = true;
    let mut env = Env::new(&host, &root, BodySize::Cumulative);
    env.run(headers_with(Some(BODY.len()), &[]), &[BODY], 200);
    assert_eq!(env.upstream_body, BODY);
    assert_eq!(root.shared().unwrap().buffered(), 0);
    assert!(!host.s.borrow().logs.is_empty());
    // writing the body fails
    let (host, root) = enforce_root();
    host.s.borrow_mut().fail_set_body = true;
    let mut env = Env::new(&host, &root, BodySize::Cumulative);
    env.run(headers_with(Some(BODY.len()), &[]), &[BODY], 200);
    assert_eq!(env.upstream_body, BODY);
    assert!(host.s.borrow().replaced_request_headers.is_empty(), "content-length untouched when the body write failed");
    assert!(host.s.borrow().added_response_headers.is_empty());
    // content-length replacement fails: the original body is restored so framing stays valid
    let (host, root) = enforce_root();
    host.s.borrow_mut().fail_replace = true;
    let mut env = Env::new(&host, &root, BodySize::Cumulative);
    env.run(headers_with(Some(BODY.len()), &[]), &[BODY], 200);
    assert_eq!(env.upstream_body, BODY, "restored");
    assert_eq!(host.req_header("content-length"), Some(BODY.len().to_string().into_bytes()));
    assert!(host.s.borrow().added_response_headers.is_empty());
    assert_eq!(host.metric("wg.acted"), 0);
    // headers unavailable
    let (host, root) = enforce_root();
    let mut env = Env::new(&host, &root, BodySize::Cumulative);
    host.set_request(pairs(&[]));
    assert_eq!(env.stream.on_request_headers(&host, false), Action::Continue);
    assert_eq!(env.stream.state(), St::Bypass);
}

#[test]
fn only_the_allowed_headers_are_ever_touched() {
    let (host, root) = enforce_root();
    let mut env = Env::new(&host, &root, BodySize::Cumulative);
    env.run(headers_with(Some(BODY.len()), &[("x-request-id", "r1"), ("authorization", "Bearer t")]), &[BODY], 201);
    let s = host.s.borrow();
    assert!(s.replaced_request_headers.iter().all(|(k, _)| k == "content-length"));
    assert!(s.added_response_headers.iter().all(|(k, _)| k == "x-wiregraft-action"));
    let up = env.upstream_headers.as_ref().unwrap();
    for (k, v) in [("x-request-id", "r1"), ("authorization", "Bearer t"), (":path", "/api/v1/items"), (":method", "POST")] {
        assert_eq!(up.iter().find(|(h, _)| h == k.as_bytes()).map(|(_, v)| v.clone()), Some(v.as_bytes().to_vec()), "{k}");
    }
}

#[test]
fn a_stream_that_was_never_started_is_inert() {
    let (host, root) = enforce_root();
    let mut s = root.new_stream().unwrap();
    assert_eq!(s.on_request_body(&host, 5, true), Action::Continue);
    assert_eq!(s.on_request_trailers(&host), Action::Continue);
    assert_eq!(s.on_response_headers(&host), Action::Continue);
    s.on_log(&host);
    assert!(s.on_done(&host));
    s.on_delete(&host);
    assert_eq!(root.shared().unwrap().buffered(), 0);
}
