//! The host calls `wg-normalize` makes (design Â§5.6 table). Anything not listed here is not
//! reachable from the interpreter: there is no local reply, no `continue_stream`, no header removal.

use wg_abi::{HeaderPairs, HostError, MetricsHost};

/// Ask the host for the whole buffer (`get_http_request_body(0, u32::MAX)`).
pub const WHOLE_BUFFER: usize = u32::MAX as usize;

/// Metrics and log come from `MetricsHost`; the rest are the stream calls.
pub trait Host: MetricsHost {
    /// `proxy_get_current_time_nanoseconds`.
    fn now_ns(&self) -> Result<u64, HostError>;
    /// The plugin configuration bytes.
    fn plugin_configuration(&self) -> Result<Vec<u8>, HostError>;
    /// The request header map, one call (`proxy_get_header_map_pairs`). Signature headers are found by iterating it.
    fn request_headers(&self) -> Result<HeaderPairs, HostError>;
    /// One response header (used for `:status`).
    fn response_header(&self, name: &str) -> Result<Option<Vec<u8>>, HostError>;
    /// `get_http_request_body(start, max)`: the body bytes the host currently holds for this callback.
    fn request_body(&self, start: usize, max: usize) -> Result<Vec<u8>, HostError>;
    /// `set_http_request_body(start, size, data)`.
    fn set_request_body(&self, start: usize, size: usize, data: &[u8]) -> Result<(), HostError>;
    /// Replace a request header. The code only ever passes `content-length`.
    fn replace_request_header(&self, name: &str, value: &[u8]) -> Result<(), HostError>;
    /// Add a response header. The code only ever passes `x-wiregraft-action`.
    fn add_response_header(&self, name: &str, value: &[u8]) -> Result<(), HostError>;
}
