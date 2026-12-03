//! The host calls `wg-block` makes (design §5.6 table): header map, body get, local reply, time, metrics,
//! log. There is no body write and no request or response header edit; the only thing a Block graft can do
//! to traffic is send a local reply.

use wg_abi::{HeaderPairs, HostError, MetricsHost};

/// Ask the host for the whole buffer (`get_http_request_body(0, u32::MAX)`).
pub const WHOLE_BUFFER: usize = u32::MAX as usize;

pub trait Host: MetricsHost {
    fn now_ns(&self) -> Result<u64, HostError>;
    fn plugin_configuration(&self) -> Result<Vec<u8>, HostError>;
    fn request_headers(&self) -> Result<HeaderPairs, HostError>;
    fn response_header(&self, name: &str) -> Result<Option<Vec<u8>>, HostError>;
    fn request_body(&self, start: usize, max: usize) -> Result<Vec<u8>, HostError>;
    /// `proxy_send_local_response` with `grpc_status = -1`. After success the caller returns `Action::Pause`.
    fn send_local_response(&self, status: u32, details: &str, body: &[u8], headers: &[(&str, &str)]) -> Result<(), HostError>;
}
