//! Framing between wg-api and wg-controller, and of the SSE response:
//! - RPC requests are capped at 64 KiB, responses at 1 MiB, and an over-long line never desynchronizes the
//!   stream (`rpc::read_line_capped`);
//! - `Op::Events` pages a large backlog instead of failing the response (`EventLog::page`);
//! - tap lines get their own 1 MiB cap (`tap::MAX_TAP_LINE`);
//! - the SSE head says `connection: close`, the only valid framing for a body without length or chunking.

use std::io::{BufReader, Cursor, Read, Write};

use proptest::prelude::*;
use serde_json::{json, Value};
use wg_controller::events::{Event, EventLog, EventType, MAX_EVENTS_PAGE_BYTES};
use wg_controller::http::{parse_response, write_response, SSE_HEAD};
use wg_controller::rpc::{
    encode, encode_request, read_line_capped, serve_stream, Line, Op, Rpc, RpcRequest, RpcResponse, StreamClient, MAX_RPC_BYTES, MAX_RPC_RESPONSE_BYTES, RPC_VERSION,
};
use wg_controller::types::{Identity, IdentityKind};

struct Duplex {
    input: Cursor<Vec<u8>>,
    output: Vec<u8>,
}

impl Read for Duplex {
    fn read(&mut self, b: &mut [u8]) -> std::io::Result<usize> {
        self.input.read(b)
    }
}

impl Write for Duplex {
    fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
        self.output.extend_from_slice(b);
        Ok(b.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

fn lines(input: &[u8], cap: usize, buf: usize) -> Vec<Line> {
    let mut r = BufReader::with_capacity(buf, input);
    let mut out = Vec::new();
    while let Some(l) = read_line_capped(&mut r, cap).expect("read") {
        out.push(l);
    }
    out
}

fn public() -> Identity {
    Identity::new(IdentityKind::Controller, "wg-api:public")
}

// ---------------------------------------------------------------------------------------------- lines

#[test]
fn an_over_long_line_is_dropped_whole_and_the_next_line_is_intact() {
    let mut input = vec![b'x'; 100];
    input.push(b'\n');
    input.extend_from_slice(b"next\ntail");
    for buf in [1, 7, 64, 8192] {
        assert_eq!(lines(&input, 10, buf), vec![Line::TooLong, Line::Data(b"next".to_vec()), Line::Data(b"tail".to_vec())], "buffer {buf}: a last line without newline still counts");
    }
    // Exactly at the cap is fine; one byte more is not.
    assert_eq!(lines(b"0123456789\n", 10, 4), vec![Line::Data(b"0123456789".to_vec())]);
    assert_eq!(lines(b"0123456789a\n", 10, 4), vec![Line::TooLong]);
    assert_eq!(lines(b"", 10, 4), Vec::<Line>::new());
    assert_eq!(lines(b"\n\n", 10, 4), vec![Line::Data(Vec::new()), Line::Data(Vec::new())]);
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(200))]

    /// Same lines as splitting on `\n`, with every line over the cap replaced by `TooLong`.
    #[test]
    fn matches_a_reference_splitter(parts in proptest::collection::vec(proptest::collection::vec(any::<u8>().prop_filter("no newline", |b| *b != b'\n'), 0..40), 1..8), cap in 0usize..30, buf in 1usize..16) {
        let input = parts.iter().map(|p| { let mut v = p.clone(); v.push(b'\n'); v }).collect::<Vec<_>>().concat();
        let want: Vec<Line> = parts.iter().map(|p| if p.len() > cap { Line::TooLong } else { Line::Data(p.clone()) }).collect();
        prop_assert_eq!(lines(&input, cap, buf), want);
    }
}

