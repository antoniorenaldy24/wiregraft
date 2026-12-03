//! Verifier errors with stable machine codes.

use std::fmt;

use graft_ir::Tier;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VerifyError {
    /// The route schema uses keywords the generator does not support (REQ-V-01).
    UnsupportedSchemaKeyword(Vec<String>),
    /// The request itself is malformed (unknown field, bad JSON, too large).
    BadRequest(String),
    /// The IR failed `graft-ir` validation (REQ-IR-01); carries the IR error code and message.
    IrInvalid(String),
    /// `semantic_ir` is not in RFC 8785 canonical form.
    IrNotCanonical,
    /// The IR's route or spec hash disagrees with the request or the route schema.
    ScopeMismatch(&'static str),
    /// `tier()` is REFUSE: never certifiable.
    TierRefused,
    /// The tier the caller claimed differs from the recomputed one (I-5).
    TierMismatch { claimed: String, computed: Tier },
    /// A SHA-256 over empty input, or a malformed digest.
    BadDigest(&'static str),
    /// No certified interpreter for this module, or the pinned hash is unknown.
    InterpreterNotCertified(String),
    InterpreterRevoked(String),
    /// A certificate envelope failed signature, shape or content checks.
    CertificateInvalid(String),
    /// Interpreter certification refused: a §6.2 check did not pass (REQ-V-05).
    InterpreterCheckFailed(Vec<String>),
    InsufficientCases { requested: u64, min: u64 },
    /// Key custody problem (REQ-V-12).
    Custody(String),
    /// An invariant failed: the structured failure carries the counterexample (REQ-V-08).
    EvidenceFailed(Box<crate::evidence::Failure>),
    /// The backend setup does not meet REQ-V-02 (tmpfs, access logs off, identical snapshot).
    BackendSetup(String),
}

impl VerifyError {
    pub fn code(&self) -> &'static str {
        match self {
            VerifyError::UnsupportedSchemaKeyword(_) => "UNSUPPORTED_SCHEMA_KEYWORD",
            VerifyError::BadRequest(_) => "BAD_REQUEST",
            VerifyError::IrInvalid(_) => "IR_INVALID",
            VerifyError::IrNotCanonical => "IR_NOT_CANONICAL",
            VerifyError::ScopeMismatch(_) => "SCOPE_MISMATCH",
            VerifyError::TierRefused => "TIER_REFUSED",
            VerifyError::TierMismatch { .. } => "TIER_MISMATCH",
            VerifyError::BadDigest(_) => "BAD_DIGEST",
            VerifyError::InterpreterNotCertified(_) => "INTERPRETER_NOT_CERTIFIED",
            VerifyError::InterpreterRevoked(_) => "INTERPRETER_REVOKED",
            VerifyError::CertificateInvalid(_) => "CERTIFICATE_INVALID",
            VerifyError::InterpreterCheckFailed(_) => "INTERPRETER_CHECK_FAILED",
            VerifyError::InsufficientCases { .. } => "INSUFFICIENT_CASES",
            VerifyError::Custody(_) => "KEY_CUSTODY",
            VerifyError::EvidenceFailed(_) => "EVIDENCE_FAILED",
            VerifyError::BackendSetup(_) => "BACKEND_SETUP",
        }
    }
}

impl fmt::Display for VerifyError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let code = self.code();
        match self {
            VerifyError::UnsupportedSchemaKeyword(k) => write!(f, "{code}: {}", k.join(", ")),
            VerifyError::BadRequest(m)
            | VerifyError::IrInvalid(m)
            | VerifyError::InterpreterNotCertified(m)
            | VerifyError::InterpreterRevoked(m)
            | VerifyError::CertificateInvalid(m)
            | VerifyError::Custody(m)
            | VerifyError::BackendSetup(m) => write!(f, "{code}: {m}"),
            VerifyError::IrNotCanonical => write!(f, "{code}: semantic_ir is not RFC 8785 canonical"),
            VerifyError::ScopeMismatch(m) | VerifyError::BadDigest(m) => write!(f, "{code}: {m}"),
            VerifyError::TierRefused => write!(f, "{code}: tier is REFUSE"),
            VerifyError::TierMismatch { claimed, computed } => write!(f, "{code}: claimed {claimed}, computed {}", computed.as_str()),
            VerifyError::InterpreterCheckFailed(m) => write!(f, "{code}: {}", m.join("; ")),
            VerifyError::InsufficientCases { requested, min } => write!(f, "{code}: {requested} < {min}"),
            VerifyError::EvidenceFailed(fail) => write!(f, "{code}: {} in {}", fail.invariant, fail.mode),
        }
    }
}

impl std::error::Error for VerifyError {}
