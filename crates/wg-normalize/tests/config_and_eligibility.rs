//! Plugin configuration (REQ-N-01.1), `wg.on_configure` (REQ-N-09.2) and shared eligibility (REQ-N-02, REQ-N-08).
mod common;

use common::*;
use wg_normalize::meta::{analyze, is_signed_header};
use wg_normalize::{Bypass, ConfigError, Mode, ModuleConfig, Root};

fn parse(json: &str) -> Result<ModuleConfig, ConfigError> {
    ModuleConfig::parse(json.as_bytes())
}

fn enforce() -> ModuleConfig {
    parse(&config_json("ENFORCE", "")).unwrap()
}

// ---------------------------------------------------------------- configuration

#[test]
fn modes_come_from_the_plugin_configuration() {
    for (name, mode) in [("OFF", Mode::Off), ("OBSERVE", Mode::Observe), ("ENFORCE", Mode::Enforce)] {
        assert_eq!(parse(&config_json(name, "")).unwrap().mode, mode);
    }
    assert!(matches!(parse(r#"{"mode":"enforce"}"#), Err(ConfigError::Field("mode"))));
    assert!(matches!(parse(r#"{"mode":"BLOCK"}"#), Err(ConfigError::Field("mode"))));
    assert!(matches!(parse(r#"{}"#), Err(ConfigError::Field("mode"))));
    assert!(matches!(parse("[]"), Err(ConfigError::Field(_))));
    assert!(matches!(parse("not json"), Err(ConfigError::Json(_))));
    assert!(matches!(parse(""), Err(ConfigError::Json(_))));
}

#[test]
fn off_needs_no_ir_but_active_modes_do() {
    let off = parse(r#"{"mode":"OFF"}"#).unwrap();
    assert_eq!(off.mode, Mode::Off);
    assert!(off.tokenizer.targets().is_empty());
    assert!(matches!(parse(r#"{"mode":"ENFORCE"}"#), Err(ConfigError::Field("ir"))));
    assert!(matches!(parse(r#"{"mode":"OBSERVE"}"#), Err(ConfigError::Field("ir"))));
}

#[test]
fn the_ir_defines_route_media_types_and_transforms() {
    let c = enforce();
    assert_eq!((c.method.as_str(), c.path.as_str()), ("POST", "/api/v1/items"));
    assert_eq!(c.media_types, ["application/json"]);
    assert_eq!(c.graft_id, "graft-20261202-001");
    assert_eq!(c.tokenizer.targets().len(), 1);
    assert_eq!(c.tokenizer.max_spans(), 16);
    assert_eq!(c.limits.max_body, 262_144);
    assert_eq!(c.limits.max_buffered_streams, 256);
    assert_eq!(c.limits.max_per_source, 16);
    assert_eq!(c.failure_statuses, [400, 422, 500]);
}

#[test]
fn invalid_irs_are_rejected_with_a_reason() {
    let broken = IR.replace("wiregraft.ir.v2", "wiregraft.ir.v1");
    assert!(matches!(parse(&format!(r#"{{"mode":"ENFORCE","ir":{broken}}}"#)), Err(ConfigError::Ir(_))));
    let block = IR.replace(r#""action":"NORMALIZE","transforms":[{"op":"int_from_lexical","json_pointer":"/limit"}]"#, r#""action":"BLOCK","transforms":[],"trigger":{"group":"A1_SYNTAX","kind":"invalid_utf8"}"#);
    assert_eq!(parse(&format!(r#"{{"mode":"ENFORCE","ir":{block}}}"#)).unwrap_err(), ConfigError::NotNormalize);
    let unknown_field = IR.replace(r#""action""#, r#""surprise":1,"action""#);
    assert!(matches!(parse(&format!(r#"{{"mode":"ENFORCE","ir":{unknown_field}}}"#)), Err(ConfigError::Ir(_))));
}

#[test]
fn field_rules_must_name_a_transform_and_set_the_range() {
    assert!(matches!(
        parse(&config_json("ENFORCE", "").replace(r#""pointer":"/limit""#, r#""pointer":"/other""#)),
        Err(ConfigError::Field(_))
    ));
    let c = parse(&format!(
        r#"{{"mode":"ENFORCE","ir":{IR},"fields":[{{"pointer":"/limit","min":1,"max":5,"int64_exact":true}}]}}"#
    ))
    .unwrap();
    assert_eq!(c.tokenizer.targets().len(), 1);
    // the rule is applied: a value above `max` is not spliced
    let body = br#"{"limit":"6"}"#;
    assert!(tokenizer::plan(&c.tokenizer, body).spans.is_empty());
    assert_eq!(tokenizer::plan(&c.tokenizer, br#"{"limit":"5"}"#).spans.len(), 1);
}

#[test]
fn optional_settings_are_read_and_checked() {
    let c = parse(&config_json(
        "OBSERVE",
        r#""expires_at_ns":123,"limits":{"max_body":1000,"max_buffered_streams":3,"max_per_source":2},"idempotency_fingerprint_after_parse":true,"failure_statuses":[503]"#,
    ))
    .unwrap();
    assert_eq!(c.expires_at_ns, Some(123));
    assert_eq!((c.limits.max_body, c.limits.max_buffered_streams, c.limits.max_per_source), (1000, 3, 2));
    assert!(c.idempotency_post_parse);
    assert_eq!(c.failure_statuses, [503]);
    for bad in [r#""expires_at_ns":"soon""#, r#""limits":5"#, r#""failure_statuses":["x"]"#, r#""failure_statuses":[70000]"#, r#""idempotency_fingerprint_after_parse":1"#] {
        assert!(parse(&config_json("ENFORCE", bad)).is_err(), "{bad}");
    }
    assert_eq!(parse(&vec![b' '; 70_000].iter().map(|b| *b as char).collect::<String>()).unwrap_err(), ConfigError::TooLarge);
}

// ---------------------------------------------------------------- wg.on_configure

#[test]
fn on_configure_counts_every_call_including_rejected_ones() {
    let host = Model::with_config(&config_json("OFF", ""));
    let mut root = Root::new();
    assert!(root.on_configure(&host));
    assert_eq!(host.metric("wg.on_configure"), 1);
    assert!(root.on_configure(&host));
    assert_eq!(host.metric("wg.on_configure"), 2);
    host.s.borrow_mut().plugin_config = Some(b"{broken".to_vec());
    assert!(!root.on_configure(&host), "an invalid configuration is rejected");
    assert_eq!(host.metric("wg.on_configure"), 3, "but still counted for WORKERS_READY");
    assert!(root.new_stream().is_none(), "no stream logic without a valid configuration");
    host.s.borrow_mut().plugin_config = Some(config_json("ENFORCE", "").into_bytes());
    assert!(root.on_configure(&host));
    assert_eq!(host.metric("wg.on_configure"), 4);
    assert!(root.new_stream().is_some());
}

#[test]
fn on_configure_defines_every_metric_once() {
    let host = Model::with_config(&config_json("ENFORCE", ""));
    let mut root = Root::new();
    for _ in 0..3 {
        assert!(root.on_configure(&host));
    }
    for (name, kind) in wg_normalize::metrics::ALL {
        assert!(host.defined(name), "{name}");
        let n = host.s.borrow().metrics.iter().filter(|(m, k, _)| m == name && *k == kind).count();
        assert_eq!(n, 1, "{name} defined exactly once with the right kind");
    }
    let names: Vec<&str> = host.s.borrow().metrics.iter().map(|(n, _, _)| n.clone()).map(|n| Box::leak(n.into_boxed_str()) as &str).collect();
    assert!(names.iter().all(|n| n.starts_with("wg.") && !n[3..].contains(|c: char| !(c.is_ascii_lowercase() || c == '_'))), "flat names: {names:?}");
}

#[test]
fn two_roots_in_one_vm_share_the_named_counter() {
    let host = Model::with_config(&config_json("OFF", ""));
    let (mut a, mut b) = (Root::new(), Root::new());
    assert!(a.on_configure(&host) && b.on_configure(&host) && a.on_configure(&host));
    assert_eq!(host.metric("wg.on_configure"), 3);
}

#[test]
fn missing_or_failed_plugin_configuration_is_rejected_not_fatal() {
    let host = Model::new(); // no configuration at all
    let mut root = Root::new();
    assert!(!root.on_configure(&host));
    assert_eq!(host.metric("wg.on_configure"), 1);
    assert!(!host.s.borrow().logs.is_empty(), "the reason is logged");
}

#[test]
fn a_host_that_refuses_metrics_does_not_break_configuration() {
    let host = Model::with_config(&config_json("ENFORCE", ""));
    host.s.borrow_mut().refuse_metrics = true;
    let mut root = Root::new();
    assert!(root.on_configure(&host));
    let mut s = root.new_stream().unwrap();
    // streams still work without metric ids
    host.set_request(headers_with(Some(5), &[]));
    assert_eq!(s.on_request_headers(&host, false), wg_abi::Action::Pause);
    s.on_delete(&host);
    assert_eq!(root.shared().unwrap().buffered(), 0);
}

// ---------------------------------------------------------------- eligibility

fn check(headers: wg_abi::HeaderPairs) -> Result<(), Bypass> {
    analyze(&headers, &enforce()).map(|_| ())
}

#[test]
fn route_scope_is_exact_path_and_method() {
    assert_eq!(check(headers_with(Some(5), &[])), Ok(()));
    let with = |method: &str, path: &str| -> wg_abi::HeaderPairs {
        pairs(&[(":method", method), (":path", path), ("content-type", "application/json")])
    };
    assert_eq!(check(with("POST", "/api/v1/items?limit=1")), Ok(()), "the query string is ignored");
    for (m, p) in [
        ("GET", "/api/v1/items"), ("PUT", "/api/v1/items"), ("post", "/api/v1/items"), ("POST", "/api/v1/items/"), ("POST", "/api/v1/item"),
        ("POST", "//api/v1/items"), ("POST", "/API/v1/items"), ("POST", "/api/v1/items;x=1"), ("POST", "/api/v1/items%2e"), ("POST", "/"), ("POST", ""),
    ] {
        assert_eq!(check(with(m, p)), Err(Bypass::Route), "{m} {p}");
    }
    assert_eq!(check(pairs(&[("content-type", "application/json")])), Err(Bypass::Route), "no :path or :method");
}

#[test]
fn media_type_and_charset_rules() {
    let ct = |v: &str| check(pairs(&[(":method", "POST"), (":path", "/api/v1/items"), ("content-type", v)]));
    for ok in ["application/json", "Application/JSON", "application/json; charset=utf-8", "application/json;charset=UTF-8", "application/json ; charset=\"utf-8\"", "application/json; boundary=x"] {
        assert_eq!(ct(ok), Ok(()), "{ok}");
    }
    for (bad, why) in [
        ("text/plain", Bypass::MediaType), ("application/x-www-form-urlencoded", Bypass::MediaType), ("application/problem+json", Bypass::MediaType),
        ("application/jsonx", Bypass::MediaType), ("", Bypass::MediaType), ("application/json; charset=latin1", Bypass::Charset),
        ("application/json; charset=utf-16", Bypass::Charset), ("application/json; charset=", Bypass::Charset),
    ] {
        assert_eq!(ct(bad), Err(why), "{bad:?}");
    }
    assert_eq!(check(pairs(&[(":method", "POST"), (":path", "/api/v1/items")])), Err(Bypass::NoContentType));
    let twice = pairs(&[(":method", "POST"), (":path", "/api/v1/items"), ("content-type", "application/json"), ("content-type", "text/plain")]);
    assert_eq!(check(twice), Err(Bypass::AmbiguousHeader));
}

#[test]
fn content_encoding_of_any_value_bypasses() {
    for v in ["gzip", "br", "identity", "", "deflate, gzip"] {
        assert_eq!(check(headers_with(Some(5), &[("content-encoding", v)])), Err(Bypass::ContentEncoding), "{v:?}");
    }
    assert_eq!(check(headers_with(Some(5), &[("Content-Encoding", "gzip")])), Err(Bypass::ContentEncoding), "case-insensitive names");
}

#[test]
fn signed_requests_are_found_by_iterating_the_header_map() {
    for (k, v) in [
        ("signature", "sig=:abc:"), ("Signature", "x"), ("x-hub-signature", "sha1=1"), ("X-Hub-Signature-256", "x") /* ends with -256 */, ("stripe-signature", "t=1"),
        ("x-amz-signature", "z"), ("signature-input", "sig=()"), ("content-digest", "sha-256=:x:"), ("digest", "SHA-256=x"), ("content-md5", "x"),
        ("x-amz-content-sha256", "x"), ("authorization", "AWS4-HMAC-SHA256 Credential=x"), ("authorization", "aws4-hmac-sha256 Credential=x"),
    ] {
        let signed = is_signed_header(k.as_bytes(), v.as_bytes());
        let expect = k != "X-Hub-Signature-256";
        assert_eq!(signed, expect, "{k}");
        if expect {
            assert_eq!(check(headers_with(Some(5), &[(k, v)])), Err(Bypass::Signed), "{k}");
        }
    }
    for (k, v) in [("authorization", "Bearer abc"), ("authorization", "Basic abc"), ("x-signature-id", "1"), ("sig", "1"), ("signatures", "1"), ("authorization", "AWS4")] {
        assert!(!is_signed_header(k.as_bytes(), v.as_bytes()), "{k}: {v}");
    }
}

#[test]
fn idempotency_keys_pass_through_unless_the_route_declares_post_parse() {
    assert_eq!(check(headers_with(Some(5), &[("idempotency-key", "k1")])), Err(Bypass::Idempotency));
    assert_eq!(check(headers_with(Some(5), &[("Idempotency-Key", "k1")])), Err(Bypass::Idempotency));
    assert_eq!(check(headers_with(Some(5), &[("x-idempotency-key", "k1")])), Err(Bypass::Idempotency));
    let declared = parse(&config_json("ENFORCE", r#""idempotency_fingerprint_after_parse":true"#)).unwrap();
    assert!(analyze(&headers_with(Some(5), &[("idempotency-key", "k1")]), &declared).is_ok());
}

#[test]
fn declared_content_length_rules() {
    assert_eq!(check(headers_with(Some(262_144), &[])), Ok(()));
    assert_eq!(check(headers_with(Some(262_145), &[])), Err(Bypass::Oversize));
    assert_eq!(check(headers_with(Some(0), &[])), Ok(()));
    for bad in ["-1", "+5", "1.5", "0x10", "", "five", "1 2"] {
        let h = pairs(&[(":method", "POST"), (":path", "/api/v1/items"), ("content-type", "application/json"), ("content-length", bad)]);
        assert_eq!(check(h), Err(Bypass::BadContentLength), "{bad:?}");
    }
    let twice = pairs(&[(":method", "POST"), (":path", "/api/v1/items"), ("content-type", "application/json"), ("content-length", "5"), ("content-length", "5")]);
    assert_eq!(check(twice), Err(Bypass::AmbiguousHeader));
    let huge = pairs(&[(":method", "POST"), (":path", "/api/v1/items"), ("content-type", "application/json"), ("content-length", "99999999999999999999999")]);
    assert_eq!(check(huge), Err(Bypass::BadContentLength));
}

#[test]
fn framing_facts_are_recorded() {
    let chunked = pairs(&[(":method", "POST"), (":path", "/api/v1/items"), ("content-type", "application/json"), ("transfer-encoding", "chunked")]);
    let e = analyze(&chunked, &enforce()).unwrap();
    assert!(!e.has_content_length, "chunked downstream: no content-length to maintain");
    let with_len = analyze(&headers_with(Some(5), &[("x-envoy-external-address", "203.0.113.9")]), &enforce()).unwrap();
    assert!(with_len.has_content_length);
    assert_eq!(with_len.source, "203.0.113.9");
    assert_eq!(analyze(&headers_with(None, &[]), &enforce()).unwrap().source, "unknown");
}