#[test]
fn a_tap_trace_with_a_full_size_body_fits_the_tap_cap() {
    // 256 KiB of body as base64 inside a trace: far over the 64 KiB RPC request cap, within the tap cap.
    let body = base64_len(262_144);
    let trace = format!(r#"{{"socket_buffered_trace":{{"events":[{{"read":{{"data":{{"as_bytes":"{}"}}}}}}]}}}}"#, "A".repeat(body));
    assert!(trace.len() > MAX_RPC_BYTES);
    let mut input = trace.clone().into_bytes();
    input.push(b'\n');
    input.extend_from_slice(b"{}\n");
    assert_eq!(lines(&input, wg_controller::tap::MAX_TAP_LINE, 8192), vec![Line::Data(trace.into_bytes()), Line::Data(b"{}".to_vec())]);
    assert_eq!(lines(&input, MAX_RPC_BYTES, 8192)[0], Line::TooLong, "the old 64 KiB cap would have cut it");
}

fn base64_len(n: usize) -> usize {
    n.div_ceil(3) * 4
}

// ---------------------------------------------------------------------------------------------- RPC

#[test]
fn a_large_response_is_sent_whole_and_an_over_long_request_gets_413_without_desync() {
    let req = RpcRequest { v: RPC_VERSION, caller: public(), op: Op::ListGrafts };
    let mut input = encode_request(&req).expect("encode");
    let mut big = vec![b'{'; MAX_RPC_BYTES + 10];
    big.push(b'\n');
    input.extend_from_slice(&big);
    input.extend_from_slice(&encode_request(&req).expect("encode"));
    let mut d = Duplex { input: Cursor::new(input), output: Vec::new() };
    // 600 KiB of body: above the old 64 KiB response cap, below the new 1 MiB one.
    let payload = "e".repeat(600 * 1024);
    serve_stream(&mut d, &mut |_| RpcResponse::ok(json!({"blob": payload}))).expect("serve");
    let out: Vec<RpcResponse> = d.output.split(|b| *b == b'\n').filter(|l| !l.is_empty()).map(|l| serde_json::from_slice(l).expect("response")).collect();
    assert_eq!(out.iter().map(|r| r.status).collect::<Vec<_>>(), vec![200, 413, 200]);
    assert_eq!(out[0].body["blob"].as_str().map(str::len), Some(600 * 1024));
}

#[test]
fn a_response_over_the_cap_is_a_clear_500_not_a_broken_line() {
    let req = RpcRequest { v: RPC_VERSION, caller: public(), op: Op::ListGrafts };
    let mut d = Duplex { input: Cursor::new(encode_request(&req).expect("encode")), output: Vec::new() };
    let payload = "e".repeat(MAX_RPC_RESPONSE_BYTES);
    serve_stream(&mut d, &mut |_| RpcResponse::ok(json!({"blob": payload}))).expect("serve");
    let r: RpcResponse = serde_json::from_slice(d.output.strip_suffix(b"\n").expect("one line")).expect("json");
    assert_eq!((r.status, r.code.as_deref()), (500, Some("RESPONSE_TOO_LARGE")));
}

#[test]
fn the_client_reads_responses_up_to_1_mib() {
    let ok = RpcResponse::ok(json!({"blob": "e".repeat(700 * 1024)}));
    let line = encode(&ok).expect("encode");
    let mut client = StreamClient { connect: move || Ok::<_, std::io::Error>(Duplex { input: Cursor::new(line.clone()), output: Vec::new() }) };
    let r = client.call(RpcRequest { v: RPC_VERSION, caller: public(), op: Op::ListGrafts });
    assert_eq!(r.status, 200);
    assert_eq!(r.body["blob"].as_str().map(str::len), Some(700 * 1024));

    let mut huge = vec![b'x'; MAX_RPC_RESPONSE_BYTES + 1];
    huge.push(b'\n');
    let mut client = StreamClient { connect: move || Ok::<_, std::io::Error>(Duplex { input: Cursor::new(huge.clone()), output: Vec::new() }) };
    let r = client.call(RpcRequest { v: RPC_VERSION, caller: public(), op: Op::ListGrafts });
    assert_eq!((r.status, r.code.as_deref()), (503, Some("CONTROLLER_UNAVAILABLE")));
    assert!(r.body["detail"].as_str().unwrap_or("").contains("response over"), "{}", r.body);
}

// ---------------------------------------------------------------------------------------------- events

fn backlog(n: u64, detail_bytes: usize) -> EventLog {
    let mut log = EventLog::default();
    for i in 0..n {
        log.push(1_796_256_000_000 + i, Event::new(EventType::ObserveTick).detail(json!({"pad": "p".repeat(detail_bytes)})));
    }
    log
}

#[test]
fn a_backlog_larger_than_one_response_is_paged_and_fully_delivered() {
    let log = backlog(3_000, 1_000);
    let mut after = None;
    let mut seen = Vec::new();
    let mut pages = 0;
    loop {
        let page = log.page(after, None, MAX_EVENTS_PAGE_BYTES);
        if page.is_empty() {
            break;
        }
        pages += 1;
        // Each page fits the RPC response with its envelope.
        let resp = RpcResponse::ok(Value::Array(page.clone()));
        assert!(encode(&resp).is_ok(), "page {pages} does not fit");
        assert!(serde_json::to_vec(&Value::Array(page.clone())).expect("json").len() <= MAX_EVENTS_PAGE_BYTES);
        seen.extend(page.iter().filter_map(|e| e["seq"].as_u64()));
        after = seen.last().copied();
    }
    assert!(pages >= 3, "{pages} pages for ~3 MB of events");
    assert_eq!(seen, (0..3_000).collect::<Vec<u64>>(), "every event once, in order");
}

#[test]
fn an_oversized_event_is_truncated_so_the_stream_moves_on() {
    let log = backlog(2, wg_controller::events::MAX_EVENT_BYTES);
    let page = log.page(None, None, 4096);
    assert_eq!(page.iter().map(|e| e["seq"].as_u64()).collect::<Vec<_>>(), vec![Some(0), Some(1)]);
    assert!(page.iter().all(|e| e["detail"] == json!({"truncated": true})));
    // A page always carries at least one event, even when that event alone is over the budget.
    assert_eq!(log.page(None, None, 10).len(), 1);
    assert_eq!(log.page(Some(1), None, 10).len(), 0);
}

// ---------------------------------------------------------------------------------------------- SSE

#[test]
fn the_sse_head_closes_the_connection_to_end_the_body() {
    assert!(SSE_HEAD.contains("\r\nconnection: close\r\n") && !SSE_HEAD.contains("keep-alive"));
    let resp = wg_controller::api::HttpResponse { status: 200, content_type: "text/event-stream", body: b"id: 1\nevent: incident\ndata: {}\n\n".to_vec(), sse: Some((Some(1), None)) };
    let mut out = Vec::new();
    write_response(&mut out, &resp).expect("write");
    let parsed = parse_response(&out).expect("parse");
    assert_eq!(parsed.status, 200);
    assert_eq!(parsed.header("connection"), Some("close"));
    assert!(parsed.header("content-length").is_none() && parsed.header("transfer-encoding").is_none());
    assert_eq!(parsed.header("content-type"), Some("text/event-stream"));
    // Without a length or chunking, the body is everything until the close.
    assert_eq!(parsed.body, resp.body);
}
