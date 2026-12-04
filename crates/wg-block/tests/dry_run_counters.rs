//! The dry-run counters the controller's promotion rule reads (design §6.6; `wg-controller` `StatNames`):
//! the same set as wg-normalize. `wg.acted_upstream_rejected` stays 0: a Block action is a local reply.
mod common;

use common::*;

const GOOD: &[u8] = br#"{"name":"x","limit":25}"#;
const POISON: &[u8] = br#"{"name":"x","limit":"#;

fn metrics(host: &Model) -> [i64; 6] {
    ["wg.requests_seen", "wg.decisions", "wg.undetermined", "wg.aborted", "wg.accepted_not_acted", "wg.healthy_mt_a"].map(|m| host.metric(m))
}

#[test]
fn every_classified_observe_stream_counts_once_in_requests_seen() {
    let (host, root) = configured(&config("OBSERVE", json_syntax(), ""));
    Env::new(&host, &root, BodySize::Chunk).run(headers_with(Some(GOOD.len()), &[]), &[GOOD], 201);
    assert_eq!(metrics(&host), [1, 1, 0, 0, 1, 1], "accepted and not acted");
    Env::new(&host, &root, BodySize::Chunk).run(headers_with(Some(POISON.len()), &[]), &[POISON], 400);
    assert_eq!(metrics(&host), [2, 2, 0, 0, 1, 1], "would act");
    for status in [400, 404, 503] {
        Env::new(&host, &root, BodySize::Chunk).run(headers_with(Some(GOOD.len()), &[]), &[GOOD], status);
    }
    assert_eq!(metrics(&host), [5, 5, 0, 0, 1, 1], "not Accepted");
    let mut env = Env::new(&host, &root, BodySize::Chunk);
    env.headers(headers_with(Some(GOOD.len()), &[]), false);
    env.respond(201);
    env.body(GOOD, true);
    env.end(End::Normal);
    assert_eq!(metrics(&host), [6, 5, 1, 0, 1, 1], "undetermined");
    for unused in ["wg.healthy_mt_b", "wg.healthy_mt_c", "wg.healthy_mt_d", "wg.acted_upstream_rejected"] {
        assert_eq!(host.metric(unused), 0, "{unused}");
    }
}

#[test]
fn enforce_streams_are_not_dry_run_evidence_and_replies_never_count_as_upstream_rejections() {
    let (host, root) = configured(&config("ENFORCE", json_syntax(), ""));
    Env::new(&host, &root, BodySize::Chunk).run(headers_with(Some(GOOD.len()), &[]), &[GOOD], 201);
    let mut env = Env::new(&host, &root, BodySize::Chunk);
    env.headers(headers_with(Some(POISON.len()), &[]), false);
    env.body(POISON, true);
    assert!(env.replied());
    assert_eq!(host.metric("wg.acted"), 1);
    assert_eq!((host.metric("wg.requests_seen"), host.metric("wg.accepted_not_acted"), host.metric("wg.acted_upstream_rejected")), (0, 0, 0));
}

#[test]
fn every_metric_is_defined_once_with_flat_names() {
    let host = Model::with_config(&config("OBSERVE", json_syntax(), ""));
    let mut root = wg_block::Root::new();
    assert!(root.on_configure(&host));
    assert!(root.on_configure(&host));
    for (name, kind) in wg_block::metrics::ALL {
        let n = host.s.borrow().metrics.iter().filter(|(m, k, _)| m == name && *k == kind).count();
        assert_eq!(n, 1, "{name}");
        assert!(name.starts_with("wg.") && name[3..].chars().all(|c| c.is_ascii_lowercase() || c == '_'), "{name}");
    }
    // Parity with wg-normalize is checked in crates/wg-controller/tests/plugin_contract.rs, which sees both crates.
}
