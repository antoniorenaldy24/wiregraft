//! `wg-passthrough` (GO-14 spike stub): never touches a request.
//! `on_configure` increments the `wg.on_configure` counter (REQ-N-10), so the
//! spike can count configure calls per ECDS swap (S6/S7).
//!
//! [VERIFY-BUILD] `deny` instead of `forbid`: the proxy-wasm `main!` macro emits
//! exports; if the build needs an exception it is documented here. Spike only.
#![deny(unsafe_code)]

use proxy_wasm::hostcalls;
use proxy_wasm::traits::*;
use proxy_wasm::types::*;

proxy_wasm::main! {{
    proxy_wasm::set_root_context(|_| -> Box<dyn RootContext> { Box::new(Root { on_configure: None }) });
}}

struct Root {
    on_configure: Option<u32>,
}

impl Context for Root {}

impl RootContext for Root {
    fn on_configure(&mut self, _plugin_configuration_size: usize) -> bool {
        if self.on_configure.is_none() {
            self.on_configure = hostcalls::define_metric(MetricType::Counter, "wg.on_configure").ok();
        }
        if let Some(id) = self.on_configure {
            let _ = hostcalls::increment_metric(id, 1);
        }
        true
    }

    fn get_type(&self) -> Option<ContextType> {
        Some(ContextType::HttpContext)
    }

    fn create_http_context(&self, _context_id: u32) -> Option<Box<dyn HttpContext>> {
        Some(Box::new(Passthrough))
    }
}

struct Passthrough;

impl Context for Passthrough {}
impl HttpContext for Passthrough {}
