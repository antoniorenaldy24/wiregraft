//! Directed cases: syntax classes, depth, keys, integer edges, spans, and the organic PBT
//! candidates #1-#8 and #11 (design §6.9). Candidates #9 (buffered-stream leak on RST_STREAM) and
//! #10 (upstream response before end of stream) belong to the wg-normalize host model and the Envoy
//! differential; the tokenizer has no buffer gauge and no response path.
mod common;

use common::*;
use tokenizer::{
    compact_in_place, length_after_splice, normalize_in_place, Bypass, CompactError, Config, ConfigError, IntRule, Op, Outcome, Skip,
    SyntaxClass,
};

fn syntax(body: &[u8]) -> Result<(), SyntaxClass> {
    decide(&cfg(&["/limit"]), body).syntax
}

fn outcome(pointers: &[&str], body: &str) -> Outcome {
    decide(&cfg(pointers), body.as_bytes()).outcome
}

fn spliced(pointers: &[&str], body: &str) -> String {
    let (d, out) = apply(&cfg(pointers), body.as_bytes());
    assert_eq!(d.syntax, Ok(()), "{body}");
    String::from_utf8(out).unwrap()
}

// ---------------------------------------------------------------- syntax classes (REQ-TK-02)

#[test]
fn empty_and_blank_bodies_are_unterminated() {
    for body in ["", " ", "\n\t\r "] {
        assert_eq!(syntax(body.as_bytes()), Err(SyntaxClass::Unterminated), "{body:?}");
        assert_eq!(outcome(&["/limit"], body), Outcome::Skip(Skip::Syntax(SyntaxClass::Unterminated)));
    }
}

#[test]
fn truncated_documents_are_unterminated() {
    for body in ["{", "{\"a\"", "{\"a\":", "{\"a\":1", "{\"a\":1,", "[", "[1,", "\"abc", "\"a\\", "\"\\u00", "tru", "nul", "-", "1.", "1e", "1e+", "[1"] {
        assert_eq!(syntax(body.as_bytes()), Err(SyntaxClass::Unterminated), "{body:?}");
    }
}

#[test]
fn valid_documents_are_accepted() {
    for body in [
        "{}", "[]", "1", "-0", "0", "-1.5e+3", "1E5", "\"x\"", "null", " true ", "false", "[1,[2,[3]]]", "{\"a\":{\"b\":[null,true]}}",
        "\"\\ud83d\\ude00\"", "\"\\ud800\"", "\"é😀\"", "{\"\":1}", "[ 1 , 2 ]", "1e999",
    ] {
        assert_eq!(syntax(body.as_bytes()), Ok(()), "{body:?}");
    }
}

#[test]
fn trailing_bytes_after_the_value() {
    // "1.2.3" is the number 1.2 followed by ".3"
    for body in ["{} x", "1 2", "{}{}", "[]]", "\"a\"\"b\"", "nullx", "truefalse", "{}}", "1,", "\"a\" é", "1.2.3", "0 0", "[]x"] {
        assert_eq!(syntax(body.as_bytes()), Err(SyntaxClass::Trailing), "{body:?}");
    }
}

#[test]
fn other_syntax_errors() {
    for body in [
        "{,}", "[1,]", "{\"a\":1,}", "{\"a\" 1}", "{a:1}", "{'a':1}", "[01]", "[+1]", "[.5]", "[1.]", "[1e]", "[1e+]", "NaN", "Infinity", "-Infinity",
        "{\"a\":\"\\x\"}", "\"\\u12G4\"", "\"a\tb\"", "\"a\nb\"", "{\"a\":1 \"b\":2}", "[1 2]", "[,1]", "}", "]", ":", "tRue", "{\"a\":}", "[-]",
        "é", "\u{feff}{}", "--1", "00", "-01", "{\"a\"::1}", "\"\\ud800\\u12\"",
    ] {
        assert_eq!(syntax(body.as_bytes()), Err(SyntaxClass::Other), "{body:?}");
    }
    // UTF-16 style input has NUL bytes between structural characters
    assert_eq!(syntax(b"{\0\"\0a\0\"\0:\01\0}\0"), Err(SyntaxClass::Other));
}

