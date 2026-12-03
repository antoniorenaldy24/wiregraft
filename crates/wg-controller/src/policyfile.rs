//! `policy/approvers.toml` and `policy/revocations.toml` (§4.4, §4.5). Both change only through
//! human-reviewed PRs (CODEOWNERS). The format is a TOML subset: `key = value` with strings, integers,
//! booleans and one-line string arrays, `[[table]]` arrays of tables, and `#` comments.

use std::collections::{BTreeMap, BTreeSet};

use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use ed25519_dalek::VerifyingKey;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Val {
    Str(String),
    Int(i64),
    Bool(bool),
    List(Vec<String>),
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Doc {
    pub top: BTreeMap<String, Val>,
    pub tables: BTreeMap<String, Vec<BTreeMap<String, Val>>>,
}

fn parse_str(s: &str) -> Result<String, String> {
    let inner = s.trim().strip_prefix('"').and_then(|r| r.strip_suffix('"')).ok_or_else(|| format!("not a string: {s}"))?;
    if inner.contains('"') || inner.contains('\\') {
        return Err("escapes are not supported in policy strings".into());
    }
    Ok(inner.to_string())
}

fn strip_comment(line: &str) -> &str {
    // `#` outside a string starts a comment.
    let mut in_str = false;
    for (i, c) in line.char_indices() {
        match c {
            '"' => in_str = !in_str,
            '#' if !in_str => return line.get(..i).unwrap_or(""),
            _ => {}
        }
    }
    line
}

pub fn parse(text: &str) -> Result<Doc, String> {
    let mut doc = Doc::default();
    let mut current: Option<String> = None;
    for raw in text.lines() {
        let line = strip_comment(raw).trim();
        if line.is_empty() {
            continue;
        }
        if let Some(name) = line.strip_prefix("[[").and_then(|r| r.strip_suffix("]]")) {
            let name = name.trim().to_string();
            if name.is_empty() || !name.bytes().all(|b| b.is_ascii_lowercase() || b == b'_') {
                return Err(format!("bad table name {name}"));
            }
            doc.tables.entry(name.clone()).or_default().push(BTreeMap::new());
            current = Some(name);
            continue;
        }
        let (k, v) = line.split_once('=').ok_or_else(|| format!("not key = value: {line}"))?;
        let (k, v) = (k.trim(), v.trim());
        if k.is_empty() || !k.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_') {
            return Err(format!("bad key {k}"));
        }
        let val = if let Some(list) = v.strip_prefix('[').and_then(|r| r.strip_suffix(']')) {
            let mut items = Vec::new();
            for part in list.split(',') {
                if !part.trim().is_empty() {
                    items.push(parse_str(part)?);
                }
            }
            Val::List(items)
        } else if v.starts_with('"') {
            Val::Str(parse_str(v)?)
        } else if v == "true" || v == "false" {
            Val::Bool(v == "true")
        } else {
            Val::Int(v.parse::<i64>().map_err(|_| format!("bad value for {k}"))?)
        };
        let map = match &current {
            None => &mut doc.top,
            Some(t) => doc.tables.get_mut(t).and_then(|v| v.last_mut()).ok_or("table vanished")?,
        };
        if map.insert(k.to_string(), val).is_some() {
            return Err(format!("duplicate key {k}"));
        }
    }
    Ok(doc)
}

fn version(doc: &Doc) -> Result<i64, String> {
    match doc.top.get("version") {
        Some(Val::Int(v)) if *v >= 1 => Ok(*v),
        _ => Err("version must be an integer >= 1".into()),
    }
}

fn list(m: &BTreeMap<String, Val>, k: &str) -> Result<Vec<String>, String> {
    match m.get(k) {
        None => Ok(Vec::new()),
        Some(Val::List(l)) => Ok(l.clone()),
        Some(_) => Err(format!("{k} must be a list of strings")),
    }
}

fn string(m: &BTreeMap<String, Val>, k: &str) -> Result<String, String> {
    match m.get(k) {
        Some(Val::Str(s)) if !s.is_empty() => Ok(s.clone()),
        _ => Err(format!("{k} must be a non-empty string")),
    }
}

fn only(m: &BTreeMap<String, Val>, allowed: &[&str], what: &str) -> Result<(), String> {
    match m.keys().find(|k| !allowed.contains(&k.as_str())) {
        Some(k) => Err(format!("unknown key {k} in {what}")),
        None => Ok(()),
    }
}

/// An audience pattern: exact, or a prefix ending in `*`.
pub fn audience_matches(pattern: &str, audience: &str) -> bool {
    match pattern.strip_suffix('*') {
        Some(prefix) => audience.starts_with(prefix) && audience.len() > prefix.len(),
        None => pattern == audience,
    }
}

#[derive(Debug, Clone)]
pub struct KeyedApprover {
    pub approver_id: String,
    pub keyid: String,
    pub public_key: VerifyingKey,
    pub audiences: Vec<String>,
}

