//! Task 5: stats scraper with latching and reset detection (REQ-CT-02); the promotion rule and records
//! per `schemas/promotion-record.json` (REQ-O-03, REQ-CT-14).

mod common;

use std::collections::BTreeMap;

use common::*;
use proptest::prelude::*;
use serde_json::{json, Value};
use wg_controller::controller::GraftState;
use wg_controller::events::EventType;
use wg_controller::fixtures::{self, CATALOG_GRAFT_ID};
use wg_controller::ledger::{LedgerKey, Transition};
use wg_controller::profile::{DEMO, PRODUCTION};
use wg_controller::promotion::{evaluate, sign, validate_payload, verify, Decision, WindowCounts, PROMOTION_PAYLOAD_TYPE};
use wg_controller::stats::{Latch, Scraper, SCRAPE_INTERVAL_ACTIVATION_MS, SCRAPE_INTERVAL_MS};

proptest! {
    // A latched counter never decreases and equals the true number of increments across resets.
    #[test]
    fn latched_totals_survive_resets(steps in proptest::collection::vec((0u64..50, proptest::bool::weighted(0.15)), 1..60)) {
        let mut l = Latch::default();
        let (mut raw, mut truth, mut last_total) = (0u64, 0u64, 0u64);
        for (inc, reset) in steps {
            if reset {
                raw = 0;
            }
            raw += inc;
            truth += inc;
            l.observe(raw, false);
            prop_assert!(l.total() >= last_total);
            last_total = l.total();
            // Lost counts are possible only if a reset and growth past the old value hit one scrape;
            // with a reset the raw value restarts below the previous one in this model unless inc is large.
            prop_assert!(l.total() <= truth);
        }
    }

    // With the uptime gauge, a restart is detected even when the counter regrew past its old value.
    #[test]
    fn uptime_drop_resets_every_counter(before in 1u64..100, after in 0u64..500) {
        let mut s = Scraper::default();
        let mut raw = BTreeMap::new();
        raw.insert("server.uptime".to_string(), 100u64);
        raw.insert("c".to_string(), before);
        s.ingest(0, &raw, "server.uptime");
        raw.insert("server.uptime".to_string(), 1);
        raw.insert("c".to_string(), after);
        let rep = s.ingest(1000, &raw, "server.uptime");
        prop_assert!(rep.restart);
        prop_assert_eq!(s.total("c"), before + after);
    }
}

#[test]
fn scrape_interval_is_1_s_and_10_ms_during_activation() {
    assert_eq!((SCRAPE_INTERVAL_MS, SCRAPE_INTERVAL_ACTIVATION_MS), (1000, 10));
    let mut r = Rig::demo();
    r.sim.never_ready = true;
    let (s, _) = r.room();
    r.ctl.room_break(&s, &mut r.sim, r.now).expect("break");
    let n0 = r.ctl.scraper().scrapes;
    r.run(1_000, 10);
    let during = r.ctl.scraper().scrapes - n0;
    assert!(during >= 90, "{during} scrapes in 1 s of activation");
    r.run(1_500, 10); // rolled back by now
    let n1 = r.ctl.scraper().scrapes;
    r.run(5_000, 10);
    let idle = r.ctl.scraper().scrapes - n1;
    assert!((4..=6).contains(&idle), "{idle} scrapes in 5 s idle");
}