#[test]
fn invalid_utf8_is_its_own_class() {
    let cases: &[&[u8]] = &[
        b"\"\xff\"", b"\"\xc0\x80\"", b"\"\xc1\xbf\"", b"\"\xed\xa0\x80\"", b"\"\xf4\x90\x80\x80\"", b"\"\xf5\x80\x80\x80\"", b"\"\xe0\x80\x80\"",
        b"\"\xf0\x80\x80\x80\"", b"\"\xc3(\"", b"\"\xe2\x82(\"", b"\x80", b"{\"\xbf\":1}", b"\"\xe2\x82", b"\"\xf0\x9f\x98", b"[\"a\", \"\xc3",
    ];
    for body in cases {
        assert_eq!(syntax(body), Err(SyntaxClass::InvalidUtf8), "{body:?}");
    }
    // valid multibyte text is fine in strings and keys
    assert_eq!(syntax("{\"é😀\":\"€\"}".as_bytes()), Ok(()));
}

#[test]
fn the_first_error_in_byte_order_wins() {
    assert_eq!(syntax(b"{] \xff"), Err(SyntaxClass::Other));
    // a byte that is never valid UTF-8 is reported as such even after the value
    assert_eq!(syntax(b"{} \xff"), Err(SyntaxClass::InvalidUtf8));
    // a valid lead byte after the value is trailing data before its continuation is even looked at
    assert_eq!(syntax(b"{} \xc3("), Err(SyntaxClass::Trailing));
    assert_eq!(syntax(b"\"\xff\" x"), Err(SyntaxClass::InvalidUtf8));
    assert_eq!(syntax(b"\"a\" x \xff"), Err(SyntaxClass::Trailing));
}

