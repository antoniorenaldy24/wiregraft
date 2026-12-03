//! `wg-passthrough` (REQ-N-10, REQ-N-09.2): the default slot module.
//!
//! Every callback returns Continue, the body is never read, and `on_configure` increments
//! `wg.on_configure` (the controller counts it for WORKERS_READY). The only host calls this code
//! makes are `proxy_define_metric`, `proxy_increment_metric` and `proxy_log`.
#![forbid(unsafe_code)]
#![cfg_attr(
    not(test),
    deny(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::indexing_slicing,
        clippy::arithmetic_side_effects
    )
)]

use wg_abi::{Action, LogLevel, MetricId, MetricKind, MetricsHost};

/// Flat metric name every module increments in `on_configure`.
pub const ON_CONFIGURE: &str = "wg.on_configure";

/// Root context logic, generic over the host so the host model can drive it.
#[derive(Debug, Default)]
pub struct Root {
    on_configure: Option<MetricId>,
}

impl Root {
    pub fn new() -> Self {
        Root::default()
    }

    /// Always accepts the configuration: passthrough has none to reject.
    pub fn on_configure<H: MetricsHost>(&mut self, host: &H) -> bool {
        if self.on_configure.is_none() {
            self.on_configure = host.define_metric(MetricKind::Counter, ON_CONFIGURE).ok();
        }
        match self.on_configure {
            Some(id) => host.increment_metric(id, 1),
            None => host.log(LogLevel::Warn, "wg-passthrough: could not define wg.on_configure"),
        }
        true
    }

    pub fn stream(&self) -> Stream {
        Stream
    }
}

/// Stream logic: nothing to do, ever.
#[derive(Debug, Clone, Copy, Default)]
pub struct Stream;

impl Stream {
    pub fn on_request_headers(&mut self) -> Action {
        Action::Continue
    }
    pub fn on_request_body(&mut self) -> Action {
        Action::Continue
    }
    pub fn on_request_trailers(&mut self) -> Action {
        Action::Continue
    }
    pub fn on_response_headers(&mut self) -> Action {
        Action::Continue
    }
}

#[cfg(target_arch = "wasm32")]
mod wasm {
    use super::{Root, Stream};
    use wg_abi::{hostcalls, Action, HostError, LogLevel, MetricId, MetricKind, MetricsHost, RootContext, StreamContext};

    /// Zero-sized host: forwards to the three imports this module is allowed.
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

    struct PassthroughRoot(Root);

    impl RootContext for PassthroughRoot {
        fn on_configure(&mut self, _plugin_configuration_size: usize) -> bool {
            self.0.on_configure(&WasmHost)
        }
        fn create_stream(&mut self, _context_id: u32) -> Option<Box<dyn StreamContext>> {
            Some(Box::new(PassthroughStream(self.0.stream())))
        }
    }

    struct PassthroughStream(Stream);

    impl StreamContext for PassthroughStream {
        fn on_request_headers(&mut self, _n: usize, _eos: bool) -> Action {
            self.0.on_request_headers()
        }
        fn on_request_body(&mut self, _size: usize, _eos: bool) -> Action {
            self.0.on_request_body()
        }
        fn on_request_trailers(&mut self, _n: usize) -> Action {
            self.0.on_request_trailers()
        }
        fn on_response_headers(&mut self, _n: usize, _eos: bool) -> Action {
            self.0.on_response_headers()
        }
    }

    fn make_root(_context_id: u32) -> Box<dyn RootContext> {
        Box::new(PassthroughRoot(Root::new()))
    }

    wg_abi::export_plugin!(make_root);
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;
    use wg_abi::HostError;

    /// Minimal host model: records definitions and counter values.
    #[derive(Default)]
    struct Model {
        metrics: RefCell<Vec<(String, i64)>>,
        logs: RefCell<Vec<String>>,
        refuse_define: bool,
    }

    impl MetricsHost for Model {
        fn define_metric(&self, _kind: MetricKind, name: &str) -> Result<MetricId, HostError> {
            if self.refuse_define {
                return Err(wg_abi::HostError::Unavailable);
            }
            let mut m = self.metrics.borrow_mut();
            if let Some(i) = m.iter().position(|(n, _)| n == name) {
                return Ok(MetricId(i as u32));
            }
            m.push((name.to_string(), 0));
            Ok(MetricId((m.len() - 1) as u32))
        }
        fn increment_metric(&self, id: MetricId, delta: i64) {
            self.metrics.borrow_mut()[id.0 as usize].1 += delta;
        }
        fn log(&self, _level: LogLevel, message: &str) {
            self.logs.borrow_mut().push(message.to_string());
        }
    }

    fn value(m: &Model, name: &str) -> i64 {
        m.metrics.borrow().iter().find(|(n, _)| n == name).map_or(-1, |(_, v)| *v)
    }

    #[test]
    fn on_configure_counts_every_call() {
        let host = Model::default();
        let mut root = Root::new();
        for n in 1..=5 {
            assert!(root.on_configure(&host));
            assert_eq!(value(&host, "wg.on_configure"), n);
        }
        // one metric only, however many configures
        assert_eq!(host.metrics.borrow().len(), 1);
    }

    #[test]
    fn separate_roots_share_the_same_named_counter() {
        let host = Model::default();
        let (mut a, mut b) = (Root::new(), Root::new());
        a.on_configure(&host);
        b.on_configure(&host);
        a.on_configure(&host);
        assert_eq!(value(&host, "wg.on_configure"), 3);
    }

    #[test]
    fn a_refused_metric_does_not_break_configuration() {
        let host = Model { refuse_define: true, ..Model::default() };
        let mut root = Root::new();
        assert!(root.on_configure(&host));
        assert_eq!(host.logs.borrow().len(), 1);
    }

    #[test]
    fn every_callback_continues() {
        let mut s = Root::new().stream();
        assert_eq!(s.on_request_headers(), Action::Continue);
        assert_eq!(s.on_request_body(), Action::Continue);
        assert_eq!(s.on_request_trailers(), Action::Continue);
        assert_eq!(s.on_response_headers(), Action::Continue);
    }

    #[test]
    fn source_uses_only_metrics_and_log_hostcalls() {
        let src = include_str!("lib.rs");
        let code = src.split("#[cfg(test)]").next().unwrap();
        for banned in [
            "get_buffer", "set_buffer", "header_pairs", "header_value", "replace_header", "add_header", "current_time", "local_response",
            "continue_stream", "HashMap", "std::time", "thread_local", "static mut", "unsafe ",
        ] {
            assert!(!code.lines().filter(|l| !l.trim_start().starts_with("//")).any(|l| l.contains(banned)), "{banned}");
        }
    }
}
