//! DSSE envelopes (REQ-V-08, REQ-V-05). The payload is the Base64 of the JCS-serialized JSON; the signature is
//! Ed25519 over the DSSE pre-authentication encoding `DSSEv1 <len type> <type> <len body> <body>`.

use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use ed25519_dalek::{Signature, Signer, SigningKey, Verifier, VerifyingKey};
use serde_json::{json, Value};

use crate::error::VerifyError;

pub const GRAFT_PAYLOAD_TYPE: &str = "application/vnd.wiregraft.graft-evidence.v4+json";
pub const INTERPRETER_PAYLOAD_TYPE: &str = "application/vnd.wiregraft.interpreter-cert.v1+json";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Envelope {
    pub payload_type: String,
    /// Base64 of the JCS payload.
    pub payload: String,
    pub signatures: Vec<(String, String)>,
}

/// RFC 8785 canonical JSON for certificate payloads. `graft_ir::to_jcs` handles IR integers only;
/// certificates also carry a few decimals (CPU-hours, fuel coefficients, timings). Floats print in the
/// ECMAScript form for 1e-6 <= |x| < 1e21, where it equals the shortest round-trip decimal; anything
/// outside that range is refused rather than guessed.
pub fn canonical_json(v: &Value) -> Result<Vec<u8>, VerifyError> {
    fn bad(m: &str) -> VerifyError {
        VerifyError::CertificateInvalid(format!("canonical JSON: {m}"))
    }
    fn w(v: &Value, out: &mut Vec<u8>, depth: u32) -> Result<(), VerifyError> {
        if depth > 32 {
            return Err(bad("too deep"));
        }
        match v {
            Value::Number(n) => {
                if let Some(i) = n.as_i64() {
                    if i.unsigned_abs() > 9_007_199_254_740_991 {
                        return Err(bad("integer outside the safe range"));
                    }
                    out.extend_from_slice(i.to_string().as_bytes());
                } else if let Some(u) = n.as_u64() {
                    if u > 9_007_199_254_740_991 {
                        return Err(bad("integer outside the safe range"));
                    }
                    out.extend_from_slice(u.to_string().as_bytes());
                } else {
                    let f = n.as_f64().filter(|f| f.is_finite()).ok_or_else(|| bad("non-finite number"))?;
                    if f == 0.0 {
                        out.push(b'0');
                    } else if f.fract() == 0.0 && f.abs() <= 9_007_199_254_740_991.0 {
                        out.extend_from_slice(format!("{}", f as i64).as_bytes());
                    } else if f.abs() >= 1e-6 && f.abs() < 1e21 {
                        out.extend_from_slice(format!("{f}").as_bytes());
                    } else {
                        return Err(bad("number outside the supported range"));
                    }
                }
            }
            Value::Array(a) => {
                out.push(b'[');
                for (i, x) in a.iter().enumerate() {
                    if i > 0 {
                        out.push(b',');
                    }
                    w(x, out, depth + 1)?;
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
                    out.extend_from_slice(&graft_ir::to_jcs(&Value::String(k.clone())).map_err(|e| bad(&e.to_string()))?);
                    out.push(b':');
                    if let Some(x) = m.get(k) {
                        w(x, out, depth + 1)?;
                    }
                }
                out.push(b'}');
            }
            other => out.extend_from_slice(&graft_ir::to_jcs(other).map_err(|e| bad(&e.to_string()))?),
        }
        Ok(())
    }
    let mut out = Vec::new();
    w(v, &mut out, 0)?;
    Ok(out)
}

/// DSSE pre-authentication encoding.
pub fn pae(payload_type: &str, payload: &[u8]) -> Vec<u8> {
    let mut out = format!("DSSEv1 {} {} {} ", payload_type.len(), payload_type, payload.len()).into_bytes();
    out.extend_from_slice(payload);
    out
}

pub fn sign(payload_type: &str, payload_jcs: &[u8], keyid: &str, key: &SigningKey) -> Envelope {
    let sig = key.sign(&pae(payload_type, payload_jcs));
    Envelope {
        payload_type: payload_type.to_string(),
        payload: STANDARD.encode(payload_jcs),
        signatures: vec![(keyid.to_string(), STANDARD.encode(sig.to_bytes()))],
    }
}

impl Envelope {
    pub fn to_json(&self) -> Value {
        json!({
            "payloadType": self.payload_type,
            "payload": self.payload,
            "signatures": self.signatures.iter().map(|(k, s)| json!({"keyid": k, "sig": s})).collect::<Vec<_>>(),
        })
    }

    pub fn from_json(v: &Value) -> Result<Envelope, VerifyError> {
        let bad = |m: &str| VerifyError::CertificateInvalid(m.to_string());
        let obj = v.as_object().ok_or_else(|| bad("envelope is not an object"))?;
        if obj.keys().any(|k| !matches!(k.as_str(), "payloadType" | "payload" | "signatures")) {
            return Err(bad("unknown envelope field"));
        }
        let payload_type = obj.get("payloadType").and_then(Value::as_str).ok_or_else(|| bad("payloadType"))?.to_string();
        let payload = obj.get("payload").and_then(Value::as_str).ok_or_else(|| bad("payload"))?.to_string();
        let mut signatures = Vec::new();
        for s in obj.get("signatures").and_then(Value::as_array).ok_or_else(|| bad("signatures"))? {
            let keyid = s.get("keyid").and_then(Value::as_str).filter(|k| !k.is_empty()).ok_or_else(|| bad("signature keyid"))?;
            let sig = s.get("sig").and_then(Value::as_str).filter(|k| !k.is_empty()).ok_or_else(|| bad("signature sig"))?;
            signatures.push((keyid.to_string(), sig.to_string()));
        }
        if signatures.is_empty() {
            return Err(bad("no signatures"));
        }
        Ok(Envelope { payload_type, payload, signatures })
    }

    /// The decoded payload bytes (not yet trusted).
    pub fn payload_bytes(&self) -> Result<Vec<u8>, VerifyError> {
        STANDARD.decode(self.payload.as_bytes()).map_err(|_| VerifyError::CertificateInvalid("payload is not base64".into()))
    }

    /// Verify type, key id and signature; return the payload bytes.
    pub fn verify(&self, expected_type: &str, keyid: &str, key: &VerifyingKey) -> Result<Vec<u8>, VerifyError> {
        if self.payload_type != expected_type {
            return Err(VerifyError::CertificateInvalid(format!("payloadType {} is not {expected_type}", self.payload_type)));
        }
        let payload = self.payload_bytes()?;
        let message = pae(&self.payload_type, &payload);
        let (_, sig_b64) = self
            .signatures
            .iter()
            .find(|(k, _)| k == keyid)
            .ok_or_else(|| VerifyError::CertificateInvalid(format!("no signature by {keyid}")))?;
        let raw = STANDARD.decode(sig_b64.as_bytes()).map_err(|_| VerifyError::CertificateInvalid("signature is not base64".into()))?;
        let arr = <[u8; 64]>::try_from(raw.as_slice()).map_err(|_| VerifyError::CertificateInvalid("signature length".into()))?;
        key.verify(&message, &Signature::from_bytes(&arr)).map_err(|_| VerifyError::CertificateInvalid("bad signature".into()))?;
        Ok(payload)
    }
}
