//! Raw Proxy-Wasm ABI 0.2.1 (D-13 = R, task 1). The only crate in the repository allowed `unsafe`.
//!
//! - `types`: platform-neutral enums, the `MetricsHost` trait and the header-map decoder.
//! - `hostcalls` (wasm32 only): `extern "C"` imports for exactly the host calls the interpreters need,
//!   each behind a safe function. A call that is never made is never imported, so the module's import
//!   section is the allowlist the code actually uses. `proxy_send_local_response` is not declared anywhere.
//! - `dispatch` (wasm32 only): the exported `proxy_on_*` lifecycle and the allocator.
//!
//! `unsafe` is denied crate-wide and allowed in exactly the two wasm32 modules, each with `SAFETY` notes.
#![deny(unsafe_code)]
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

pub mod types;
pub use types::{Action, BufferKind, HeaderPairs, HostError, LogLevel, MapKind, MetricId, MetricKind, MetricsHost};

#[cfg(target_arch = "wasm32")]
pub mod hostcalls;
#[cfg(all(target_arch = "wasm32", feature = "local-reply"))]
pub mod local_reply;
#[cfg(target_arch = "wasm32")]
mod dispatch;
#[cfg(target_arch = "wasm32")]
pub use dispatch::{register, RootContext, StreamContext};

/// Declare the plugin factory and export `_start`, which runs once when the VM starts.
/// `$factory` is `fn(root_context_id: u32) -> Box<dyn wg_abi::RootContext>`.
#[cfg(target_arch = "wasm32")]
#[macro_export]
macro_rules! export_plugin {
    ($factory:path) => {
        #[no_mangle]
        pub extern "C" fn _start() {
            $crate::register($factory);
        }
    };
}
