//! Root context logic: `on_configure` and stream creation (REQ-A-06 via REQ-N-01.1, REQ-N-09.2).

use std::rc::Rc;

use wg_abi::LogLevel;

use crate::config::ModuleConfig;
use crate::host::Host;
use crate::metrics::{self, bump};
use crate::stream::{Shared, Stream};

#[derive(Default)]
pub struct Root {
    cfg: Option<Rc<ModuleConfig>>,
    shared: Option<Rc<Shared>>,
}

impl Root {
    pub fn new() -> Self {
        Root::default()
    }

    /// Define the metrics once, count `wg.on_configure`, then read and validate the plugin configuration.
    /// `false` rejects the configuration (the plugin then fails to load and FAIL_OPEN passes traffic).
    pub fn on_configure<H: Host>(&mut self, host: &H) -> bool {
        let shared = match &self.shared {
            Some(s) => Rc::clone(s),
            None => {
                let s = Rc::new(Shared::new(metrics::define(host)));
                self.shared = Some(Rc::clone(&s));
                s
            }
        };
        // Counted before validation so WORKERS_READY sees every configure call, even a rejected one.
        bump(host, shared.ids.on_configure, 1);
        let bytes = match host.plugin_configuration() {
            Ok(b) => b,
            Err(_) => {
                host.log(LogLevel::Error, "wg-block: plugin configuration unavailable");
                self.cfg = None;
                return false;
            }
        };
        match ModuleConfig::parse(&bytes) {
            Ok(cfg) => {
                self.cfg = Some(Rc::new(cfg));
                true
            }
            Err(e) => {
                host.log(LogLevel::Error, &format!("wg-block: {e}"));
                self.cfg = None;
                false
            }
        }
    }

    /// A stream context, or `None` while there is no valid configuration (every callback then continues).
    pub fn new_stream(&self) -> Option<Stream> {
        Some(Stream::new(Rc::clone(self.cfg.as_ref()?), Rc::clone(self.shared.as_ref()?)))
    }

    pub fn config(&self) -> Option<&Rc<ModuleConfig>> {
        self.cfg.as_ref()
    }

    pub fn shared(&self) -> Option<&Rc<Shared>> {
        self.shared.as_ref()
    }
}
