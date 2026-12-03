//! Canonical JSON (RFC 8785 member order, no whitespace) and SHA-256 helpers.
//!
//! `graft_ir::to_jcs` accepts IR integers only and nests at most 64 deep; Envoy config dumps carry
//! decimals and nest deeper, so the controller has its own serializer for hashing them. Integers print
//! exactly; other finite numbers print in Rust's shortest round-trip form for 1e-6 <= |x| < 1e21,
//! which equals the ECMAScript form there. Anything else is refused instead of guessed.

use serde_json::Value;
use sha2::{Digest, Sha256};

pub const MAX_DEPTH: u32 = 256;

pub fn sha256_hex(bytes: &[u8]) -> String {
    let d = Sha256::digest(bytes);
    d.iter().map(|b| format!("{b:02x}")).collect()
}

fn write_string(s: &str, out: &mut Vec<u8>) {
    out.push(b'"');
    for c in s.chars() {
        match c {
            '"' => out.extend_from_slice(b"\\\""),
            '\\' => out.extend_from_slice(b"\\\\"),
            '\u{8}' => out.extend_from_slice(b"\\b"),
            '\u{9}' => out.extend_from_slice(b"\\t"),
            '\u{a}' => out.extend_from_slice(b"\\n"),
            '\u{c}' => out.extend_from_slice(b"\\f"),
            '\u{d}' => out.extend_from_slice(b"\\r"),
            c if (c as u32) < 0x20 => out.extend_from_slice(format!("\\u{:04x}", c as u32).as_bytes()),
            c => {
                let mut buf = [0u8; 4];
                out.extend_from_slice(c.encode_utf8(&mut buf).as_bytes());
            }
        }
    }
    out.push(b'"');
}

fn write(v: &Value, out: &mut Vec<u8>, depth: u32) -> Result<(), String> {
    if depth > MAX_DEPTH {
        return Err("value nested too deeply".into());
    }
    match v {
        Value::Null => out.extend_from_slice(b"null"),
        Value::Bool(b) => out.extend_from_slice(if *b { b"true" } else { b"false" }),
        Value::String(s) => write_string(s, out),
        Value::Number(n) => {
            if let Some(i) = n.as_i64() {
                out.extend_from_slice(i.to_string().as_bytes());
            } else if let Some(u) = n.as_u64() {
                out.extend_from_slice(u.to_string().as_bytes());
            } else {
                let f = n.as_f64().filter(|f| f.is_finite()).ok_or("non-finite number")?;
                if f == 0.0 {
                    out.push(b'0');
                } else if f.fract() == 0.0 && f.abs() < 9.007_199_254_740_992e15 {
                    out.extend_from_slice(format!("{}", f as i64).as_bytes());
                } else if f.abs() >= 1e-6 && f.abs() < 1e21 {
                    out.extend_from_slice(format!("{f}").as_bytes());
                } else {
                    return Err("number outside the supported canonical range".into());
                }
            }
        }
        Value::Array(a) => {
            out.push(b'[');
            for (i, x) in a.iter().enumerate() {
                if i > 0 {
                    out.push(b',');
                }
                write(x, out, depth + 1)?;
            }
            out.push(b']');
        }
        Value::Object(m) => {
            let mut keys: Vec<&String> = m.keys().collect();
            keys.sort_by(|a, b| a.encode_utf16().cmp(b.encode_utf16()));
            out.push(b'{');
            for (i, k) in keys.into_iter().enumerate() {
                if i > 0 {
                    out.push(b',');
                }
                write_string(k, out);
                out.push(b':');
                if let Some(x) = m.get(k) {
                    write(x, out, depth + 1)?;
                }
            }
            out.push(b'}');
        }
    }
    Ok(())
}

pub fn canonical(v: &Value) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    write(v, &mut out, 0)?;
    Ok(out)
}

pub fn canonical_sha256(v: &Value) -> Result<String, String> {
    let bytes = canonical(v)?;
    if bytes.is_empty() {
        return Err("empty canonical form".into());
    }
    Ok(sha256_hex(&bytes))
}

/// Lowercase hex SHA-256 that is not the empty-input digest.
pub fn is_hex64(s: &str) -> bool {
    wg_verifier::interp::is_hex64(s)
}

/// 128 random bits as 32 lowercase hex characters.
pub fn random_hex16() -> Result<String, String> {
    let mut b = [0u8; 16];
    getrandom::getrandom(&mut b).map_err(|e| format!("no CSPRNG: {e}"))?;
    Ok(b.iter().map(|x| format!("{x:02x}")).collect())
}