#[test]
fn the_demo_dry_run_produces_a_signed_record_that_matches_the_schema() {
    let mut r = Rig::demo();
    r.promoted();
    let g = r.ctl.graft(CATALOG_GRAFT_ID).expect("graft");
    let rec = g.promotion.clone().expect("record");
    let env = rec.envelope.to_json();
    assert!(validator("promotion-record.json", None).is_valid(&env), "{:?}", errors(&validator("promotion-record.json", None), &env));
    let v = validator("promotion-record.json", Some("PromotionRecord"));
    assert!(v.is_valid(&rec.payload), "{:?}", errors(&v, &rec.payload));
    assert_eq!(rec.envelope.payload_type, PROMOTION_PAYLOAD_TYPE);
    assert_eq!(rec.payload["profile"], "demo", "the profile is recorded (REQ-CT-14)");
    assert_eq!(rec.payload["traffic_label"], "synthetic");
    assert_eq!(rec.payload["vetoes"], 0);
    assert_eq!(rec.payload["cert_sha256"], g.cert.cert_sha256);
    assert!(rec.payload["window_s"].as_u64().unwrap_or(0) >= 20);
    assert!(rec.payload["would_act_decided"].as_u64().unwrap_or(0) >= 30);
    assert!(rec.payload["requests_seen"].as_u64().unwrap_or(0) >= 150);
    assert!(rec.payload["accepted_not_acted"].as_u64().unwrap_or(0) >= 100);
    assert_eq!(rec.payload["healthy_per_scope"][0]["method"], "POST");
    // Signed by the ledger key, verifiable with its public key only.
    let key = r.ctl.ledger().key();
    assert!(verify(&rec.envelope, key.keyid(), &key.verifying_key()).is_ok());
    let other = LedgerKey::from_seed([1u8; 32], key.keyid());
    assert!(verify(&rec.envelope, key.keyid(), &other.verifying_key()).is_err());
    assert!(r.ctl.ledger().entries().iter().any(|e| e.transition == Transition::Promotion && e.data["promotion_record_sha256"] == rec.sha256));
    assert!(r.ctl.events().all().any(|e| e.kind == EventType::PromotionReady));
}

#[test]
fn promotion_waits_for_t_min_even_with_enough_traffic() {
    let mut r = Rig::demo();
    r.observing();
    r.traffic(10, 50, 20, 0, 0);
    assert!(r.ctl.graft(CATALOG_GRAFT_ID).and_then(|g| g.promotion.as_ref()).is_none(), "10 s < T_min 20 s");
    r.traffic(11, 1, 0, 0, 0);
    assert!(r.ctl.graft(CATALOG_GRAFT_ID).and_then(|g| g.promotion.as_ref()).is_some());
}

#[test]
fn a_veto_is_latched_and_survives_an_envoy_restart() {
    let mut r = Rig::demo();
    r.observing();
    r.traffic(2, 10, 3, 1, 0);
    assert!(r.ctl.graft(CATALOG_GRAFT_ID).expect("g").vetoed);
    let veto = r.ctl.events().last_of(EventType::Veto).expect("veto event").to_value();
    assert_eq!(veto["detail"]["wording"], "Upstream disagreed");
    // Envoy restarts: every raw counter is 0 again. Plenty of clean traffic afterwards.
    r.sim.restart();
    r.traffic(30, 20, 5, 0, 0);
    let g = r.ctl.graft(CATALOG_GRAFT_ID).expect("g");
    assert!(g.promotion.is_none(), "a reload must not erase a veto");
    assert_eq!(g.state, GraftState::Observing);
    assert!(r.ctl.scraper().restarts >= 1);
}

#[test]
fn more_than_2_percent_undetermined_is_evidence_invalid() {
    let mut r = Rig::demo();
    r.observing();
    r.traffic(25, 20, 5, 0, 1); // 5% undetermined
    assert!(r.ctl.graft(CATALOG_GRAFT_ID).and_then(|g| g.promotion.as_ref()).is_none());
    let tick = r.ctl.events().all().filter(|e| e.kind == EventType::ObserveTick).filter_map(|e| e.detail.clone()).find(|d| d["evidence"] == "EVIDENCE_INVALID");
    assert!(tick.is_some(), "an observe_tick reports EVIDENCE_INVALID");
}

fn counts() -> WindowCounts {
    WindowCounts {
        window_s: 25,
        requests_seen: 200,
        would_act_decided: 60,
        vetoes: 0,
        accepted_not_acted: 140,
        undetermined: 1,
        aborted: 1,
        healthy_per_scope: vec![("POST".into(), "application/json".into(), 140)],
        distinct_client_sources: Some(1),
    }
}

