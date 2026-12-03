//! `go14-probe`: GO-14 spike stub. The plugin configuration is JSON
//! `{"mode": "...", "tag": "..."}`.
//!
//! Modes
//! - `s2`   adds `x-go14-ran: 1`, counts `go14.s2_runs` (per-route enable, S2)
//! - `s3`   pauses on headers, pauses body until eos, then Continue (S3)
//! - `s4`   same shape; Continue from `on_request_body` at eos, never calls resume (S4)
//! - `s5`   buffers; at eos rewrites a canonical-integer `"limit":"25"` to `25`
//!          with `set_http_request_body(0, orig_len, new)` and replaces
//!          `content-length`. `orig_len` is the length of the buffer returned by
//!          `get_http_request_body`, never `body_size` (REQ-N-04)
//! - `s10`  buffered observation: records `body_size` and the buffer length per call
//! - `s10c` streaming observation: same records, always Continue
//! `tag` (optional) is echoed to the upstream as `x-go14-version` (S6).
//!
//! [VERIFY-BUILD] `deny` instead of `forbid`: the proxy-wasm `main!` macro emits exports.
#![deny(unsafe_code)]

use proxy_wasm::hostcalls;
use proxy_wasm::traits::*;
use proxy_wasm::types::*;
use serde::Deserialize;

#[derive(Deserialize, Clone, Default)]
struct Config {
    #[serde(default)]
    mode: String,
    #[serde(default)]
    tag: String,
}

#[derive(Clone, Copy, Default)]
struct Ids {
    on_configure: Option<u32>,
    s2_runs: Option<u32>,
    calls: Option<u32>,
    last_body_size_arg: Option<u32>,
    last_buffer_len: Option<u32>,
}

proxy_wasm::main! {{
    proxy_wasm::set_root_context(|_| -> Box<dyn RootContext> { Box::new(Root::default()) });
}}

fn log(msg: &str) {
    let _ = hostcalls::log(LogLevel::Info, msg);
}

#[derive(Default)]
struct Root {
    cfg: Config,
    ids: Ids,
}

impl Context for Root {}

impl RootContext for Root {
    fn on_configure(&mut self, _plugin_configuration_size: usize) -> bool {
        if let Some(bytes) = self.get_plugin_configuration() {
            match serde_json::from_slice::<Config>(&bytes) {
                Ok(c) => self.cfg = c,
                Err(e) => {
                    log(&format!("go14-probe: bad configuration: {e}"));
                    return false;
                }
            }
        }
        if self.ids.on_configure.is_none() {
            self.ids.on_configure = hostcalls::define_metric(MetricType::Counter, "go14.on_configure").ok();
            self.ids.s2_runs = hostcalls::define_metric(MetricType::Counter, "go14.s2_runs").ok();
            self.ids.calls = hostcalls::define_metric(MetricType::Counter, "go14.calls").ok();
            self.ids.last_body_size_arg = hostcalls::define_metric(MetricType::Gauge, "go14.last_body_size_arg").ok();
            self.ids.last_buffer_len = hostcalls::define_metric(MetricType::Gauge, "go14.last_buffer_len").ok();
        }
        if let Some(id) = self.ids.on_configure {
            let _ = hostcalls::increment_metric(id, 1);
        }
        log(&format!("go14-probe: configured mode={} tag={}", self.cfg.mode, self.cfg.tag));
        true
    }

    fn get_type(&self) -> Option<ContextType> {
        Some(ContextType::HttpContext)
    }

    fn create_http_context(&self, _context_id: u32) -> Option<Box<dyn HttpContext>> {
        Some(Box::new(Probe { cfg: self.cfg.clone(), ids: self.ids, calls: 0 }))
    }
}

struct Probe {
    cfg: Config,
    ids: Ids,
    calls: u32,
}

impl Context for Probe {}

impl Probe {
    fn pause_until_eos(eos: bool) -> Action {
        if eos {
            Action::Continue
        } else {
            Action::Pause
        }
    }

    fn observe(&mut self, body_size: usize, eos: bool) {
        self.calls += 1;
        let buffer_len = self
            .get_http_request_body(0, usize::MAX)
            .map(|b| b.len())
            .unwrap_or(0);
        if let Some(id) = self.ids.calls {
            let _ = hostcalls::increment_metric(id, 1);
        }
        if let Some(id) = self.ids.last_body_size_arg {
            let _ = hostcalls::record_metric(id, body_size as u64);
        }
        if let Some(id) = self.ids.last_buffer_len {
            let _ = hostcalls::record_metric(id, buffer_len as u64);
        }
        log(&format!(
            "go14-{} call={} body_size={} buffer_len={} eos={}",
            self.cfg.mode, self.calls, body_size, buffer_len, eos
        ));
    }

