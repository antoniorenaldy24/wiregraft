//! Configuration, tier re-derivation, trigger table, reply format, eligibility and evaluation units.
mod common;

use common::*;
use serde_json::{json, Value};
use wg_block::eval::{fires, nul_at_pointer, DepthScan, Evidence};
use wg_block::meta::{analyze, Bypass};
use wg_block::{reply, ConfigError, Mode, ModuleConfig, Trigger};

fn parse(json: &str) -> Result<ModuleConfig, ConfigError> {
    ModuleConfig::parse(json.as_bytes())
}

fn enforce(trigger: Value) -> ModuleConfig {
    parse(&config("ENFORCE", trigger, "")).unwrap()
}

// ---------------------------------------------------------------- configuration and the tier

#[test]
fn every_trigger_maps_to_its_table_row() {
    let cases: Vec<(Value, Trigger, u16)> = vec![
        (invalid_utf8(), Trigger::InvalidUtf8, 400),
        (json_syntax(), Trigger::JsonSyntaxError, 400),
        (nul_at("/name"), Trigger::StringContainsNul("/name".into()), 400),
        (depth_over(10), Trigger::JsonDepthExceeds(10), 400),
        (body_over(1000), Trigger::BodyExceeds(1000), 413),
        (encoding(), Trigger::UnsupportedContentEncoding, 415),
    ];
    for (json, want, status) in cases {
        let c = enforce(json.clone());
        assert_eq!(c.trigger.as_ref(), Some(&want), "{json}");
        assert_eq!(want.status(), status);
        assert_ne!(want.status(), 422, "WireGraft never emits 422");
        // the status agrees with graft-ir's Block table
        let kind_status = graft_ir::BLOCK_TABLE.iter().find(|e| e.kind.to_string() == json["kind"].as_str().unwrap()).unwrap().status;
        assert_eq!(kind_status, status, "{json}");
    }
}

#[test]
fn the_ir_defines_route_and_media_types() {
    let c = enforce(json_syntax());
    assert_eq!((c.mode, c.method.as_str(), c.path.as_str()), (Mode::Enforce, "POST", "/api/v1/items"));
    assert_eq!(c.media_types, ["application/json"]);
    assert!(c.requires_body && !c.reject_503_on_overflow);
    assert_eq!((c.limits.max_body, c.limits.max_buffered_streams, c.limits.max_per_source), (262_144, 256, 16));
}

