//! Closed Normalize and Block tables, as data (design §5.3, §5.4; REQ-IR-04, REQ-IR-05).
//! Anything not listed here is REFUSE.

use crate::types::{TransformOp, TriggerGroup, TriggerKind};

/// JSON types an oracle can report for a pointer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum JsonType {
    String,
    Integer,
    Number,
    Boolean,
    Object,
    Array,
    Null,
}

/// One admitted Normalize transform and the schema type it needs at its pointer.
#[derive(Debug, Clone, Copy)]
pub struct NormalizeEntry {
    pub op: TransformOp,
    pub required_type: JsonType,
}

/// `int_from_lexical` (MUST). `bool_from_lexical` (COULD) is admitted only with the
/// `bool-from-lexical` cargo feature. Nothing else belongs here (REQ-IR-04.1, .4).
pub const NORMALIZE_TABLE: &[NormalizeEntry] = &[
    NormalizeEntry { op: TransformOp::IntFromLexical, required_type: JsonType::Integer },
    #[cfg(feature = "bool-from-lexical")]
    NormalizeEntry { op: TransformOp::BoolFromLexical, required_type: JsonType::Boolean },
];

/// One admitted Block trigger (design §5.4).
#[derive(Debug, Clone, Copy)]
pub struct BlockEntry {
    pub kind: TriggerKind,
    pub group: TriggerGroup,
    /// HTTP status of the local reply.
    pub status: u16,
    /// The trigger must carry `json_pointer` (and may carry nothing else of the two).
    pub needs_pointer: bool,
    /// The trigger must carry `limit`.
    pub needs_limit: bool,
}

pub const BLOCK_TABLE: &[BlockEntry] = &[
    BlockEntry { kind: TriggerKind::InvalidUtf8, group: TriggerGroup::A1Syntax, status: 400, needs_pointer: false, needs_limit: false },
    BlockEntry { kind: TriggerKind::JsonSyntaxError, group: TriggerGroup::A1Syntax, status: 400, needs_pointer: false, needs_limit: false },
    BlockEntry { kind: TriggerKind::StringContainsNul, group: TriggerGroup::A2Contract, status: 400, needs_pointer: true, needs_limit: false },
    BlockEntry { kind: TriggerKind::JsonDepthExceeds, group: TriggerGroup::A2Contract, status: 400, needs_pointer: false, needs_limit: true },
    BlockEntry { kind: TriggerKind::BodyExceeds, group: TriggerGroup::A2Contract, status: 413, needs_pointer: false, needs_limit: true },
    BlockEntry { kind: TriggerKind::UnsupportedContentEncoding, group: TriggerGroup::A2Contract, status: 415, needs_pointer: false, needs_limit: false },
];

pub fn normalize_entry(op: TransformOp) -> Option<&'static NormalizeEntry> {
    NORMALIZE_TABLE.iter().find(|e| e.op == op)
}

pub fn block_entry(kind: TriggerKind) -> Option<&'static BlockEntry> {
    BLOCK_TABLE.iter().find(|e| e.kind == kind)
}
