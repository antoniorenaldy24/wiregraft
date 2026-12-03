//! Ledger (design §8.5, REQ-CT-07.1, REQ-CT-13): append-only, hash-chained, signed with the ledger key,
//! state transitions only. The ledger key is distinct from every verifier key.

use std::fs::OpenOptions;
use std::io::Write;
use std::path::{Path, PathBuf};

use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use ed25519_dalek::{Signature, Signer, SigningKey, Verifier, VerifyingKey};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use wg_verifier::dsse::{self, Envelope};

use crate::canon::{canonical, sha256_hex};
use crate::certs::VerifierAllowlist;

/// Where Docker puts secrets inside a container.
pub const SECRET_DIR: &str = "/run/secrets";
/// Ledger data is limited so the signed log cannot carry bulk or raw bytes.
pub const MAX_DATA_BYTES: usize = 2048;
const SIG_DOMAIN: &[u8] = b"wiregraft-ledger-v1\n";

/// The ledger key (D3a only). Never printed, never read from the environment.
pub struct LedgerKey {
    key: SigningKey,
    keyid: String,
}

impl std::fmt::Debug for LedgerKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LedgerKey").field("keyid", &self.keyid).field("key", &"<redacted>").finish()
    }
}

impl LedgerKey {
    pub fn from_seed(seed: [u8; 32], keyid: &str) -> LedgerKey {
        LedgerKey { key: SigningKey::from_bytes(&seed), keyid: keyid.to_string() }
    }

    /// Load the key from a secret file (32 raw bytes or 64 hex characters). `require_secret_dir` is true
    /// in the container.
    pub fn from_secret_file(path: &Path, keyid: &str, require_secret_dir: bool) -> Result<LedgerKey, String> {
        if keyid.is_empty() {
            return Err("ledger key id is empty".into());
        }
        if require_secret_dir && !path.starts_with(SECRET_DIR) {
            return Err(format!("the ledger key must be a Docker secret under {SECRET_DIR}"));
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let meta = std::fs::metadata(path).map_err(|e| format!("cannot read the ledger key: {e}"))?;
            if meta.permissions().mode() & 0o077 != 0 {
                return Err("the ledger key file must not be accessible to group or others".into());
            }
        }
        let bytes = std::fs::read(path).map_err(|e| format!("cannot read the ledger key: {e}"))?;
        let seed = if bytes.len() == 32 {
            <[u8; 32]>::try_from(bytes.as_slice()).map_err(|_| "bad key length".to_string())?
        } else {
            let hex = std::str::from_utf8(&bytes).map_err(|_| "the ledger key is not hex".to_string())?.trim();
            if hex.len() != 64 {
                return Err("the ledger key must be 32 raw bytes or 64 hex characters".into());
            }
            let mut out = [0u8; 32];
            for (i, slot) in out.iter_mut().enumerate() {
                let pair = hex.get(i * 2..i * 2 + 2).ok_or("bad hex")?;
                *slot = u8::from_str_radix(pair, 16).map_err(|_| "bad hex".to_string())?;
            }
            out
        };
        Ok(LedgerKey { key: SigningKey::from_bytes(&seed), keyid: keyid.to_string() })
    }

    pub fn keyid(&self) -> &str {
        &self.keyid
    }

    pub fn verifying_key(&self) -> VerifyingKey {
        self.key.verifying_key()
    }

    /// REQ-CT-13: the ledger key must not be a verifier key (by key or by key id).
    pub fn check_distinct(&self, allow: &VerifierAllowlist) -> Result<(), String> {
        if allow.contains_key(&self.verifying_key()) {
            return Err("the ledger key equals a verifier key; the two keys must differ".into());
        }
        if allow.keys.iter().any(|(k, _)| k == &self.keyid) {
            return Err("the ledger key id is also a verifier key id".into());
        }
        Ok(())
    }

    pub fn sign_dsse(&self, payload_type: &str, payload_jcs: &[u8]) -> Envelope {
        dsse::sign(payload_type, payload_jcs, &self.keyid, &self.key)
    }

    fn sign_entry(&self, hash_hex: &str) -> String {
        let mut msg = SIG_DOMAIN.to_vec();
        msg.extend_from_slice(hash_hex.as_bytes());
        STANDARD.encode(self.key.sign(&msg).to_bytes())
    }
}

/// The only things the ledger records (§8.5).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum Transition {
    Certify,
    A1,
    ObserveStart,
    ObserveStop,
    Promotion,
    A2,
    Enforce,
    Ungraft,
    Retire,
    Expire,
    Revoke,
    BreakerTrip,
    RePush,
}

