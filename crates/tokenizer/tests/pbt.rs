//! Property tests (task 7): chunking equivalence (I-15, REQ-O-02), splice value preservation (I-2B),
//! syntax agreement with serde_json, compaction, depth and key limits, totality.
mod common;

use common::*;
use proptest::prelude::*;
use serde_json::Value;
use tokenizer::{length_after_splice, Config, IntRule, Op, Outcome, Skip, SyntaxClass, Tokenizer};

fn cfg_of(ci: usize) -> Config {
    cfg(CONFIGS[ci])
}

/// Independent statement of "this lexical form becomes an integer" (default rule).
fn ref_eligible(s: &str, rule: IntRule) -> bool {
    let b = s.as_bytes();
    let digits = if b.first() == Some(&b'-') { &b[1..] } else { b };
    let canonical = !digits.is_empty()
        && digits.iter().all(|c| c.is_ascii_digit())
        && (digits == b"0" && b.len() == 1 || digits[0] != b'0');
    if !canonical {
        return false;
    }
    let Ok(v) = s.parse::<i128>() else { return false };
    let (lo, hi) = if rule.int64_exact { (i64::MIN as i128, i64::MAX as i128) } else { (-(MAX_SAFE as i128), MAX_SAFE as i128) };
    v >= lo.max(rule.min as i128) && v <= hi.min(rule.max as i128)
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(600))]

    /// I-15 / REQ-TK-01.2: the decision and the spans do not depend on chunking.
    #[test]
    fn chunking_never_changes_the_decision(
        (ci, body) in any_body(),
        cuts in prop::collection::vec(any::<usize>(), 0..8),
    ) {
        let c = cfg_of(ci);
        let whole = decide(&c, &body);
        let cuts: Vec<usize> = cuts.iter().map(|x| x % (body.len() + 1)).collect();
        prop_assert_eq!(decide_chunks(&c, &body, &cuts), whole);
        prop_assert_eq!(decide_bytewise(&c, &body), whole);
    }

    /// REQ-O-02: OBSERVE (streamed in arbitrary chunks, never buffered) equals ENFORCE (buffered, one call).
    #[test]
    fn observe_equals_enforce(
        (ci, body) in any_body(),
        sizes in prop::collection::vec(1usize..64, 1..20),
    ) {
        let c = cfg_of(ci);
        let enforce = decide(&c, &body);
        let mut observe = Tokenizer::new(&c);
        let mut at = 0usize;
        for s in sizes.iter().cycle() {
            if at >= body.len() { break; }
            let end = (at + s).min(body.len());
            observe.feed(&body[at..end]);
            at = end;
        }
        let observe = observe.finish();
        prop_assert_eq!(observe, enforce);
        prop_assert_eq!(observe.splice_spans(), enforce.splice_spans());
    }

    /// Value preservation (I-2B) against serde_json: only declared quote bytes go away, every value is preserved.
    #[test]
    fn splice_preserves_values((ci, doc) in targeted()) {
        let c = cfg_of(ci);
        let (d, out) = apply(&c, doc.as_bytes());
        let parsed_in = serde_json::from_slice::<Value>(doc.as_bytes());
        match d.outcome {
            Outcome::Splice => {
                let spans = d.splice_spans();
                prop_assert_eq!(out.len(), length_after_splice(doc.len(), spans));
                prop_assert_eq!(&out, &remove_indices(doc.as_bytes(), spans));
                // every removed byte is a quote and nothing else changed
                prop_assert!(spans.iter().all(|(o, c)| doc.as_bytes()[*o] == b'"' && doc.as_bytes()[*c] == b'"'));
                if let Ok(vin) = parsed_in {
                    let vout = serde_json::from_slice::<Value>(&out);
                    prop_assert!(vout.is_ok(), "output must stay valid JSON: {}", String::from_utf8_lossy(&out));
                    let vout = vout.unwrap();
                    let mut expected = vin.clone();
                    let mut changed = 0usize;
                    for p in CONFIGS[ci] {
                        if let Some(Value::String(s)) = vin.pointer(p) {
                            if let Some(Value::Number(n)) = vout.pointer(p) {
                                prop_assert_eq!(n.as_i64(), s.parse::<i64>().ok(), "value(out) == lexical_value(in) at {}", p);
                                prop_assert!(ref_eligible(s, IntRule::default()), "spliced an ineligible token {:?}", s);
                                *expected.pointer_mut(p).unwrap() = Value::Number(n.clone());
                                changed += 1;
                            }
                        }
                    }
                    prop_assert_eq!(changed, spans.len());
                    prop_assert_eq!(vout, expected);
                }
            }
            _ => {
                prop_assert!(d.spans.is_empty());
                prop_assert_eq!(&out, &doc.as_bytes().to_vec());
                // completeness on escape-free documents: nothing eligible was missed
                if matches!(d.outcome, Outcome::NoMatch) && !doc.contains('\\') {
                    if let Ok(vin) = parsed_in {
                        for p in CONFIGS[ci] {
                            if let Some(Value::String(s)) = vin.pointer(p) {
                                prop_assert!(!ref_eligible(s, IntRule::default()), "missed eligible {:?} at {} in {}", s, p, doc);
                            }
                        }
                    }
                }
            }
        }
    }

    /// Applying the splice twice changes nothing more.
    #[test]
    fn splice_is_idempotent((ci, doc) in targeted()) {
        let c = cfg_of(ci);
        let (d, out) = apply(&c, doc.as_bytes());
        if d.outcome == Outcome::Splice {
            let (d2, out2) = apply(&c, &out);
            prop_assert!(d2.spans.is_empty());
            prop_assert_eq!(out2, out);
        }
    }

    /// REQ-TK-05: the in-place compactor equals deletion by index, for any decision on any bytes.
    #[test]
    fn compaction_matches_reference((ci, body) in any_body()) {
        let c = cfg_of(ci);
        let d = decide(&c, &body);
        let mut buf = body.clone();
        let n = tokenizer::compact_in_place(&mut buf, d.splice_spans()).unwrap();
        prop_assert_eq!(&buf[..n], &remove_indices(&body, d.splice_spans())[..]);
        prop_assert_eq!(n, length_after_splice(body.len(), d.splice_spans()));
    }

    /// REQ-TK-02: agreement with serde_json on what is valid JSON.
    #[test]
    fn syntax_agrees_with_serde_json((ci, body) in any_body()) {
        let c = cfg_of(ci);
        let d = decide(&c, &body);
        match (serde_json::from_slice::<Value>(&body), d.syntax) {
            (Ok(_), Ok(())) => {}
            // serde accepts what we call too deep (serde's own limit is 128)
            (Ok(_), Err(SyntaxClass::Depth)) => {}
            (Ok(_), Err(e)) => prop_assert!(false, "serde accepts but tokenizer says {:?}: {:?}", e, String::from_utf8_lossy(&body)),
            (Err(e), Ok(())) => {
                // RFC 8259 allows these; serde does not
                let msg = e.to_string();
                prop_assert!(
                    msg.contains("surrogate") || msg.contains("hex escape") || msg.contains("out of range"),
                    "tokenizer accepts but serde rejects ({}): {:?}", msg, String::from_utf8_lossy(&body)
                );
            }
            (Err(_), Err(_)) => {}
        }
    }

    /// Totality and bounded state: arbitrary bytes never panic; the same struct handles any length.
    #[test]
    fn arbitrary_bytes_are_total(
        ci in config_index(),
        body in prop::collection::vec(any::<u8>(), 0..4096),
        cuts in prop::collection::vec(any::<usize>(), 0..6),
    ) {
        let c = cfg_of(ci);
        let whole = decide(&c, &body);
        let cuts: Vec<usize> = cuts.iter().map(|x| x % (body.len() + 1)).collect();
        prop_assert_eq!(decide_chunks(&c, &body, &cuts), whole);
        if whole.outcome != Outcome::Splice {
            prop_assert!(whole.spans.is_empty());
        }
    }

    /// REQ-B-04: depth 64 is the limit, for arrays, objects and mixes.
    #[test]
    fn depth_limit_is_exact(depth in 0usize..140, kinds in prop::collection::vec(any::<bool>(), 140)) {
        let mut open = String::new();
        let mut close = String::new();
        for k in kinds.iter().take(depth) {
            if *k { open.push('['); close.insert(0, ']'); } else { open.push_str("{\"a\":"); close.insert(0, '}'); }
        }
        let body = format!("{open}1{close}");
        let d = decide(&cfg(&["/limit"]), body.as_bytes());
        if depth <= 64 {
            prop_assert_eq!(d.syntax, Ok(()));
        } else {
            prop_assert_eq!(d.syntax, Err(SyntaxClass::Depth));
            prop_assert_eq!(d.metrics.depth_bypass, 1);
        }
    }

    /// REQ-B-01: eligibility of a token equals the independent reference, for any lexical form.
    #[test]
    fn integer_eligibility_matches_reference(
        s in "[-+0-9 .eExa]{0,24}",
        min in prop::sample::select(vec![i64::MIN, -100, 0, 1]),
        max in prop::sample::select(vec![i64::MAX, 100, 5, 0]),
        exact in any::<bool>(),
    ) {
        let rule = IntRule { min, max, int64_exact: exact };
        let c = cfg_ops(&[("/limit", Op::Int(rule))], 4);
        let d = decide(&c, format!("{{\"limit\":\"{s}\"}}").as_bytes());
        prop_assert_eq!(d.outcome == Outcome::Splice, ref_eligible(&s, rule), "{:?} {:?}", s, rule);
    }

    /// REQ-B-05: a key matches only when its decoded bytes equal the token, across the 64-byte boundary.
    #[test]
    fn key_matching_around_the_buffer_limit(
        len in 50usize..80,
        escape_mask in any::<u128>(),
        pad_prefix in any::<bool>(),
    ) {
        let token_len = 64usize;
        let token = "k".repeat(token_len);
        let c = cfg(&[&format!("/{token}")]);
        let mut key = String::new();
        for i in 0..len {
            if (escape_mask >> (i % 128)) & 1 == 1 { key.push_str("\\u006b"); } else { key.push('k'); }
        }
        if pad_prefix { key.insert(0, 'x'); }
        let decoded = len + usize::from(pad_prefix);
        let d = decide(&c, format!("{{\"{key}\":\"5\"}}").as_bytes());
        let want = decoded == token_len && !pad_prefix;
        prop_assert_eq!(d.outcome == Outcome::Splice, want, "len={} pad={}", len, pad_prefix);
    }

    /// REQ-B-05.4: a duplicated declared key always disables the transform, wherever it sits.
    #[test]
    fn duplicates_always_disable(
        before in prop::collection::vec(prop::sample::select(NOISE_KEYS.to_vec()), 0..3),
        between in prop::collection::vec(prop::sample::select(NOISE_KEYS.to_vec()), 0..3),
        esc_second in any::<bool>(),
    ) {
        let member = |k: &str| format!("\"{k}\":1");
        let second = if esc_second { "\\u006cimit" } else { "limit" };
        let mut parts: Vec<String> = before.iter().map(|k| member(k)).collect();
        parts.push("\"limit\":\"1\"".into());
        parts.extend(between.iter().map(|k| member(k)));
        parts.push(format!("\"{second}\":\"2\""));
        let body = format!("{{{}}}", parts.join(","));
        let d = decide(&cfg(&["/limit"]), body.as_bytes());
        // the noise keys may themselves duplicate `limit`: that is still a duplicate
        prop_assert_eq!(d.outcome, Outcome::Skip(Skip::DupKey), "{}", body);
        prop_assert_eq!(d.metrics.dup_key, 1);
    }
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(120))]

    /// "Splits at every offset": every single split point of generated documents.
    #[test]
    fn every_split_offset_is_equivalent((ci, body) in any_body()) {
        let c = cfg_of(ci);
        let whole = decide(&c, &body);
        let upto = body.len().min(260);
        for cut in 0..=upto {
            prop_assert_eq!(decide_chunks(&c, &body, &[cut]), whole, "cut {}", cut);
        }
    }

    /// Two cuts at every pair of nearby offsets around each structural byte.
    #[test]
    fn splits_around_every_special_byte((ci, doc) in targeted()) {
        let c = cfg_of(ci);
        let body = doc.as_bytes();
        let whole = decide(&c, body);
        for (i, b) in body.iter().enumerate() {
            if matches!(b, b'"' | b'\\' | b'u' | b'{' | b'}' | b'[' | b']' | b':' | b',') {
                for width in 1..4usize {
                    let a = i.saturating_sub(width);
                    let z = (i + width).min(body.len());
                    prop_assert_eq!(decide_chunks(&c, body, &[a, i, z]), whole);
                }
            }
        }
    }
}
