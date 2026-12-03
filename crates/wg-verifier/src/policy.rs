//! Versioned policy files under `policy/`: request normalization (I-1), response normalization (I-14)
//! and revocations (§4.5). The format is a TOML subset (`key = value`, integers, booleans, strings and
//! one-line string arrays, `#` comments) so no parser dependency enters the verifier. The SHA-256 of
//! the exact file text goes into the certificate; changes need CODEOWNERS review.

use std::collections::{BTreeMap, BTreeSet};

use crate::error::VerifyError;

#[derive(Debug, Clone, PartialEq, Eq)]
enum Val {
    Int(i64),
    Bool(bool),
    List(Vec<String>),
}

fn bad(m: impl Into<String>) -> VerifyError {
    VerifyError::BadRequest(format!("policy file: {}", m.into()))
}

fn parse_string(s: &str) -> Result<String, VerifyError> {
    let s = s.trim();
    let inner = s.strip_prefix('"').and_then(|r| r.strip_suffix('"')).ok_or_else(|| bad(format!("not a string: {s}")))?;
    if inner.contains('"') || inner.contains('\\') {
        return Err(bad("escapes are not supported in policy strings"));
    }
    Ok(inner.to_string())
}

fn parse_kv(text: &str) -> Result<BTreeMap<String, Val>, VerifyError> {
    let mut out = BTreeMap::new();
    for raw in text.lines() {
        let line = raw.split('#').next().unwrap_or("").trim();
        if line.is_empty() {
            continue;
        }
        let (k, v) = line.split_once('=').ok_or_else(|| bad(format!("not key = value: {line}")))?;
        let (k, v) = (k.trim(), v.trim());
        let val = if let Some(list) = v.strip_prefix('[').and_then(|r| r.strip_suffix(']')) {
            let mut items = Vec::new();
            for part in list.split(',') {
                if !part.trim().is_empty() {
                    items.push(parse_string(part)?);
                }
            }
            Val::List(items)
        } else if v == "true" || v == "false" {
            Val::Bool(v == "true")
        } else {
            Val::Int(v.parse::<i64>().map_err(|_| bad(format!("bad value for {k}")))?)
        };
        if out.insert(k.to_string(), val).is_some() {
            return Err(bad(format!("duplicate key {k}")));
        }
    }
    Ok(out)
}

fn sha(text: &str) -> Result<String, VerifyError> {
    graft_ir::sha256_hex(text.as_bytes()).map_err(|_| VerifyError::BadDigest("empty policy file"))
}

fn take_list(m: &mut BTreeMap<String, Val>, key: &str) -> Result<Vec<String>, VerifyError> {
    match m.remove(key) {
        Some(Val::List(l)) => Ok(l),
        None => Ok(Vec::new()),
        Some(_) => Err(bad(format!("{key} must be a list"))),
    }
}

fn take_version(m: &mut BTreeMap<String, Val>) -> Result<i64, VerifyError> {
    match m.remove("version") {
        Some(Val::Int(v)) if v >= 1 => Ok(v),
        _ => Err(bad("version must be an integer >= 1")),
    }
}

fn no_leftovers(m: &BTreeMap<String, Val>) -> Result<(), VerifyError> {
    match m.keys().next() {
        Some(k) => Err(bad(format!("unknown key {k}"))),
        None => Ok(()),
    }
}

/// Envoy-owned request fields removed before comparing two upstream messages (I-1).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NormalizationPolicy {
    pub version: i64,
    exact: BTreeSet<String>,
    prefixes: Vec<String>,
    pub sha256: String,
}

impl NormalizationPolicy {
    pub fn parse(text: &str) -> Result<NormalizationPolicy, VerifyError> {
        let mut m = parse_kv(text)?;
        let version = take_version(&mut m)?;
        let exact: BTreeSet<String> = take_list(&mut m, "exact")?.into_iter().map(|s| s.to_ascii_lowercase()).collect();
        let prefixes: Vec<String> = take_list(&mut m, "prefixes")?.into_iter().map(|s| s.to_ascii_lowercase()).collect();
        no_leftovers(&m)?;
        if exact.is_empty() && prefixes.is_empty() {
            return Err(bad("normalization policy lists no fields"));
        }
        Ok(NormalizationPolicy { version, exact, prefixes, sha256: sha(text)? })
    }

    pub fn is_volatile(&self, header: &str) -> bool {
        let h = header.to_ascii_lowercase();
        self.exact.contains(&h) || self.prefixes.iter().any(|p| h.starts_with(p.as_str()))
    }

    pub fn exact(&self) -> impl Iterator<Item = &String> {
        self.exact.iter()
    }

    pub fn prefixes(&self) -> &[String] {
        &self.prefixes
    }
}

/// Volatile response fields (I-14). `derive_from_spec` adds fields the spec marks `readOnly`, or with
/// format `date-time` or `uuid`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResponsePolicy {
    pub version: i64,
    pub fields: BTreeSet<String>,
    pub derive_from_spec: bool,
    pub sha256: String,
}

impl ResponsePolicy {
    pub fn parse(text: &str) -> Result<ResponsePolicy, VerifyError> {
        let mut m = parse_kv(text)?;
        let version = take_version(&mut m)?;
        let fields: BTreeSet<String> = take_list(&mut m, "fields")?.into_iter().collect();
        let derive = match m.remove("derive_from_spec") {
            Some(Val::Bool(b)) => b,
            None => true,
            Some(_) => return Err(bad("derive_from_spec must be a boolean")),
        };
        no_leftovers(&m)?;
        Ok(ResponsePolicy { version, fields, derive_from_spec: derive, sha256: sha(text)? })
    }
}

/// Revoked interpreters, by `module_sha256` or `interpreter_cert_sha256` (§4.5).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Revocations {
    revoked: BTreeSet<String>,
}

impl Revocations {
    pub fn parse(text: &str) -> Result<Revocations, VerifyError> {
        let mut m = parse_kv(text)?;
        let _ = take_version(&mut m)?;
        let revoked: BTreeSet<String> = take_list(&mut m, "revoked")?.into_iter().map(|s| s.to_ascii_lowercase()).collect();
        no_leftovers(&m)?;
        Ok(Revocations { revoked })
    }

    pub fn contains(&self, digest: &str) -> bool {
        self.revoked.contains(&digest.to_ascii_lowercase())
    }

    pub fn insert(&mut self, digest: &str) {
        self.revoked.insert(digest.to_ascii_lowercase());
    }

    pub fn iter(&self) -> impl Iterator<Item = &String> {
        self.revoked.iter()
    }
}

/// Shipped defaults, identical to the files in `policy/` (a test checks they stay in sync).
pub const DEFAULT_NORMALIZATION: &str = include_str!("../../../policy/normalization.toml");
pub const DEFAULT_RESPONSE_NORMALIZATION: &str = include_str!("../../../policy/response-normalization.toml");
pub const DEFAULT_REVOCATIONS: &str = include_str!("../../../policy/revocations.toml");