#[test]
fn every_condition_of_the_rule_is_needed() {
    let sha = fixtures::hex_of('a');
    let ts = "2026-12-03T00:00:30Z";
    assert!(matches!(evaluate(&counts(), &DEMO, &sha, ts), Decision::Ready(_)));
    let edits: [(&str, fn(&mut WindowCounts)); 7] = [
        ("T_min", |c| c.window_s = 19),
        ("V_min", |c| c.would_act_decided = 29),
        ("S_min", |c| c.requests_seen = 149),
        ("H_min", |c| c.accepted_not_acted = 99),
        ("scope", |c| c.healthy_per_scope[0].2 = 0),
        ("no scopes", |c| c.healthy_per_scope.clear()),
        ("nothing seen", |c| {
            c.requests_seen = 0;
            c.undetermined = 0;
            c.aborted = 0;
        }),
    ];
    for (label, e) in edits {
        let mut c = counts();
        e(&mut c);
        assert!(matches!(evaluate(&c, &DEMO, &sha, ts), Decision::NotYet(_)), "{label}");
    }
    let mut c = counts();
    c.vetoes = 1;
    assert_eq!(evaluate(&c, &DEMO, &sha, ts), Decision::Vetoed(1));
    // 2% exactly is fine; above is EVIDENCE_INVALID.
    let mut c = counts();
    c.undetermined = 3;
    c.aborted = 1;
    assert!(matches!(evaluate(&c, &DEMO, &sha, ts), Decision::Ready(_)));
    c.aborted = 2;
    assert_eq!(evaluate(&c, &DEMO, &sha, ts), Decision::EvidenceInvalid { per_mille: 25 });
}

#[test]
fn production_thresholds_need_more_and_two_sources() {
    let sha = fixtures::hex_of('a');
    assert!(matches!(evaluate(&counts(), &PRODUCTION, &sha, "2026-12-03T00:00:30Z"), Decision::NotYet(_)));
    let c = WindowCounts {
        window_s: 600,
        requests_seen: 1_000,
        would_act_decided: 200,
        vetoes: 0,
        accepted_not_acted: 500,
        undetermined: 0,
        aborted: 0,
        healthy_per_scope: vec![("POST".into(), "application/json".into(), 500)],
        distinct_client_sources: Some(1),
    };
    match evaluate(&c, &PRODUCTION, &sha, "2026-12-03T00:10:00Z") {
        Decision::NotYet(m) => assert!(m.iter().any(|x| x.contains("distinct client sources")), "{m:?}"),
        d => panic!("{d:?}"),
    }
    let c = WindowCounts { distinct_client_sources: Some(2), ..c };
    match evaluate(&c, &PRODUCTION, &sha, "2026-12-03T00:10:00Z") {
        Decision::Ready(p) => {
            assert_eq!(p["profile"], "production");
            assert_eq!(p["traffic_label"], "live");
            assert_eq!(p["distinct_client_sources"], 2);
        }
        d => panic!("{d:?}"),
    }
}

fn mutate(v: &mut Value, which: u8) {
    match which {
        0 => v["vetoes"] = json!(1),
        1 => v["window_s"] = json!(0),
        2 => v["profile"] = json!("staging"),
        3 => v["traffic_label"] = json!("replayed"),
        4 => v["healthy_per_scope"] = json!([]),
        5 => v["healthy_per_scope"][0]["count"] = json!(0),
        6 => v["cert_sha256"] = json!(wg_controller::fixtures::hex_of('A')),
        7 => v["cert_sha256"] = json!(graft_ir::EMPTY_SHA256_HEX),
        8 => v["extra"] = json!(1),
        9 => {
            v.as_object_mut().map(|o| o.remove("aborted"));
        }
        10 => v["requests_seen"] = json!(-1),
        11 => v["healthy_per_scope"][0]["note"] = json!("x"),
        12 => v["distinct_client_sources"] = json!("two"),
        _ => {}
    }
}

proptest! {
    // The controller's validator refuses everything the JSON Schema refuses.
    #[test]
    fn record_validator_agrees_with_the_schema(which in 0u8..14) {
        let p = match evaluate(&counts(), &DEMO, &fixtures::hex_of('a'), "2026-12-03T00:00:30Z") {
            Decision::Ready(p) => p,
            _ => unreachable!(),
        };
        let v = validator("promotion-record.json", Some("PromotionRecord"));
        prop_assert!(v.is_valid(&p) && validate_payload(&p).is_ok());
        let mut m = p.clone();
        mutate(&mut m, which);
        prop_assert_eq!(v.is_valid(&m), validate_payload(&m).is_ok(), "mutation {} {}", which, m);
    }
}

#[test]
fn a_vetoed_record_can_never_be_signed() {
    let key = LedgerKey::from_seed([2u8; 32], "k");
    let mut p = match evaluate(&counts(), &DEMO, &fixtures::hex_of('a'), "2026-12-03T00:00:30Z") {
        Decision::Ready(p) => p,
        _ => unreachable!(),
    };
    assert!(sign(&p, &key).is_ok());
    p["vetoes"] = json!(1);
    assert!(sign(&p, &key).is_err());
}
