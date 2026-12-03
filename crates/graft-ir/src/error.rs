//! Error type with stable machine codes (REQ-IR-01).

use std::fmt;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum IrError {
    /// Over 16 KiB or nesting deeper than 16 (`IR_TOO_LARGE`).
    TooLarge(&'static str),
    /// Duplicate object key at any level (`IR_DUPLICATE_KEY`).
    DuplicateKey(String),
    /// Not strict RFC 8259 JSON, or not valid UTF-8 (`IR_SYNTAX`).
    Syntax(String),
    /// `ir_version` is not `wiregraft.ir.v2` (`IR_VERSION`).
    UnsupportedVersion,
    /// Violates `schemas/graft-ir.v2.json` (`IR_SCHEMA`).
    Schema(String),
    /// A consumer was handed the SHA-256 of the empty input (`IR_EMPTY_HASH`).
    EmptyHash,
    /// The value cannot be written in RFC 8785 form (`IR_JCS`).
    Canonical(String),
    /// Schema amendment problem (`IR_AMENDMENT`).
    Amendment(String),
}

impl IrError {
    pub fn code(&self) -> &'static str {
        match self {
            IrError::TooLarge(_) => "IR_TOO_LARGE",
            IrError::DuplicateKey(_) => "IR_DUPLICATE_KEY",
            IrError::Syntax(_) => "IR_SYNTAX",
            IrError::UnsupportedVersion => "IR_VERSION",
            IrError::Schema(_) => "IR_SCHEMA",
            IrError::EmptyHash => "IR_EMPTY_HASH",
            IrError::Canonical(_) => "IR_JCS",
            IrError::Amendment(_) => "IR_AMENDMENT",
        }
    }
}

impl fmt::Display for IrError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            IrError::TooLarge(what) => write!(f, "{}: IR exceeds the {what} limit", self.code()),
            IrError::DuplicateKey(k) => write!(f, "{}: duplicate object key {k:?}", self.code()),
            IrError::Syntax(m) | IrError::Schema(m) | IrError::Canonical(m) | IrError::Amendment(m) => {
                write!(f, "{}: {m}", self.code())
            }
            IrError::UnsupportedVersion => write!(f, "{}: ir_version must be wiregraft.ir.v2", self.code()),
            IrError::EmptyHash => write!(f, "{}: hash over empty input is not accepted", self.code()),
        }
    }
}

impl std::error::Error for IrError {}