#[test]
fn a2_needs_an_amendment_signed_by_a_configured_approver() {
    // no approvers configured: tier() refuses
    let ir = ir_value(depth_over(10), "PASSTHROUGH");
    let no_approvers = format!(r#"{{"mode":"ENFORCE","ir":{ir}}}"#);
    assert_eq!(parse(&no_approvers).unwrap_err(), ConfigError::TierRefused(graft_ir::Tier::Refuse));
    // a different key under the same name
    let other = signing_key_hex([9u8; 32]);
    let wrong = format!(r#"{{"mode":"ENFORCE","ir":{ir},"approvers":{{"{APPROVER}":"{other}"}}}}"#);
    assert!(matches!(parse(&wrong), Err(ConfigError::TierRefused(_))));
    // right key under the wrong name
    let renamed = format!(r#"{{"mode":"ENFORCE","ir":{ir},"approvers":{{"someone-else":"{}"}}}}"#, approver_hex());
    assert!(matches!(parse(&renamed), Err(ConfigError::TierRefused(_))));
    // tampered amendment text
    let mut tampered = ir.clone();
    tampered["schema_amendment"]["rule"] = json!("something else");
    let cfg = format!(r#"{{"mode":"ENFORCE","ir":{tampered},"approvers":{{"{APPROVER}":"{}"}}}}"#, approver_hex());
    assert!(matches!(parse(&cfg), Err(ConfigError::TierRefused(_))));
    // the real thing
    assert!(parse(&config("ENFORCE", depth_over(10), "")).is_ok());
    // A1 needs no approvers at all
    assert!(parse(&format!(r#"{{"mode":"ENFORCE","ir":{}}}"#, ir_value(json_syntax(), "PASSTHROUGH"))).is_ok());
}

fn signing_key_hex(seed: [u8; 32]) -> String {
    ed25519_dalek::SigningKey::from_bytes(&seed).verifying_key().as_bytes().iter().map(|b| format!("{b:02x}")).collect()
}

#[test]
fn bad_approver_keys_are_rejected() {
    let ir = ir_value(depth_over(10), "PASSTHROUGH");
    for key in ["", "zz", &"a".repeat(63), &"g".repeat(64), &"a".repeat(65)] {
        let cfg = format!(r#"{{"mode":"ENFORCE","ir":{ir},"approvers":{{"{APPROVER}":"{key}"}}}}"#);
        assert!(matches!(parse(&cfg), Err(ConfigError::Field(_))), "{key:?}");
    }
    let cfg = format!(r#"{{"mode":"ENFORCE","ir":{ir},"approvers":["x"]}}"#);
    assert!(matches!(parse(&cfg), Err(ConfigError::Field("approvers"))));
}

#[test]
fn a_normalize_ir_is_not_a_block_graft() {
    let normalize = r#"{"ir_version":"wiregraft.ir.v2","graft_id":"graft-20261202-001","route_scope":{"method":"POST","path":"/api/v1/items"},"openapi_spec_sha256":"abb56b9d2e07a3d910fbf8fac7ab427ad0c64914a9e4914c2fe5518a46dd9f1e","media_types":["application/json"],"action":"NORMALIZE","transforms":[{"op":"int_from_lexical","json_pointer":"/limit"}],"policy":{"overflow":"PASSTHROUGH","content_encoding":"PASSTHROUGH","signed_requests":"PASSTHROUGH","max_spans":16,"ttl_seconds":86400}}"#;
    assert_eq!(parse(&format!(r#"{{"mode":"ENFORCE","ir":{normalize}}}"#)).unwrap_err(), ConfigError::NotBlock);
    let broken = ir_value(json_syntax(), "PASSTHROUGH").to_string().replace("wiregraft.ir.v2", "wiregraft.ir.v1");
    assert!(matches!(parse(&format!(r#"{{"mode":"ENFORCE","ir":{broken}}}"#)), Err(ConfigError::Ir(_))));
}

#[test]
fn modes_limits_and_options() {
    for (name, mode) in [("OFF", Mode::Off), ("OBSERVE", Mode::Observe), ("ENFORCE", Mode::Enforce)] {
        assert_eq!(parse(&config(name, json_syntax(), "")).unwrap().mode, mode);
    }
    assert!(matches!(parse(r#"{"mode":"enforce"}"#), Err(ConfigError::Field("mode"))));
    assert!(parse(r#"{"mode":"OFF"}"#).is_ok());
    assert!(matches!(parse(r#"{"mode":"ENFORCE"}"#), Err(ConfigError::Field("ir"))));
    assert!(matches!(parse("nope"), Err(ConfigError::Json(_))));
    let c = parse(&config("OBSERVE", json_syntax(), r#""requires_body":false,"expires_at_ns":9,"limits":{"max_body":100,"max_buffered_streams":2,"max_per_source":1},"failure_statuses":[503]"#)).unwrap();
    assert!(!c.requires_body);
    assert_eq!((c.expires_at_ns, c.limits.max_body, c.limits.max_buffered_streams, c.limits.max_per_source), (Some(9), 100, 2, 1));
    assert_eq!(c.failure_statuses, [503]);
    // REJECT_503 comes from the certified IR
    let c = parse(&config_with_overflow("ENFORCE", json_syntax(), "REJECT_503", "")).unwrap();
    assert!(c.reject_503_on_overflow);
    // a body_exceeds limit above max_body could never be observed
    assert!(matches!(parse(&config("ENFORCE", body_over(5000), r#""limits":{"max_body":1000}"#)), Err(ConfigError::Trigger(_))));
    assert!(parse(&config("ENFORCE", body_over(1000), r#""limits":{"max_body":1000}"#)).is_ok());
}

// ---------------------------------------------------------------- the local reply (REQ-A-03)

#[test]
fn replies_are_problem_json_with_the_action_header_and_never_422() {
    let triggers = [
        Trigger::InvalidUtf8,
        Trigger::JsonSyntaxError,
        Trigger::StringContainsNul("/a".into()),
        Trigger::JsonDepthExceeds(3),
        Trigger::BodyExceeds(10),
        Trigger::UnsupportedContentEncoding,
    ];
    for t in triggers {
        let r = reply::for_trigger(&t);
        assert_eq!(r.status, t.status());
        assert_ne!(r.status, 422);
        assert!(r.headers.contains(&("content-type", "application/problem+json")), "{t:?}");
        assert!(r.headers.contains(&("x-wiregraft-action", "block")), "{t:?}");
        let body: Value = serde_json::from_slice(&r.body).unwrap();
        assert_eq!(body["status"], r.status, "problem+json status equals the HTTP status");
        assert_eq!(body["type"], "about:blank");
        assert!(body["title"].is_string() && body["detail"].is_string());
        assert_eq!(r.details, format!("wg_block_{}", t.detail()));
    }
    let o = reply::overflow_503();
    assert_eq!(o.status, 503);
    assert_eq!(serde_json::from_slice::<Value>(&o.body).unwrap()["status"], 503);
    assert!(o.headers.contains(&("x-wiregraft-action", "block")));
}

#[test]
fn a2_amendment_makes_the_trigger_contract_tightening() {
    for (t, a2) in [(Trigger::InvalidUtf8, false), (Trigger::JsonSyntaxError, false), (Trigger::BodyExceeds(1), true), (Trigger::UnsupportedContentEncoding, true), (Trigger::JsonDepthExceeds(1), true), (Trigger::StringContainsNul("/a".into()), true)] {
        assert_eq!(t.is_a2(), a2, "{t:?}");
    }
}

// ---------------------------------------------------------------- evaluation

fn ev<'a>(syntax: Result<(), tokenizer::SyntaxClass>, total: usize) -> Evidence<'a> {
    Evidence { syntax, max_depth: 0, total, body: None, encoded: false, requires_body: true }
}

#[test]
fn syntax_triggers_follow_the_tokenizer_classes() {
    use tokenizer::SyntaxClass::*;
    for (syntax, utf8, syn) in [
        (Ok(()), false, false),
        (Err(InvalidUtf8), true, true),
        (Err(Unterminated), false, true),
        (Err(Trailing), false, true),
        (Err(Other), false, true),
        (Err(Depth), false, false), // valid but too deep: that is the A2 depth trigger's business
    ] {
        assert_eq!(fires(&Trigger::InvalidUtf8, &ev(syntax, 10)), utf8, "{syntax:?}");
        assert_eq!(fires(&Trigger::JsonSyntaxError, &ev(syntax, 10)), syn, "{syntax:?}");
    }
    // an empty body is a syntax error only when the route requires a body
    let mut empty = ev(Err(Unterminated), 0);
    assert!(fires(&Trigger::JsonSyntaxError, &empty));
    empty.requires_body = false;
    assert!(!fires(&Trigger::JsonSyntaxError, &empty));
    assert!(!fires(&Trigger::InvalidUtf8, &ev(Err(Unterminated), 0)), "an empty body is valid UTF-8");
}

#[test]
fn size_depth_and_encoding_triggers() {
    assert!(!fires(&Trigger::BodyExceeds(10), &ev(Ok(()), 10)));
    assert!(fires(&Trigger::BodyExceeds(10), &ev(Ok(()), 11)));
    let mut e = ev(Ok(()), 0);
    e.max_depth = 4;
    assert!(fires(&Trigger::JsonDepthExceeds(3), &e));
    assert!(!fires(&Trigger::JsonDepthExceeds(4), &e));
    assert!(!fires(&Trigger::UnsupportedContentEncoding, &e));
    e.encoded = true;
    assert!(fires(&Trigger::UnsupportedContentEncoding, &e));
}

#[test]
fn nul_is_checked_on_decoded_content() {
    for (body, want) in [
        (&br#"{"name":"a\u0000b"}"#[..], true),
        (br#"{"name":"a\u0000"}"#, true),
        (br#"{"name":"ab"}"#, false),
        (br#"{"name":"a\\u0000b"}"#, false), // an escaped backslash then text: no NUL
        (br#"{"other":"a\u0000b","name":"ok"}"#, false), // NUL at a different pointer
        (br#"{"name":5}"#, false),
        (br#"{"name":"a\u0000b""#, false), // invalid JSON: the syntax triggers own that
        (b"\"\\u0000\"", false),
    ] {
        assert_eq!(nul_at_pointer(body, "/name"), want, "{}", String::from_utf8_lossy(body));
    }
    assert!(nul_at_pointer(br#"{"a":{"b":"x\u0000"}}"#, "/a/b"));
    assert!(nul_at_pointer(br#"{"a/b":"x\u0000"}"#, "/a~1b"));
    assert!(!nul_at_pointer(b"", "/a"));
}

#[test]
fn depth_scan_is_string_aware_and_chunk_independent() {
    let docs: &[&[u8]] = &[
        br#"{"a":[[[1]]]}"#,
        br#"{"a":"[[[[[[","b":"\"[[[","c":[1]}"#,
        br#"[[[[]]]]"#,
        br#"[[[[[[[[[[1"#, // unterminated still counts
        br#"{"k\"[":[1]}"#,
        b"",
    ];
    for doc in docs {
        let mut whole = DepthScan::new();
        whole.feed(doc);
        for cut in 0..=doc.len() {
            let mut split = DepthScan::new();
            split.feed(&doc[..cut]);
            split.feed(&doc[cut..]);
            assert_eq!(split.max_depth(), whole.max_depth(), "{} cut {cut}", String::from_utf8_lossy(doc));
        }
    }
    let mut d = DepthScan::new();
    d.feed(br#"{"a":[[[1]]]}"#);
    assert_eq!(d.max_depth(), 4);
    let mut d = DepthScan::new();
    d.feed(br#"{"a":"[[[[[[","b":"\"[[[","c":[1]}"#);
    assert_eq!(d.max_depth(), 2, "brackets inside strings do not count");
    let mut d = DepthScan::new();
    d.feed(b"]]]][[");
    assert_eq!(d.max_depth(), 2, "unbalanced closers never go negative");
}

// ---------------------------------------------------------------- eligibility

#[test]
fn eligibility_matches_the_shared_rules() {
    let c = enforce(json_syntax());
    let check = |h: wg_abi::HeaderPairs| analyze(&h, &c).map(|_| ());
    assert_eq!(check(headers_with(Some(5), &[])), Ok(()));
    assert_eq!(check(pairs(&[(":method", "GET"), (":path", "/api/v1/items"), ("content-type", "application/json")])), Err(Bypass::Route));
    assert_eq!(check(pairs(&[(":method", "POST"), (":path", "/api/v1/items")])), Err(Bypass::NoContentType));
    assert_eq!(check(pairs(&[(":method", "POST"), (":path", "/api/v1/items"), ("content-type", "text/plain")])), Err(Bypass::MediaType));
    assert_eq!(check(pairs(&[(":method", "POST"), (":path", "/api/v1/items"), ("content-type", "application/json; charset=latin1")])), Err(Bypass::Charset));
    assert_eq!(check(headers_with(Some(5), &[("content-encoding", "gzip")])), Err(Bypass::ContentEncoding));
    assert_eq!(check(headers_with(Some(5), &[("x-hub-signature", "sha1=1")])), Err(Bypass::Signed));
    assert_eq!(check(headers_with(Some(5), &[("authorization", "AWS4-HMAC-SHA256 x")])), Err(Bypass::Signed));
    assert_eq!(check(headers_with(Some(5), &[("idempotency-key", "k")])), Err(Bypass::Idempotency));
    let bad = pairs(&[(":method", "POST"), (":path", "/api/v1/items"), ("content-type", "application/json"), ("content-length", "5x")]);
    assert_eq!(check(bad), Err(Bypass::BadContentLength));
    // an over-size content-length is reported, not decided here
    assert_eq!(analyze(&headers_with(Some(999_999_999), &[]), &c).unwrap().declared_len, Some(999_999_999));
    // the encoding trigger sees the encoding instead of bypassing
    let enc = enforce(encoding());
    let e = analyze(&headers_with(Some(5), &[("content-encoding", "br")]), &enc).unwrap();
    assert!(e.encoded);
}
