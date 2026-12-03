//! Proxy-Wasm glue (wasm32 only): `WasmHost` forwards to the `wg-abi` host calls, and the root and stream
//! wrappers adapt the host-independent logic to `wg_abi`'s lifecycle traits. All safe code.
//!
//! Host calls reachable from here: log, current time, define/increment metric, get buffer (body and plugin
//! configuration), get header map value and pairs, send local response. There is no body write and no header
//! edit, so those imports cannot appear in this module's import section.

use wg_abi::{
    hostcalls, local_reply, Action, BufferKind, HeaderPairs, HostError, LogLevel, MapKind, MetricId, MetricKind, MetricsHost, RootContext,
    StreamContext,
};

use crate::host::{Host, WHOLE_BUFFER};
use crate::root::Root;
use crate::stream::Stream;

struct WasmHost;

impl MetricsHost for WasmHost {
    fn define_metric(&self, kind: MetricKind, name: &str) -> Result<MetricId, HostError> {
        hostcalls::define_metric(kind, name)
    }
    fn increment_metric(&self, id: MetricId, delta: i64) {
        let _ = hostcalls::increment_metric(id, delta);
    }
    fn log(&self, level: LogLevel, message: &str) {
        hostcalls::log(level, message);
    }
}

impl Host for WasmHost {
    fn now_ns(&self) -> Result<u64, HostError> {
        hostcalls::current_time_ns()
    }
    fn plugin_configuration(&self) -> Result<Vec<u8>, HostError> {
        hostcalls::get_buffer(BufferKind::PluginConfiguration, 0, WHOLE_BUFFER)
    }
    fn request_headers(&self) -> Result<HeaderPairs, HostError> {
        hostcalls::header_pairs(MapKind::RequestHeaders)
    }
    fn response_header(&self, name: &str) -> Result<Option<Vec<u8>>, HostError> {
        hostcalls::header_value(MapKind::ResponseHeaders, name)
    }
    fn request_body(&self, start: usize, max: usize) -> Result<Vec<u8>, HostError> {
        hostcalls::get_buffer(BufferKind::HttpRequestBody, start, max)
    }
    fn send_local_response(&self, status: u32, details: &str, body: &[u8], headers: &[(&str, &str)]) -> Result<(), HostError> {
        local_reply::send_local_response(status, details, body, headers)
    }
}

struct BlockRoot(Root);

impl RootContext for BlockRoot {
    fn on_configure(&mut self, _plugin_configuration_size: usize) -> bool {
        self.0.on_configure(&WasmHost)
    }
    fn create_stream(&mut self, _context_id: u32) -> Option<Box<dyn StreamContext>> {
        self.0.new_stream().map(|s| Box::new(BlockStream(s)) as Box<dyn StreamContext>)
    }
}

struct BlockStream(Stream);

impl StreamContext for BlockStream {
    fn on_request_headers(&mut self, _num_headers: usize, end_of_stream: bool) -> Action {
        self.0.on_request_headers(&WasmHost, end_of_stream)
    }
    fn on_request_body(&mut self, body_size: usize, end_of_stream: bool) -> Action {
        self.0.on_request_body(&WasmHost, body_size, end_of_stream)
    }
    fn on_request_trailers(&mut self, _num_trailers: usize) -> Action {
        self.0.on_request_trailers(&WasmHost)
    }
    fn on_response_headers(&mut self, _num_headers: usize, _end_of_stream: bool) -> Action {
        self.0.on_response_headers(&WasmHost)
    }
    fn on_log(&mut self) {
        self.0.on_log(&WasmHost);
    }
    fn on_done(&mut self) -> bool {
        self.0.on_done(&WasmHost)
    }
    fn on_delete(&mut self) {
        self.0.on_delete(&WasmHost);
    }
}

fn make_root(_context_id: u32) -> Box<dyn RootContext> {
    Box::new(BlockRoot(Root::new()))
}

wg_abi::export_plugin!(make_root);
