//! Rejections with exact HTTP status and machine code (design §8.2, §8.4).

use std::fmt;

/// A refused request. `check` is the Layer 2 check number (1–11) or 0 outside Layer 2.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reject {
    pub status: u16,
    pub code: &'static str,
    pub check: u8,
    pub detail: String,
}

impl Reject {
    pub fn new(status: u16, code: &'static str, check: u8, detail: impl Into<String>) -> Reject {
        Reject { status, code, check, detail: detail.into() }
    }

    pub fn to_json(&self) -> serde_json::Value {
        serde_json::json!({"error": self.code, "status": self.status, "check": self.check, "detail": self.detail})
    }
}

impl fmt::Display for Reject {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} {}: {}", self.status, self.code, self.detail)
    }
}

impl std::error::Error for Reject {}

/// Layer 2 failures (§8.2). One constructor per row so the status and code cannot drift apart.
pub mod gate {
    use super::Reject;

    pub fn cert_invalid(d: impl Into<String>) -> Reject {
        Reject::new(403, "CERT_INVALID", 1, d)
    }
    pub fn tier_mismatch(d: impl Into<String>) -> Reject {
        Reject::new(403, "TIER_MISMATCH", 2, d)
    }
    pub fn tier_c(d: impl Into<String>) -> Reject {
        Reject::new(403, "TIER_C_NOT_ACTIVATABLE", 3, d)
    }
    pub fn config_mismatch(d: impl Into<String>) -> Reject {
        Reject::new(403, "CONFIG_MISMATCH", 4, d)
    }
    pub fn approval_phase(d: impl Into<String>) -> Reject {
        Reject::new(403, "APPROVAL_PHASE", 5, d)
    }
    pub fn approval_invalid(d: impl Into<String>) -> Reject {
        Reject::new(403, "APPROVAL_INVALID", 6, d)
    }
    pub fn route_not_guardable(d: impl Into<String>) -> Reject {
        Reject::new(403, "ROUTE_NOT_GUARDABLE", 7, d)
    }
    pub fn slot_busy(d: impl Into<String>) -> Reject {
        Reject::new(409, "SLOT_BUSY", 7, d)
    }
    pub fn runtime_guard(d: impl Into<String>) -> Reject {
        Reject::new(409, "RUNTIME_GUARD", 8, d)
    }
    pub fn effective_config_drift(d: impl Into<String>) -> Reject {
        Reject::new(409, "EFFECTIVE_CONFIG_DRIFT", 9, d)
    }
    pub fn interpreter_revoked(d: impl Into<String>) -> Reject {
        Reject::new(403, "INTERPRETER_REVOKED", 10, d)
    }
    pub fn interpreter_cert_invalid(d: impl Into<String>) -> Reject {
        Reject::new(403, "INTERPRETER_CERT_INVALID", 10, d)
    }
    pub fn demo_out_of_scope(d: impl Into<String>) -> Reject {
        Reject::new(403, "DEMO_APPROVAL_OUT_OF_SCOPE", 11, d)
    }
}

/// Failures outside Layer 2.
pub mod other {
    use super::Reject;

    pub fn bad_request(d: impl Into<String>) -> Reject {
        Reject::new(400, "BAD_REQUEST", 0, d)
    }
    pub fn unauthorized(d: impl Into<String>) -> Reject {
        Reject::new(401, "UNAUTHORIZED", 0, d)
    }
    pub fn forbidden(d: impl Into<String>) -> Reject {
        Reject::new(403, "FORBIDDEN", 0, d)
    }
    pub fn not_found(d: impl Into<String>) -> Reject {
        Reject::new(404, "NOT_FOUND", 0, d)
    }
    pub fn method_not_allowed(d: impl Into<String>) -> Reject {
        Reject::new(405, "METHOD_NOT_ALLOWED", 0, d)
    }
    pub fn conflict(code: &'static str, d: impl Into<String>) -> Reject {
        Reject::new(409, code, 0, d)
    }
    pub fn too_large(d: impl Into<String>) -> Reject {
        Reject::new(413, "PAYLOAD_TOO_LARGE", 0, d)
    }
    pub fn rate_limited(d: impl Into<String>) -> Reject {
        Reject::new(429, "RATE_LIMITED", 0, d)
    }
    pub fn internal(d: impl Into<String>) -> Reject {
        Reject::new(500, "INTERNAL", 0, d)
    }
    pub fn unavailable(code: &'static str, d: impl Into<String>) -> Reject {
        Reject::new(503, code, 0, d)
    }
    /// WORKERS_READY not reached within 2 s; the previous configuration was pushed back (REQ-CT-03.3).
    pub fn activation_timeout(d: impl Into<String>) -> Reject {
        Reject::new(504, "ACTIVATION_TIMEOUT", 0, d)
    }
    /// `(undetermined + aborted) / requests_seen > 2%` (REQ-O-03.2).
    pub fn evidence_invalid(d: impl Into<String>) -> Reject {
        Reject::new(409, "EVIDENCE_INVALID", 0, d)
    }
}
