//! `proxy_send_local_response`, for `wg-block` only (feature `local-reply`, wasm32 only).
//!
//! Separate from `hostcalls.rs` on purpose: the `wg-normalize` and `wg-passthrough` modules never call
//! this, so the import cannot reach their import sections (an unused `extern` declaration is not linked),
//! and the source-level allowlist check on `hostcalls.rs` keeps saying "no local reply" for them.
//!
//! SAFETY: pointers and lengths describe slices that outlive the call; the host copies what it needs.
#![allow(unsafe_code)]

use crate::types::{serialize_header_pairs, HostError};

#[link(wasm_import_module = "env")]
extern "C" {
    fn proxy_send_local_response(
        status: u32,
        details: *const u8,
        details_len: usize,
        body: *const u8,
        body_len: usize,
        headers: *const u8,
        headers_len: usize,
        grpc_status: i32,
    ) -> u32;
}

/// Send an HTTP local reply (`grpc_status = -1`). The caller then returns `Action::Pause` so the
/// request is not forwarded.
pub fn send_local_response(status: u32, details: &str, body: &[u8], headers: &[(&str, &str)]) -> Result<(), HostError> {
    let serialized = serialize_header_pairs(headers);
    // SAFETY: see the module note.
    let rc = unsafe {
        proxy_send_local_response(
            status,
            details.as_ptr(),
            details.len(),
            body.as_ptr(),
            body.len(),
            serialized.as_ptr(),
            serialized.len(),
            -1,
        )
    };
    if rc == 0 {
        Ok(())
    } else {
        Err(HostError::from_status(rc))
    }
}
