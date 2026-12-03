//! The local reply (REQ-A-03): `application/problem+json`, `status` equal to the HTTP status, and
//! `x-wiregraft-action: block`. Never 422. The body is built from fixed text only; nothing from the request
//! is echoed back.

use crate::config::Trigger;

pub const CONTENT_TYPE: &str = "application/problem+json";
pub const ACTION_HEADER: &str = "x-wiregraft-action";
pub const ACTION_BLOCK: &str = "block";

pub struct Reply {
    pub status: u16,
    pub details: String,
    pub body: Vec<u8>,
    pub headers: Vec<(&'static str, &'static str)>,
}

fn title(status: u16) -> &'static str {
    match status {
        400 => "Bad Request",
        413 => "Payload Too Large",
        415 => "Unsupported Media Type",
        503 => "Service Unavailable",
        _ => "Error",
    }
}

fn explanation(trigger: &Trigger) -> &'static str {
    match trigger {
        Trigger::InvalidUtf8 => "The request body is not valid UTF-8.",
        Trigger::JsonSyntaxError => "The request body is not valid JSON.",
        Trigger::StringContainsNul(_) => "A string in the request body contains a NUL character.",
        Trigger::JsonDepthExceeds(_) => "The request body is nested too deeply.",
        Trigger::BodyExceeds(_) => "The request body is too large.",
        Trigger::UnsupportedContentEncoding => "The request content encoding is not supported.",
    }
}

fn build(status: u16, details: String, detail: &str) -> Reply {
    // WireGraft never emits 422 (design §5.4). Statuses come from tables that do not contain it; this is a backstop.
    let status = if status == 422 { 400 } else { status };
    let body = serde_json::json!({
        "type": "about:blank",
        "title": title(status),
        "status": status,
        "detail": detail,
    });
    Reply {
        status,
        details,
        body: serde_json::to_vec(&body).unwrap_or_default(),
        headers: vec![("content-type", CONTENT_TYPE), (ACTION_HEADER, ACTION_BLOCK)],
    }
}

/// The reply for a fired trigger.
pub fn for_trigger(trigger: &Trigger) -> Reply {
    build(trigger.status(), format!("wg_block_{}", trigger.detail()), explanation(trigger))
}

/// The 503 for an over-size body, allowed only when the certified IR carries `REJECT_503` (REQ-A-06.2).
pub fn overflow_503() -> Reply {
    build(503, "wg_block_overflow_reject_503".to_string(), "The request body is larger than this route accepts.")
}
