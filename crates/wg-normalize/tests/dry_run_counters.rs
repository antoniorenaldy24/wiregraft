//! The dry-run counters the controller's promotion rule reads (design §6.6; `wg-controller` `StatNames`):
//! `wg.requests_seen`, `wg.accepted_not_acted`, `wg.healthy_mt_*`, and the ENFORCE alert signal
//! `wg.acted_upstream_rejected`.
mod common;

use common::*;

const DRIFT: &[u8] = br#"{"name":"x","limit":"25"}"#;
const HEALTHY: &[u8] = br#"{"name":"x","limit":25}"#;

fn metrics(host: &Model) -> [i64; 6] {
    ["wg.requests_seen", "wg.decisions", "wg.undetermined", "wg.aborted", "wg.accepted_not_acted", "wg.healthy_mt_a"].map(|m| host.metric(m))
}

#[test]
fn every_classified_observe_stream_counts_once_in_requests_seen() {
    let (host, root) = configured(&config_json("OBSERVE", ""));
    // Accepted and not acted: healthy evidence for the only declared media type.
    Env::new(&host, &root, BodySize::Chunk).run(headers_with(Some(HEALTHY.len()), &[]), &[HEALTHY], 201);
    assert_eq!(metrics(&host), [1, 1, 0, 0, 1, 1]);
    // Would act: decided, but not healthy evidence.
    Env::new(&host, &root, BodySize::Chunk).run(headers_with(Some(DRIFT.len()), &[]), &[DRIFT], 400);
    assert_eq!(metrics(&host), [2, 2, 0, 0, 1, 1]);
    // Not acted but not Accepted: a status in F, a non-2xx, a 5xx.
    for status in [400, 404, 500] {
        Env::new(&host, &root, BodySize::Chunk).run(headers_with(Some(HEALTHY.len()), &[]), &[HEALTHY], status);
    }
    assert_eq!(metrics(&host), [5, 5, 0, 0, 1, 1]);
    // Undetermined: the response arrived before the request body ended.
    let mut env = Env::new(&host, &root, BodySize::Chunk);
    env.headers(headers_with(Some(HEALTHY.len()), &[]), false);
    env.respond(201);
    env.body(HEALTHY, true);
    env.end(End::Normal);
    assert_eq!(metrics(&host), [6, 5, 1, 0, 1, 1]);
    // Aborted: the stream ended without a response.
    let mut env = Env::new(&host, &root, BodySize::Chunk);
    env.headers(headers_with(Some(HEALTHY.len()), &[]), false);
    env.body(HEALTHY, true);
    env.end(End::DeleteOnly);
    assert_eq!(metrics(&host), [7, 5, 1, 1, 1, 1]);
    for unused in ["wg.healthy_mt_b", "wg.healthy_mt_c", "wg.healthy_mt_d", "wg.acted_upstream_rejected"] {
        assert_eq!(host.metric(unused), 0, "{unused}");
    }
}

#[test]
fn bypassed_and_enforce_streams_are_not_dry_run_evidence() {
    let (host, root) = configured(&config_json("OBSERVE", ""));
    let wrong_media = pairs(&[(":method", "POST"), (":path", "/api/v1/items"), ("content-type", "text/plain")]);
    Env::new(&host, &root, BodySize::Chunk).run(wrong_media, &[HEALTHY], 201);
    assert_eq!(metrics(&host), [0; 6]);
    let (host, root) = configured(&config_json("ENFORCE", ""));
    Env::new(&host, &root, BodySize::Chunk).run(headers_with(Some(HEALTHY.len()), &[]), &[HEALTHY], 201);
    assert_eq!(host.metric("wg.requests_seen"), 0);
    assert_eq!(host.metric("wg.accepted_not_acted"), 0);
}

#[test]
fn a_spliced_request_still_rejected_upstream_is_counted_once() {
    let (host, root) = configured(&config_json("ENFORCE", ""));
    Env::new(&host, &root, BodySize::Chunk).run(headers_with(Some(DRIFT.len()), &[]), &[DRIFT], 201);
    assert_eq!((host.metric("wg.acted"), host.metric("wg.acted_upstream_rejected")), (1, 0));
    let mut env = Env::new(&host, &root, BodySize::Chunk);
    env.headers(headers_with(Some(DRIFT.len()), &[]), false);
    env.body(DRIFT, true);
    env.respond(422);
    env.respond(422);
    env.end(End::Normal);
    assert_eq!((host.metric("wg.acted"), host.metric("wg.acted_upstream_rejected")), (2, 1));
    // A request that was not spliced is never counted, whatever the upstream says.
    Env::new(&host, &root, BodySize::Chunk).run(headers_with(Some(HEALTHY.len()), &[]), &[HEALTHY], 422);
    assert_eq!(host.metric("wg.acted_upstream_rejected"), 1);
}

#[test]
fn the_healthy_counter_follows_the_ir_media_type_order() {
    let ir = IR.replace(r#""media_types":["application/json"]"#, r#""media_types":["application/json","application/problem+json"]"#);
    assert_ne!(ir, IR, "the fixture IR declares one media type");
    let cfg = format!(r#"{{"mode":"OBSERVE","ir":{ir},"fields":[{{"pointer":"/limit","min":0,"max":100000}}]}}"#);
    let (host, root) = configured(&cfg);
    let second = pairs(&[(":method", "POST"), (":path", "/api/v1/items"), ("content-type", "application/problem+json"), ("content-length", "23")]);
    Env::new(&host, &root, BodySize::Chunk).run(second, &[HEALTHY], 200);
    assert_eq!((host.metric("wg.healthy_mt_a"), host.metric("wg.healthy_mt_b")), (0, 1));
}