    fn rewrite(&mut self, body_size_arg: usize) {
        // REQ-N-04: orig_len comes from the buffer actually returned, not from body_size.
        let body = self.get_http_request_body(0, usize::MAX).unwrap_or_default();
        let orig_len = body.len();
        log(&format!("go14-s5 body_size_arg={} buffer_len={}", body_size_arg, orig_len));
        self.set_http_request_header("x-go14-s5-orig-len", Some(&orig_len.to_string()));
        self.set_http_request_header("x-go14-s5-body-size-arg", Some(&body_size_arg.to_string()));
        if let Some(new_body) = rewrite_quoted_int(&body, b"\"limit\"") {
            self.set_http_request_body(0, orig_len, &new_body);
            self.set_http_request_header("content-length", Some(&new_body.len().to_string()));
            // framing: a stale transfer-encoding must not accompany the new content-length (I-3) [VERIFY-BUILD]
            if self.get_http_request_header("transfer-encoding").is_some() {
                self.set_http_request_header("transfer-encoding", None);
            }
            self.set_http_request_header("x-go14-s5-new-len", Some(&new_body.len().to_string()));
        }
    }
}

impl HttpContext for Probe {
    fn on_http_request_headers(&mut self, _num_headers: usize, end_of_stream: bool) -> Action {
        if !self.cfg.tag.is_empty() {
            let tag = self.cfg.tag.clone();
            self.add_http_request_header("x-go14-version", &tag);
        }
        match self.cfg.mode.as_str() {
            "s2" => {
                self.add_http_request_header("x-go14-ran", "1");
                if let Some(id) = self.ids.s2_runs {
                    let _ = hostcalls::increment_metric(id, 1);
                }
                Action::Continue
            }
            "s3" | "s4" | "s5" | "s10" => {
                log(&format!("go14-{} headers eos={}", self.cfg.mode, end_of_stream));
                Self::pause_until_eos(end_of_stream)
            }
            _ => Action::Continue,
        }
    }

    fn on_http_request_body(&mut self, body_size: usize, end_of_stream: bool) -> Action {
        match self.cfg.mode.as_str() {
            "s3" | "s4" => {
                log(&format!("go14-{} body body_size={} eos={}", self.cfg.mode, body_size, end_of_stream));
                Self::pause_until_eos(end_of_stream)
            }
            "s5" => {
                if !end_of_stream {
                    return Action::Pause;
                }
                self.rewrite(body_size);
                Action::Continue
            }
            "s10" => {
                self.observe(body_size, end_of_stream);
                Self::pause_until_eos(end_of_stream)
            }
            "s10c" => {
                self.observe(body_size, end_of_stream);
                Action::Continue
            }
            _ => Action::Continue,
        }
    }
}

/// Replace `"key": "<canonical integer>"` by the bare integer. Canonical means
/// `0` or 1-9 digits without a leading zero (the `int_from_lexical` shape).
fn rewrite_quoted_int(body: &[u8], key: &[u8]) -> Option<Vec<u8>> {
    let start = body.windows(key.len()).position(|w| w == key)?;
    let mut i = start + key.len();
    let skip_ws = |mut j: usize| {
        while j < body.len() && matches!(body[j], b' ' | b'\t' | b'\r' | b'\n') {
            j += 1;
        }
        j
    };
    i = skip_ws(i);
    if body.get(i) != Some(&b':') {
        return None;
    }
    i = skip_ws(i + 1);
    if body.get(i) != Some(&b'"') {
        return None;
    }
    let open = i;
    let digits_start = i + 1;
    let mut j = digits_start;
    while j < body.len() && body[j].is_ascii_digit() {
        j += 1;
    }
    let digits = &body[digits_start..j];
    if body.get(j) != Some(&b'"') || digits.is_empty() || digits.len() > 9 {
        return None;
    }
    if digits.len() > 1 && digits[0] == b'0' {
        return None;
    }
    let mut out = Vec::with_capacity(body.len());
    out.extend_from_slice(&body[..open]);
    out.extend_from_slice(digits);
    out.extend_from_slice(&body[j + 1..]);
    Some(out)
}
