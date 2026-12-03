//! RFC 8785 (JCS) serializer for IR values (REQ-IR-02).
//!
//! Object members sort by UTF-16 code units. Strings use the ECMAScript
//! `JSON.stringify` escapes. Numbers: the IR carries integers only, so this
//! serializer accepts integers with |n| <= 2^53 - 1 (an integral float such as
//! `1.0` prints as `1`; `-0` prints as `0`) and rejects every other number
//! rather than guess at ES6 float formatting.

use serde_json::{Number, Value};

use crate::error::IrError;

const MAX_SAFE_INTEGER: u64 = 9_007_199_254_740_991;
const MAX_DEPTH: u16 = 64;

fn err(msg: &str) -> IrError {
    IrError::Canonical(msg.to_string())
}

/// Serialize `v` in RFC 8785 canonical form.
pub fn to_jcs(v: &Value) -> Result<Vec<u8>, IrError> {
    let mut out = Vec::new();
    write_value(v, &mut out, 0)?;
    Ok(out)
}

fn write_value(v: &Value, out: &mut Vec<u8>, depth: u16) -> Result<(), IrError> {
    if depth > MAX_DEPTH {
        return Err(err("value nested too deeply"));
    }
    match v {
        Value::Null => out.extend_from_slice(b"null"),
        Value::Bool(true) => out.extend_from_slice(b"true"),
        Value::Bool(false) => out.extend_from_slice(b"false"),
        Value::Number(n) => write_number(n, out)?,
        Value::String(s) => write_string(s, out)?,
        Value::Array(items) => {
            out.push(b'[');
            for (i, item) in items.iter().enumerate() {
                if i > 0 {
                    out.push(b',');
                }
                write_value(item, out, depth.saturating_add(1))?;
            }
            out.push(b']');
        }
        Value::Object(map) => {
            let mut keys: Vec<&String> = map.keys().collect();
            keys.sort_by(|a, b| a.encode_utf16().cmp(b.encode_utf16()));
            out.push(b'{');
            for (i, key) in keys.into_iter().enumerate() {
                if i > 0 {
                    out.push(b',');
                }
                write_string(key, out)?;
                out.push(b':');
                if let Some(member) = map.get(key) {
                    write_value(member, out, depth.saturating_add(1))?;
                }
            }
            out.push(b'}');
        }
    }
    Ok(())
}

fn write_number(n: &Number, out: &mut Vec<u8>) -> Result<(), IrError> {
    if let Some(i) = n.as_i64() {
        if i.unsigned_abs() > MAX_SAFE_INTEGER {
            return Err(err("integer outside the IEEE-754 safe range"));
        }
        out.extend_from_slice(i.to_string().as_bytes());
        return Ok(());
    }
    if let Some(u) = n.as_u64() {
        if u > MAX_SAFE_INTEGER {
            return Err(err("integer outside the IEEE-754 safe range"));
        }
        out.extend_from_slice(u.to_string().as_bytes());
        return Ok(());
    }
    match n.as_f64() {
        Some(f) if f.is_finite() && f.fract() == 0.0 && f.abs() <= MAX_SAFE_INTEGER as f64 => {
            let i = f as i64; // exact: |f| <= 2^53 - 1; -0.0 becomes 0
            out.extend_from_slice(i.to_string().as_bytes());
            Ok(())
        }
        _ => Err(err("non-integer numbers are not supported in IR canonical form")),
    }
}

fn hex_digit(n: u32) -> Result<char, IrError> {
    char::from_digit(n, 16).ok_or_else(|| err("hex digit out of range"))
}

fn write_string(s: &str, out: &mut Vec<u8>) -> Result<(), IrError> {
    out.push(b'"');
    let mut buf = [0u8; 4];
    for c in s.chars() {
        match c {
            '"' => out.extend_from_slice(b"\\\""),
            '\\' => out.extend_from_slice(b"\\\\"),
            '\u{8}' => out.extend_from_slice(b"\\b"),
            '\u{9}' => out.extend_from_slice(b"\\t"),
            '\u{a}' => out.extend_from_slice(b"\\n"),
            '\u{c}' => out.extend_from_slice(b"\\f"),
            '\u{d}' => out.extend_from_slice(b"\\r"),
            c if (c as u32) < 0x20 => {
                let code = c as u32;
                out.extend_from_slice(b"\\u00");
                out.push(hex_digit(code / 16)? as u8);
                out.push(hex_digit(code % 16)? as u8);
            }
            c => out.extend_from_slice(c.encode_utf8(&mut buf).as_bytes()),
        }
    }
    out.push(b'"');
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn s(v: &Value) -> String {
        String::from_utf8(to_jcs(v).unwrap()).unwrap()
    }

    #[test]
    fn sorts_members_and_drops_whitespace() {
        assert_eq!(s(&json!({"b": 1, "a": [true, null, "x"], "": {}})), r#"{"":{},"a":[true,null,"x"],"b":1}"#);
    }

    #[test]
    fn sorts_by_utf16_code_units() {
        // RFC 8785 section 3.2.3: U+1F600 (surrogates D83D DE00) sorts before U+FF5E.
        assert_eq!(s(&json!({"\u{ff5e}": 1, "\u{1F600}": 2})), "{\"\u{1F600}\":2,\"\u{ff5e}\":1}");
        assert_eq!(s(&json!({"\u{e9}": 1, "z": 2, "A": 3})), "{\"A\":3,\"z\":2,\"\u{e9}\":1}");
    }

    #[test]
    fn string_escapes() {
        assert_eq!(
            s(&json!("a\"b\\c\u{8}\u{9}\u{a}\u{c}\u{d}\u{1}\u{1f}\u{7f}\u{2028}/")),
            "\"a\\\"b\\\\c\\b\\t\\n\\f\\r\\u0001\\u001f\u{7f}\u{2028}/\""
        );
    }

    #[test]
    fn integers() {
        assert_eq!(s(&json!([0, -1, 9007199254740991u64, -9007199254740991i64])), "[0,-1,9007199254740991,-9007199254740991]");
        let from_text: Value = serde_json::from_str("[1.0, -0.0, 2e3]").unwrap();
        assert_eq!(s(&from_text), "[1,0,2000]");
    }

    #[test]
    fn rejects_unsupported_numbers() {
        for bad in ["9007199254740992", "-9007199254740992", "1.5", "1e300"] {
            let v: Value = serde_json::from_str(bad).unwrap();
            assert_eq!(to_jcs(&v).unwrap_err().code(), "IR_JCS", "{bad}");
        }
    }

    #[test]
    fn depth_is_bounded() {
        let mut v = json!(1);
        for _ in 0..100 {
            v = json!([v]);
        }
        assert!(to_jcs(&v).is_err());
    }
}