#[test]
fn a_failed_tokenizer_stays_failed() {
    let c = cfg(&["/limit"]);
    let mut t = tokenizer::Tokenizer::new(&c);
    t.feed(b"{]");
    t.feed(br#"{"limit":"5"}"#);
    let d = t.finish();
    assert_eq!(d.syntax, Err(SyntaxClass::Other));
    assert!(d.spans.is_empty());
}

// ---------------------------------------------------------------- depth (REQ-B-04, candidate #7)

fn nested_arrays(n: usize) -> String {
    format!("{}{}", "[".repeat(n), "]".repeat(n))
}

#[test]
fn depth_64_is_allowed_and_65_bypasses() {
    let c = cfg(&["/limit"]);
    assert_eq!(decide(&c, nested_arrays(64).as_bytes()).syntax, Ok(()));
    let d = decide(&c, nested_arrays(65).as_bytes());
    assert_eq!(d.syntax, Err(SyntaxClass::Depth));
    assert_eq!(d.outcome, Outcome::Bypass(Bypass::Depth));
    assert_eq!(d.metrics.depth_bypass, 1);
    assert!(d.spans.is_empty());
    // objects count the same way
    let objs = |n: usize| format!("{}1{}", "{\"a\":".repeat(n), "}".repeat(n));
    assert_eq!(decide(&c, objs(64).as_bytes()).syntax, Ok(()));
    assert_eq!(decide(&c, objs(65).as_bytes()).syntax, Err(SyntaxClass::Depth));
}

#[test]
fn depth_counter_cannot_wrap() {
    let c = cfg(&["/limit"]);
    // far more than u16::MAX openers, fed in odd-sized chunks and byte by byte
    let body = "[".repeat(200_000);
    let d = decide(&c, body.as_bytes());
    assert_eq!(d.outcome, Outcome::Bypass(Bypass::Depth));
    assert_eq!(decide_bytewise(&c, body.as_bytes()), d);
    let balanced = format!("{}{}", "[".repeat(70_000), "]".repeat(70_000));
    assert_eq!(decide(&c, balanced.as_bytes()).outcome, Outcome::Bypass(Bypass::Depth));
}

#[test]
fn closing_and_reopening_does_not_leak_depth() {
    let c = cfg(&["/limit"]);
    let body = format!("[{}]", "[[[[[[[[[[]]]]]]]]]],".repeat(50).trim_end_matches(','));
    assert_eq!(decide(&c, body.as_bytes()).syntax, Ok(()));
}

#[test]
fn a_key_at_the_wrong_level_never_matches() {
    assert_eq!(outcome(&["/limit"], r#"{"a":{"limit":"1"}}"#), Outcome::NoMatch);
    assert_eq!(outcome(&["/limit"], r#"[{"limit":"1"}]"#), Outcome::NoMatch);
    assert_eq!(outcome(&["/limit"], r#"{"limit":{"limit":"1"}}"#), Outcome::NoMatch);
    assert_eq!(outcome(&["/a/limit"], r#"{"limit":"1"}"#), Outcome::NoMatch);
    assert_eq!(outcome(&["/a/limit"], r#"{"a":[{"limit":"1"}]}"#), Outcome::NoMatch);
    assert_eq!(outcome(&["/a/limit"], r#"{"a":{"b":{"limit":"1"}}}"#), Outcome::NoMatch);
    assert_eq!(outcome(&["/a/limit"], r#"{"x":{"limit":"1"},"a":{}}"#), Outcome::NoMatch);
    assert_eq!(spliced(&["/a/limit"], r#"{"x":{"limit":"1"},"a":{"limit":"2"}}"#), r#"{"x":{"limit":"1"},"a":{"limit":2}}"#);
    // after the right object closes, the same key at the parent level is a different member
    assert_eq!(outcome(&["/a/b"], r#"{"a":{"c":1},"b":"5"}"#), Outcome::NoMatch);
}

// ---------------------------------------------------------------- keys (REQ-B-05; candidates #5, #8, #11)

#[test]
fn escaped_keys_are_decoded_before_comparison() {
    assert_eq!(spliced(&["/limit"], r#"{"\u006cimit":"7"}"#), r#"{"\u006cimit":7}"#);
    assert_eq!(spliced(&["/limit"], r#"{"li\u006dit":"7"}"#), r#"{"li\u006dit":7}"#);
    assert_eq!(spliced(&["/limit"], r#"{"\u006c\u0069\u006d\u0069\u0074":"7"}"#), r#"{"\u006c\u0069\u006d\u0069\u0074":7}"#);
    assert_eq!(spliced(&["/a~1b"], r#"{"a\/b":"7"}"#), r#"{"a\/b":7}"#);
    assert_eq!(spliced(&["/a~0b"], r#"{"a~b":"7"}"#), r#"{"a~b":7}"#);
    // an escaped quote or backslash inside a key is part of the key
    assert_eq!(outcome(&["/limit"], r#"{"li\"mit":"7"}"#), Outcome::NoMatch);
}

#[test]
fn duplicate_declared_keys_disable_the_transform() {
    for body in [
        r#"{"limit":"1","limit":"2"}"#,
        r#"{"limit":"1","\u006cimit":"2"}"#,
        r#"{"limit":"x","limit":"2"}"#,
        r#"{"limit":1,"limit":"2"}"#,
        r#"{"\u006cimit":"1","li\u006dit":"2"}"#,
    ] {
        let d = decide(&cfg(&["/limit"]), body.as_bytes());
        assert_eq!(d.outcome, Outcome::Skip(Skip::DupKey), "{body}");
        assert_eq!(d.metrics.dup_key, 1);
        assert!(d.spans.is_empty());
    }
    // duplicates on the path prefix count too: parsers disagree on which `a` wins
    let d = decide(&cfg(&["/a/b"]), br#"{"a":{"b":"1"},"a":{"b":"2"}}"#);
    assert_eq!(d.outcome, Outcome::Skip(Skip::DupKey));
}

#[test]
fn duplicates_elsewhere_are_not_dup_key() {
    assert_eq!(spliced(&["/limit"], r#"{"z":1,"z":2,"limit":"5"}"#), r#"{"z":1,"z":2,"limit":5}"#);
    assert_eq!(outcome(&["/limit"], r#"[{"limit":"1"},{"limit":"2"}]"#), Outcome::NoMatch);
    // the same key in different objects is not a duplicate
    assert_eq!(spliced(&["/limit", "/a/limit"], r#"{"a":{"limit":"1"},"limit":"2"}"#), r#"{"a":{"limit":1},"limit":2}"#);
}

#[test]
fn lone_surrogate_keys_never_match() {
    assert_eq!(spliced(&["/limit"], r#"{"\ud800":"1","limit":"2"}"#), r#"{"\ud800":"1","limit":2}"#);
    assert_eq!(outcome(&["/limit"], r#"{"\ud800limit":"1"}"#), Outcome::NoMatch);
    assert_eq!(outcome(&["/limit"], r#"{"limit\ud800":"1"}"#), Outcome::NoMatch);
    assert_eq!(outcome(&["/limit"], r#"{"lim\udc00it":"1"}"#), Outcome::NoMatch);
    assert_eq!(outcome(&["/limit"], r#"{"\ud800\u0041":"1"}"#), Outcome::NoMatch);
    assert_eq!(outcome(&["/limit"], r#"{"\ud800\ud800":"1"}"#), Outcome::NoMatch);
    // a lone surrogate must not decode to U+FFFD and match a token containing it
    assert_eq!(outcome(&["/\u{fffd}"], r#"{"\ud800":"1"}"#), Outcome::NoMatch);
    assert_eq!(outcome(&["/\u{fffd}"], "{\"\u{fffd}\":\"1\"}"), Outcome::Splice);
    // two lone surrogate keys are not duplicates of each other
    assert_eq!(outcome(&["/limit"], r#"{"\ud800":1,"\ud800":2,"limit":"3"}"#), Outcome::Splice);
}

#[test]
fn surrogate_pairs_in_keys_decode() {
    assert_eq!(spliced(&["/😀"], r#"{"\ud83d\ude00":"7"}"#), r#"{"\ud83d\ude00":7}"#);
    assert_eq!(spliced(&["/😀"], "{\"😀\":\"7\"}"), "{\"😀\":7}");
    assert_eq!(outcome(&["/😀"], r#"{"\ude00\ud83d":"7"}"#), Outcome::NoMatch);
}

#[test]
fn key_length_boundary_is_64_decoded_bytes() {
    let tok = "k".repeat(64);
    let c = cfg(&[&format!("/{tok}")]);
    let run = |key: &str| decide(&c, format!("{{\"{key}\":\"5\"}}").as_bytes()).outcome;
    assert_eq!(run(&tok), Outcome::Splice);
    assert_eq!(run(&"k".repeat(63)), Outcome::NoMatch);
    // 65 bytes sharing the 64-byte prefix must not match (a truncating compare would)
    assert_eq!(run(&"k".repeat(65)), Outcome::NoMatch);
    assert_eq!(run(&format!("{tok}x")), Outcome::NoMatch);
    assert_eq!(run(&format!("x{tok}")), Outcome::NoMatch);
    assert_eq!(run(&"k".repeat(200)), Outcome::NoMatch);
    // the same lengths through escapes
    assert_eq!(run(&"\\u006b".repeat(64)), Outcome::Splice);
    assert_eq!(run(&"\\u006b".repeat(65)), Outcome::NoMatch);
    assert_eq!(run(&format!("{}\\u006b", "k".repeat(64))), Outcome::NoMatch);
    // a 2-byte character counts as two decoded bytes
    assert_eq!(run(&format!("{}é", "k".repeat(63))), Outcome::NoMatch);
    // 64 bytes made of 32 two-byte characters
    let wide = "é".repeat(32);
    let wide_cfg = cfg(&[&format!("/{wide}")]);
    assert_eq!(decide(&wide_cfg, format!("{{\"{wide}\":\"5\"}}").as_bytes()).outcome, Outcome::Splice);
    // an over-long key followed by a normal key does not poison later matching
    assert_eq!(
        decide(&c, format!("{{\"{}\":1,\"{tok}\":\"5\"}}", "k".repeat(100)).as_bytes()).outcome,
        Outcome::Splice
    );
}

#[test]
fn config_rejects_what_the_tokenizer_cannot_match() {
    let mut c = Config::new(4).unwrap();
    assert_eq!(c.add_int(&format!("/{}", "k".repeat(65)), IntRule::default()), Err(ConfigError::TokenTooLong));
    assert_eq!(c.add_int("limit", IntRule::default()), Err(ConfigError::BadPointer));
    assert_eq!(c.add_int("", IntRule::default()), Err(ConfigError::BadPointer));
    assert_eq!(c.add_int("/", IntRule::default()), Err(ConfigError::EmptyToken));
    assert_eq!(c.add_int("/a//b", IntRule::default()), Err(ConfigError::EmptyToken));
    assert_eq!(c.add_int("/a~2", IntRule::default()), Err(ConfigError::BadPointer));
    assert_eq!(c.add_int("/a~", IntRule::default()), Err(ConfigError::BadPointer));
    assert_eq!(c.add_int("/a/b/c/d/e/f/g/h/i", IntRule::default()), Err(ConfigError::TooDeep));
    assert_eq!(c.add_int("/a/b/c/d/e/f/g/h", IntRule::default()), Ok(()));
    assert_eq!(c.add_int("/a/b/c/d/e/f/g/h", IntRule::default()), Err(ConfigError::Duplicate));
    assert_eq!(c.add_int("/x", IntRule::default()), Ok(()));
    assert_eq!(c.add_int("/y", IntRule::default()), Ok(()));
    assert_eq!(c.add_int("/z", IntRule::default()), Ok(()));
    assert_eq!(c.add_int("/w", IntRule::default()), Err(ConfigError::TooManyTargets));
    assert_eq!(Config::new(0).unwrap_err(), ConfigError::MaxSpans);
    assert_eq!(Config::new(65).unwrap_err(), ConfigError::MaxSpans);
}

// ---------------------------------------------------------------- strings that look like keys (candidates #1, #2)

#[test]
fn candidate_1_backslash_parity() {
    assert_eq!(spliced(&["/limit"], r#"{"a":"\\","limit":"1"}"#), r#"{"a":"\\","limit":1}"#);
    assert_eq!(spliced(&["/limit"], r#"{"a":"\\\\","limit":"1"}"#), r#"{"a":"\\\\","limit":1}"#);
    assert_eq!(spliced(&["/limit"], r#"{"a":"\\\"","limit":"1"}"#), r#"{"a":"\\\"","limit":1}"#);
    assert_eq!(spliced(&["/limit"], r#"{"a\\":"x","limit":"1"}"#), r#"{"a\\":"x","limit":1}"#);
    assert_eq!(spliced(&["/limit"], r#"{"limit":"1","a":"\\"}"#), r#"{"limit":1,"a":"\\"}"#);
}

#[test]
fn candidate_2_key_text_inside_a_string_value() {
    let body = r#"{"n":"\"limit\":\"2\"","limit":"1"}"#;
    let d = decide(&cfg(&["/limit"]), body.as_bytes());
    assert_eq!(d.outcome, Outcome::Splice);
    let real = body.rfind(r#""1""#).unwrap();
    assert_eq!(d.splice_spans(), &[(real, real + 2)]);
    assert_eq!(spliced(&["/limit"], body), r#"{"n":"\"limit\":\"2\"","limit":1}"#);
    // key text in an array element and as a nested key of an undeclared object
    assert_eq!(spliced(&["/limit"], r#"{"n":["\"limit\":\"2\""],"limit":"1"}"#), r#"{"n":["\"limit\":\"2\""],"limit":1}"#);
    assert_eq!(outcome(&["/limit"], r#"{"n":"\"limit\":\"2\""}"#), Outcome::NoMatch);
    // text that only looks like `"limit":"5"` once escapes are ignored
    assert_eq!(outcome(&["/limit"], r#"{"n":"x\"limit\":\"5\"y"}"#), Outcome::NoMatch);
}

// ---------------------------------------------------------------- candidate #4: integer edges (REQ-B-01)

fn eligible(lexical: &str, rule: IntRule) -> bool {
    let c = cfg_ops(&[("/limit", Op::Int(rule))], 4);
    let d = decide(&c, format!("{{\"limit\":\"{lexical}\"}}").as_bytes());
    d.outcome == Outcome::Splice
}

#[test]
fn candidate_4_integer_edges() {
    let default = IntRule::default();
    let yes = ["0", "1", "9", "10", "25", "-1", "-25", "123456789", "9007199254740991", "-9007199254740991", "1000000000000000"];
    let no = [
        "", "-", "-0", "00", "007", "01", "-01", "+1", "+0", " 1", "1 ", " ", "1.0", "1.", ".1", "1e3", "1E3", "0x1", "0b1", "1_0", "12a", "a12", "١٢",
        "１２", "9007199254740992", "-9007199254740992", "9223372036854775807", "99999999999999999999", "123456789012345678901234567890", "--1", "-+1", "1-", "NaN",
        "true", "null", "\u{a0}1", "1\u{200b}",
    ];
    for s in yes {
        assert!(eligible(s, default), "{s:?} should splice");
    }
    for s in no {
        assert!(!eligible(s, default), "{s:?} must not splice");
    }
}

#[test]
fn int64_exact_widens_to_the_full_i64_range() {
    let exact = IntRule { int64_exact: true, ..IntRule::default() };
    for s in ["9007199254740992", "-9007199254740992", "9223372036854775807", "-9223372036854775808", "0", "-1"] {
        assert!(eligible(s, exact), "{s:?}");
    }
    for s in ["9223372036854775808", "-9223372036854775809", "18446744073709551615", "18446744073709551616", "99999999999999999999", "-0", "007"] {
        assert!(!eligible(s, exact), "{s:?}");
    }
}

#[test]
fn schema_minimum_and_maximum_apply() {
    let r = IntRule { min: 1, max: 100, int64_exact: false };
    for (s, want) in [("0", false), ("1", true), ("50", true), ("100", true), ("101", false), ("-5", false), ("-0", false)] {
        assert_eq!(eligible(s, r), want, "{s:?}");
    }
    let wide = IntRule { min: i64::MIN, max: i64::MAX, int64_exact: false };
    assert!(!eligible("9007199254740992", wide));
    // a schema range wider than 2^53-1 does not override the safe-integer limit
    let huge = IntRule { min: i64::MIN, max: i64::MAX, int64_exact: false };
    assert!(eligible("9007199254740991", huge));
    // int32 style range
    let int32 = IntRule { min: i64::from(i32::MIN), max: i64::from(i32::MAX), int64_exact: false };
    assert!(eligible("2147483647", int32));
    assert!(!eligible("2147483648", int32));
    assert!(eligible("-2147483648", int32));
    assert!(!eligible("-2147483649", int32));
}

#[test]
fn escaped_token_content_is_never_spliced() {
    for lit in [r#""\u0032\u0035""#, r#""2\u0035""#, r#""\u0032""#, r#""2\/5""#, r#""1\n""#, r#""\\""#, r#""\"1""#, r#""12\u0000""#, r#""1\u0030""#] {
        let body = format!("{{\"limit\":{lit}}}");
        assert_eq!(decide(&cfg(&["/limit"]), body.as_bytes()).outcome, Outcome::NoMatch, "{lit}");
    }
}

#[test]
fn only_string_tokens_are_candidates() {
    for v in ["25", "null", "true", "[]", "{}", "{\"limit\":\"1\"}", "[\"1\"]", "1.5", "-0"] {
        assert_eq!(outcome(&["/limit"], &format!("{{\"limit\":{v}}}")), Outcome::NoMatch, "{v}");
    }
}

#[test]
fn exactly_the_two_quote_bytes_are_removed() {
    let body = r#"{"name":"a","limit":"25","tail":[1,"2"]}"#;
    let d = decide(&cfg(&["/limit"]), body.as_bytes());
    let open = body.find(r#""25""#).unwrap();
    assert_eq!(d.splice_spans(), &[(open, open + 3)]);
    assert_eq!(spliced(&["/limit"], body), r#"{"name":"a","limit":25,"tail":[1,"2"]}"#);
    assert_eq!(length_after_splice(body.len(), d.splice_spans()), body.len() - 2);
}

#[test]
fn several_targets_yield_ascending_spans() {
    let c = cfg(&["/limit", "/a/count", "/n/k1"]);
    let body = r#"{"n":{"k1":"3"},"a":{"count":"2"},"limit":"1"}"#;
    let (d, out) = apply(&c, body.as_bytes());
    assert_eq!(d.outcome, Outcome::Splice);
    assert_eq!(d.splice_spans().len(), 3);
    assert!(d.splice_spans().windows(2).all(|w| w[0].1 < w[1].0));
    assert_eq!(String::from_utf8(out).unwrap(), r#"{"n":{"k1":3},"a":{"count":2},"limit":1}"#);
}

#[test]
fn span_limit_disables_the_transform() {
    let body = br#"{"limit":"1","b":"2"}"#;
    let tight = cfg_ops(&[("/limit", Op::Int(IntRule::default())), ("/b", Op::Int(IntRule::default()))], 1);
    let d = decide(&tight, body);
    assert_eq!(d.outcome, Outcome::Skip(Skip::SpanLimit));
    assert_eq!(d.metrics.span_limit, 1);
    assert!(d.spans.is_empty());
    let loose = cfg_ops(&[("/limit", Op::Int(IntRule::default())), ("/b", Op::Int(IntRule::default()))], 2);
    assert_eq!(decide(&loose, body).outcome, Outcome::Splice);
    // ineligible matches do not count
    let one_ok = br#"{"limit":"1","b":"x"}"#;
    assert_eq!(decide(&tight, one_ok).outcome, Outcome::Splice);
}

#[test]
fn invalid_json_gets_no_transform() {
    for body in [r#"{"limit":"1""#, r#"{"limit":"1"}x"#, r#"{"limit":"1",}"#, r#"{"limit":"1"} {"#, "{\"limit\":\"1\"}\u{feff}"] {
        let d = decide(&cfg(&["/limit"]), body.as_bytes());
        assert!(matches!(d.outcome, Outcome::Skip(Skip::Syntax(_))), "{body}");
        assert!(d.spans.is_empty());
    }
}

#[test]
fn bom_is_a_syntax_error_so_nothing_changes() {
    let d = decide(&cfg(&["/limit"]), b"\xEF\xBB\xBF{\"limit\":\"1\"}");
    assert_eq!(d.outcome, Outcome::Skip(Skip::Syntax(SyntaxClass::Other)));
}

// ---------------------------------------------------------------- candidate #3: chunk boundaries (REQ-TK-01.2)

#[test]
fn candidate_3_every_split_offset_inside_tokens_and_escapes() {
    let c = cfg(&["/limit", "/a/count"]);
    let docs = [
        r#"{"limit":"25"}"#.to_string(),
        r#"{"\u006cimit":"25","a":{"c\u006funt":"7"}}"#.to_string(),
        r#"{"x":"\ud83d\ude00\\\"","limit":"-9007199254740991"}"#.to_string(),
        "{\"é😀\":\"€\",\"limit\":\"0\"}".to_string(),
        r#"{"limit":"1","limit":"2"}"#.to_string(),
        format!("{}{}", "[".repeat(70), "]".repeat(70)),
        r#"{"n":-12.5e+3,"t":true,"f":false,"z":null,"limit":"4"}"#.to_string(),
    ];
    for doc in docs {
        let whole = decide(&c, doc.as_bytes());
        let bytes = doc.as_bytes();
        for cut in 0..=bytes.len() {
            assert_eq!(decide_chunks(&c, bytes, &[cut]), whole, "{doc} split at {cut}");
        }
        assert_eq!(decide_bytewise(&c, bytes), whole, "{doc} bytewise");
        // empty chunks anywhere change nothing
        let mut t = tokenizer::Tokenizer::new(&c);
        for b in bytes {
            t.feed(&[]);
            t.feed(std::slice::from_ref(b));
        }
        assert_eq!(t.finish(), whole);
    }
}

#[test]
fn utf8_sequences_split_across_chunks() {
    let c = cfg(&["/limit"]);
    let body = "{\"é😀€\":\"x\",\"limit\":\"5\"}".as_bytes().to_vec();
    let whole = decide(&c, &body);
    assert_eq!(whole.outcome, Outcome::Splice);
    for cut in 0..=body.len() {
        assert_eq!(decide_chunks(&c, &body, &[cut]), whole);
    }
    // an invalid sequence split anywhere is still invalid
    let bad = b"{\"a\":\"\xe2\x82(\"}".to_vec();
    let whole_bad = decide(&c, &bad);
    assert_eq!(whole_bad.syntax, Err(SyntaxClass::InvalidUtf8));
    for cut in 0..=bad.len() {
        assert_eq!(decide_chunks(&c, &bad, &[cut]), whole_bad);
    }
}

// ---------------------------------------------------------------- candidate #6: framing helper

#[test]
fn candidate_6_new_length_for_content_length() {
    assert_eq!(length_after_splice(100, &[]), 100);
    assert_eq!(length_after_splice(100, &[(3, 6)]), 98);
    assert_eq!(length_after_splice(100, &[(3, 6), (10, 12), (20, 25)]), 94);
    let body = r#"{"limit":"25","b":"7"}"#;
    let c = cfg(&["/limit", "/b"]);
    let (d, out) = apply(&c, body.as_bytes());
    assert_eq!(out.len(), length_after_splice(body.len(), d.splice_spans()));
}

// ---------------------------------------------------------------- bool_from_lexical (REQ-TK-03)

fn bool_cfg() -> Config {
    cfg_ops(&[("/flag", Op::Bool)], 4)
}

#[test]
fn bool_from_lexical_splices_exact_true_and_false() {
    let c = bool_cfg();
    let run = |lit: &str| decide(&c, format!("{{\"flag\":{lit}}}").as_bytes()).outcome;
    assert_eq!(run(r#""true""#), Outcome::Splice);
    assert_eq!(run(r#""false""#), Outcome::Splice);
    for no in [r#""TRUE""#, r#""True""#, r#""tru""#, r#""truee""#, r#""falsee""#, r#""""#, r#""1""#, r#""yes""#, r#"" true""#, r#""true ""#, r#""\u0074rue""#, r#""t""#, r#""f""#, "true", "1", "null"] {
        assert_eq!(run(no), Outcome::NoMatch, "{no}");
    }
    let (_, out) = apply(&c, br#"{"flag":"true","b":"false"}"#);
    assert_eq!(String::from_utf8(out).unwrap(), r#"{"flag":true,"b":"false"}"#);
}

#[test]
fn bool_and_int_targets_coexist() {
    let c = cfg_ops(&[("/limit", Op::Int(IntRule::default())), ("/flag", Op::Bool)], 4);
    let (d, out) = apply(&c, br#"{"flag":"false","limit":"3"}"#);
    assert_eq!(d.splice_spans().len(), 2);
    assert_eq!(String::from_utf8(out).unwrap(), r#"{"flag":false,"limit":3}"#);
    // the wrong lexical form for the declared op is not touched
    let (d, out) = apply(&c, br#"{"flag":"3","limit":"true"}"#);
    assert!(d.spans.is_empty());
    assert_eq!(out, br#"{"flag":"3","limit":"true"}"#);
}

// ---------------------------------------------------------------- compaction (REQ-TK-05)

#[test]
fn compaction_is_in_place_and_exact() {
    let mut buf = br#"{"a":"1","b":"22"}"#.to_vec();
    let spans = [(5, 7), (13, 16)];
    let n = compact_in_place(&mut buf, &spans).unwrap();
    assert_eq!(&buf[..n], br#"{"a":1,"b":22}"#);
    assert_eq!(n, 14);
}

#[test]
fn compaction_without_spans_is_a_no_op() {
    let mut buf = b"abc".to_vec();
    assert_eq!(compact_in_place(&mut buf, &[]), Ok(3));
    assert_eq!(buf, b"abc");
    let mut empty: Vec<u8> = Vec::new();
    assert_eq!(compact_in_place(&mut empty, &[]), Ok(0));
}

#[test]
fn compaction_refuses_bad_spans_and_leaves_the_buffer_alone() {
    let original = br#""a""b""#.to_vec();
    let cases: &[(&[(usize, usize)], CompactError)] = &[
        (&[(2, 1)], CompactError::BadOrder),
        (&[(0, 0)], CompactError::BadOrder),
        (&[(3, 5), (0, 2)], CompactError::BadOrder),
        (&[(0, 2), (2, 5)], CompactError::BadOrder),
        (&[(0, 9)], CompactError::OutOfBounds),
        (&[(9, 12)], CompactError::OutOfBounds),
        (&[(0, 1)], CompactError::NotAQuote),
        (&[(1, 2)], CompactError::NotAQuote),
    ];
    for (spans, want) in cases {
        let mut buf = original.clone();
        assert_eq!(compact_in_place(&mut buf, spans), Err(*want), "{spans:?}");
        assert_eq!(buf, original, "{spans:?}");
    }
    // adjacent but not overlapping spans are fine
    let mut buf = original.clone();
    assert_eq!(compact_in_place(&mut buf, &[(0, 2), (3, 5)]), Ok(2));
    assert_eq!(&buf[..2], b"ab");
}

#[test]
fn normalize_in_place_does_plan_and_splice_together() {
    let c = cfg(&["/limit"]);
    let mut body = br#"{"limit":"25"}"#.to_vec();
    let (d, n) = normalize_in_place(&c, &mut body).unwrap();
    assert_eq!(d.outcome, Outcome::Splice);
    assert_eq!(&body[..n], br#"{"limit":25}"#);
    let mut untouched = br#"{"limit":"007"}"#.to_vec();
    let (d, n) = normalize_in_place(&c, &mut untouched).unwrap();
    assert_eq!(d.outcome, Outcome::NoMatch);
    assert_eq!(&untouched[..n], br#"{"limit":"007"}"#);
}