/// The approver registry (§4.4). The shipped file lists no keyed approvers: `make demo` registers an
/// ephemeral key at start-up, and production keys are added by reviewed PR.
#[derive(Debug, Clone, Default)]
pub struct Approvers {
    pub keyed: Vec<KeyedApprover>,
    /// Classes this deployment accepts at all (`keyed`, `sandbox_demo`, `auto_demo`).
    pub classes: BTreeSet<String>,
}

impl Approvers {
    pub fn parse(text: &str) -> Result<Approvers, String> {
        let doc = parse(text)?;
        version(&doc)?;
        only(&doc.top, &["version", "classes"], "approvers.toml")?;
        if let Some(t) = doc.tables.keys().find(|t| t.as_str() != "keyed") {
            return Err(format!("unknown table {t}"));
        }
        let classes: BTreeSet<String> = list(&doc.top, "classes")?.into_iter().collect();
        if let Some(c) = classes.iter().find(|c| !matches!(c.as_str(), "keyed" | "sandbox_demo" | "auto_demo")) {
            return Err(format!("unknown approver class {c}"));
        }
        let mut keyed = Vec::new();
        for t in doc.tables.get("keyed").map(Vec::as_slice).unwrap_or(&[]) {
            only(t, &["approver_id", "keyid", "public_key", "audiences"], "[[keyed]]")?;
            let pk = STANDARD.decode(string(t, "public_key")?).map_err(|_| "public_key is not base64".to_string())?;
            let arr = <[u8; 32]>::try_from(pk.as_slice()).map_err(|_| "public_key must be 32 bytes".to_string())?;
            let public_key = VerifyingKey::from_bytes(&arr).map_err(|e| format!("bad public key: {e}"))?;
            let audiences = list(t, "audiences")?;
            if audiences.is_empty() {
                return Err("a keyed approver needs at least one audience".into());
            }
            keyed.push(KeyedApprover { approver_id: string(t, "approver_id")?, keyid: string(t, "keyid")?, public_key, audiences });
        }
        let ids: BTreeSet<&str> = keyed.iter().map(|k| k.approver_id.as_str()).collect();
        let kids: BTreeSet<&str> = keyed.iter().map(|k| k.keyid.as_str()).collect();
        if ids.len() != keyed.len() || kids.len() != keyed.len() {
            return Err("duplicate approver_id or keyid".into());
        }
        Ok(Approvers { keyed, classes })
    }

    pub fn by_keyid(&self, keyid: &str) -> Option<&KeyedApprover> {
        self.keyed.iter().find(|k| k.keyid == keyid)
    }

    /// The amendment registry `tier()` consults: keyed approvers sign A2 schema amendments.
    pub fn amendment_registry(&self) -> graft_ir::Ed25519Registry {
        let mut r = graft_ir::Ed25519Registry::new();
        for k in &self.keyed {
            // A key that VerifyingKey accepted is accepted here too.
            let _ = r.insert(&k.approver_id, &k.public_key.to_bytes());
        }
        r
    }

    pub fn add_keyed(&mut self, k: KeyedApprover) {
        self.keyed.retain(|x| x.approver_id != k.approver_id && x.keyid != k.keyid);
        self.keyed.push(k);
    }
}

/// `policy/revocations.toml`. `revoked` entries are lowercase SHA-256 digests of modules or interpreter
/// certificates, `keyid:<id>` for signing key ids, or `approver:<id>` for approvers. The verifier reads
/// the same list and matches digests only, so the prefixed entries do not disturb it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Revocations {
    pub digests: BTreeSet<String>,
    pub key_ids: BTreeSet<String>,
    pub approvers: BTreeSet<String>,
    /// SHA-256 of the file text this was parsed from.
    pub source_sha256: String,
}

impl Revocations {
    pub fn parse(text: &str) -> Result<Revocations, String> {
        let doc = parse(text)?;
        version(&doc)?;
        only(&doc.top, &["version", "revoked"], "revocations.toml")?;
        if !doc.tables.is_empty() {
            return Err("revocations.toml has no tables".into());
        }
        let mut r = Revocations { source_sha256: crate::canon::sha256_hex(text.as_bytes()), ..Default::default() };
        for e in list(&doc.top, "revoked")? {
            if let Some(k) = e.strip_prefix("keyid:") {
                r.key_ids.insert(k.to_string());
            } else if let Some(a) = e.strip_prefix("approver:") {
                r.approvers.insert(a.to_string());
            } else if e.len() == 64 && e.bytes().all(|b| b.is_ascii_hexdigit()) {
                r.digests.insert(e.to_ascii_lowercase());
            } else {
                return Err(format!("revoked entry {e:?} is neither a digest, keyid:<id> nor approver:<id>"));
            }
        }
        Ok(r)
    }

    pub fn digest(&self, d: &str) -> bool {
        self.digests.contains(&d.to_ascii_lowercase())
    }
}

pub const DEFAULT_APPROVERS: &str = include_str!("../../../policy/approvers.toml");
pub const DEFAULT_REVOCATIONS: &str = include_str!("../../../policy/revocations.toml");