impl Transition {
    pub const ALL: [Transition; 13] = [
        Transition::Certify,
        Transition::A1,
        Transition::ObserveStart,
        Transition::ObserveStop,
        Transition::Promotion,
        Transition::A2,
        Transition::Enforce,
        Transition::Ungraft,
        Transition::Retire,
        Transition::Expire,
        Transition::Revoke,
        Transition::BreakerTrip,
        Transition::RePush,
    ];
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Entry {
    pub seq: u64,
    pub ts: String,
    pub prev: String,
    pub transition: Transition,
    pub graft_id: Option<String>,
    pub data: Value,
    pub hash: String,
    pub keyid: String,
    pub sig: String,
}

/// The `prev` of the first entry.
pub const GENESIS: &str = "0000000000000000000000000000000000000000000000000000000000000000";

fn body(seq: u64, ts: &str, prev: &str, t: Transition, graft_id: &Option<String>, data: &Value) -> Result<Vec<u8>, String> {
    canonical(&json!({"seq": seq, "ts": ts, "prev": prev, "transition": t, "graft_id": graft_id, "data": data}))
}

pub struct Ledger {
    key: LedgerKey,
    entries: Vec<Entry>,
    file: Option<PathBuf>,
}

impl std::fmt::Debug for Ledger {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Ledger").field("entries", &self.entries.len()).field("file", &self.file).finish()
    }
}

impl Ledger {
    pub fn new(key: LedgerKey) -> Ledger {
        Ledger { key, entries: Vec::new(), file: None }
    }

    /// Append-only JSON Lines file. Existing entries are loaded and the chain is verified first.
    pub fn with_file(key: LedgerKey, path: &Path) -> Result<Ledger, String> {
        let mut entries = Vec::new();
        if path.exists() {
            let text = std::fs::read_to_string(path).map_err(|e| format!("ledger: {e}"))?;
            for line in text.lines().filter(|l| !l.trim().is_empty()) {
                entries.push(serde_json::from_str::<Entry>(line).map_err(|e| format!("ledger line: {e}"))?);
            }
            verify_chain(&entries, key.keyid(), &key.verifying_key())?;
        }
        Ok(Ledger { key, entries, file: Some(path.to_path_buf()) })
    }

    pub fn key(&self) -> &LedgerKey {
        &self.key
    }

    pub fn entries(&self) -> &[Entry] {
        &self.entries
    }

    pub fn head(&self) -> &str {
        self.entries.last().map(|e| e.hash.as_str()).unwrap_or(GENESIS)
    }

    pub fn append(&mut self, ts: &str, transition: Transition, graft_id: Option<&str>, data: Value) -> Result<&Entry, String> {
        let data_len = canonical(&data)?.len();
        if data_len > MAX_DATA_BYTES {
            return Err(format!("ledger data is {data_len} bytes, at most {MAX_DATA_BYTES}"));
        }
        let seq = self.entries.len() as u64;
        let prev = self.head().to_string();
        let gid = graft_id.map(str::to_string);
        let hash = sha256_hex(&body(seq, ts, &prev, transition, &gid, &data)?);
        let sig = self.key.sign_entry(&hash);
        let e = Entry { seq, ts: ts.to_string(), prev, transition, graft_id: gid, data, hash, keyid: self.key.keyid.clone(), sig };
        if let Some(path) = &self.file {
            let line = serde_json::to_string(&e).map_err(|x| x.to_string())?;
            let mut f = OpenOptions::new().create(true).append(true).open(path).map_err(|x| format!("ledger: {x}"))?;
            writeln!(f, "{line}").and_then(|_| f.sync_data()).map_err(|x| format!("ledger: {x}"))?;
        }
        self.entries.push(e);
        self.entries.last().ok_or_else(|| "ledger append".to_string())
    }
}

/// Verify sequence numbers, the hash chain and every signature.
pub fn verify_chain(entries: &[Entry], keyid: &str, key: &VerifyingKey) -> Result<(), String> {
    let mut prev = GENESIS.to_string();
    for (i, e) in entries.iter().enumerate() {
        if e.seq != i as u64 {
            return Err(format!("entry {i}: sequence number {}", e.seq));
        }
        if e.prev != prev {
            return Err(format!("entry {i}: broken chain"));
        }
        let h = sha256_hex(&body(e.seq, &e.ts, &e.prev, e.transition, &e.graft_id, &e.data)?);
        if h != e.hash {
            return Err(format!("entry {i}: hash does not match its content"));
        }
        if e.keyid != keyid {
            return Err(format!("entry {i}: signed by {}", e.keyid));
        }
        let raw = STANDARD.decode(&e.sig).map_err(|_| format!("entry {i}: sig is not base64"))?;
        let arr = <[u8; 64]>::try_from(raw.as_slice()).map_err(|_| format!("entry {i}: sig length"))?;
        let mut msg = SIG_DOMAIN.to_vec();
        msg.extend_from_slice(e.hash.as_bytes());
        key.verify(&msg, &Signature::from_bytes(&arr)).map_err(|_| format!("entry {i}: bad signature"))?;
        prev = e.hash.clone();
    }
    Ok(())
}
