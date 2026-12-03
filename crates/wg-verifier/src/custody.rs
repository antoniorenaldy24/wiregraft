//! Key custody (REQ-V-12, GO-9): the verifier signing key lives only in a secret file on tmpfs inside D2.
//! It is never read from an environment variable, never printed, and never leaves this struct.

use std::path::Path;

use ed25519_dalek::{SigningKey, VerifyingKey};

use crate::error::VerifyError;

/// Where Docker puts secrets inside a container.
pub const SECRET_DIR: &str = "/run/secrets";
/// The tmpfs the compose file mounts for a key provisioned at start-up.
pub const SECRET_TMPFS_DIR: &str = "/dev/shm/wg";

pub struct Custody {
    key: SigningKey,
    keyid: String,
}

// Never print key material, even by accident in a log line.
impl std::fmt::Debug for Custody {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Custody").field("keyid", &self.keyid).field("key", &"<redacted>").finish()
    }
}

fn decode_key(text: &[u8]) -> Result<[u8; 32], VerifyError> {
    let bad = || VerifyError::Custody("the key file must hold exactly 32 raw bytes or 64 hex characters".into());
    if text.len() == 32 {
        return <[u8; 32]>::try_from(text).map_err(|_| bad());
    }
    let hex = std::str::from_utf8(text).map_err(|_| bad())?.trim();
    if hex.len() != 64 || !hex.is_ascii() {
        return Err(bad());
    }
    let mut out = [0u8; 32];
    for (i, slot) in out.iter_mut().enumerate() {
        let pair = hex.get(i * 2..i * 2 + 2).ok_or_else(bad)?;
        *slot = u8::from_str_radix(pair, 16).map_err(|_| bad())?;
    }
    Ok(out)
}

/// Environment variables that look like they carry a signing key (64 hex characters or 44 base64 characters
/// of 32 bytes). The verifier refuses to start if any is present: a key in the environment is visible to
/// `docker inspect` and child processes.
pub fn env_leaks_a_key(vars: &[(String, String)]) -> Vec<String> {
    vars.iter()
        .filter(|(name, value)| {
            let v = value.trim();
            let hex = v.len() == 64 && v.bytes().all(|b| b.is_ascii_hexdigit());
            let b64 = v.len() == 44 && v.ends_with('=') && v.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'/' | b'='));
            let named = {
                let n = name.to_ascii_uppercase();
                n.contains("KEY") || n.contains("SECRET") || n.contains("SEED") || n.contains("TOKEN")
            };
            (hex || b64) && named
        })
        .map(|(name, _)| name.clone())
        .collect()
}

impl Custody {
    /// Load the key from a secret file. `require_secret_dir` is true in the container; tests pass false.
    pub fn from_secret_file(path: &Path, keyid: &str, require_secret_dir: bool) -> Result<Custody, VerifyError> {
        if keyid.is_empty() {
            return Err(VerifyError::Custody("key id is empty".into()));
        }
        if require_secret_dir && !(path.starts_with(SECRET_DIR) || path.starts_with(SECRET_TMPFS_DIR)) {
            return Err(VerifyError::Custody(format!("the key must be a Docker secret under {SECRET_DIR} or on the tmpfs {SECRET_TMPFS_DIR}")));
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let meta = std::fs::metadata(path).map_err(|e| VerifyError::Custody(format!("cannot read the key file: {e}")))?;
            if meta.permissions().mode() & 0o077 != 0 {
                return Err(VerifyError::Custody("the key file must not be accessible to group or others".into()));
            }
        }
        let bytes = std::fs::read(path).map_err(|e| VerifyError::Custody(format!("cannot read the key file: {e}")))?;
        let seed = decode_key(&bytes)?;
        Ok(Custody { key: SigningKey::from_bytes(&seed), keyid: keyid.to_string() })
    }

    /// For tests and for tools that already hold a key in memory (never read from the environment).
    pub fn from_seed(seed: [u8; 32], keyid: &str) -> Custody {
        Custody { key: SigningKey::from_bytes(&seed), keyid: keyid.to_string() }
    }

    pub fn keyid(&self) -> &str {
        &self.keyid
    }

    pub fn verifying_key(&self) -> VerifyingKey {
        self.key.verifying_key()
    }

    pub(crate) fn signing_key(&self) -> &SigningKey {
        &self.key
    }
}
