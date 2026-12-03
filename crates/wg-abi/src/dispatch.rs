//! Exported `proxy_on_*` lifecycle, allocator and context table. wasm32 only.
//!
//! SAFETY (whole module): `wasm32-unknown-unknown` runs one thread per VM, and the host never calls an
//! export from inside another export or from a host call we make, so the single `Dispatcher` below is
//! never aliased. This is the one piece of global state in the repository; it holds only the context
//! table. Counters and configuration live in the root contexts it owns.
#![allow(unsafe_code)]

use crate::types::Action;
use core::cell::UnsafeCell;
use std::collections::BTreeMap;

/// One per plugin configuration. Created by the factory when the host creates a root context.
pub trait RootContext {
    fn on_vm_start(&mut self, _vm_configuration_size: usize) -> bool {
        true
    }
    fn on_configure(&mut self, _plugin_configuration_size: usize) -> bool {
        true
    }
    /// A new HTTP stream. `None` means "do nothing": every callback then continues.
    fn create_stream(&mut self, _context_id: u32) -> Option<Box<dyn StreamContext>> {
        None
    }
}

/// One per HTTP stream.
pub trait StreamContext {
    fn on_request_headers(&mut self, _num_headers: usize, _end_of_stream: bool) -> Action {
        Action::Continue
    }
    fn on_request_body(&mut self, _body_size: usize, _end_of_stream: bool) -> Action {
        Action::Continue
    }
    fn on_request_trailers(&mut self, _num_trailers: usize) -> Action {
        Action::Continue
    }
    fn on_response_headers(&mut self, _num_headers: usize, _end_of_stream: bool) -> Action {
        Action::Continue
    }
    fn on_log(&mut self) {}
    fn on_done(&mut self) -> bool {
        true
    }
    /// The host is deleting the context. Called even when `on_done` never ran (trap, reload).
    fn on_delete(&mut self) {}
}

type Factory = fn(u32) -> Box<dyn RootContext>;

#[derive(Default)]
struct Dispatcher {
    factory: Option<Factory>,
    roots: BTreeMap<u32, Box<dyn RootContext>>,
    streams: BTreeMap<u32, Box<dyn StreamContext>>,
}

struct Slot(UnsafeCell<Option<Dispatcher>>);
// SAFETY: see the module note (single-threaded VM, no re-entry).
unsafe impl Sync for Slot {}
static DISPATCHER: Slot = Slot(UnsafeCell::new(None));

fn with<R>(f: impl FnOnce(&mut Dispatcher) -> R) -> R {
    // SAFETY: see the module note; the reference does not escape `f`.
    let slot = unsafe { &mut *DISPATCHER.0.get() };
    f(slot.get_or_insert_with(Dispatcher::default))
}

pub fn register(factory: Factory) {
    with(|d| d.factory = Some(factory));
}

/// The host allocates return buffers here (`proxy_on_memory_allocate`), then fills them.
fn allocate(size: usize) -> *mut u8 {
    Box::into_raw(vec![0u8; size].into_boxed_slice()) as *mut u8
}

#[export_name = "proxy_on_memory_allocate"]
pub extern "C" fn proxy_on_memory_allocate(size: usize) -> *mut u8 {
    allocate(size)
}

/// Older hosts look the allocator up as `malloc`; the Rust SDK exports it under that name too.
#[export_name = "malloc"]
pub extern "C" fn malloc(size: usize) -> *mut u8 {
    allocate(size)
}

#[no_mangle]
pub extern "C" fn proxy_abi_version_0_2_1() {}

#[no_mangle]
pub extern "C" fn proxy_on_context_create(context_id: u32, root_context_id: u32) {
    with(|d| {
        if root_context_id == 0 {
            if let Some(factory) = d.factory {
                d.roots.insert(context_id, factory(context_id));
            }
        } else if let Some(stream) = d.roots.get_mut(&root_context_id).and_then(|r| r.create_stream(context_id)) {
            d.streams.insert(context_id, stream);
        }
    });
}

#[no_mangle]
pub extern "C" fn proxy_on_vm_start(context_id: u32, vm_configuration_size: usize) -> bool {
    with(|d| d.roots.get_mut(&context_id).is_none_or(|r| r.on_vm_start(vm_configuration_size)))
}

#[no_mangle]
pub extern "C" fn proxy_on_configure(context_id: u32, plugin_configuration_size: usize) -> bool {
    with(|d| d.roots.get_mut(&context_id).is_none_or(|r| r.on_configure(plugin_configuration_size)))
}

#[no_mangle]
pub extern "C" fn proxy_on_request_headers(context_id: u32, num_headers: usize, end_of_stream: bool) -> Action {
    with(|d| d.streams.get_mut(&context_id).map_or(Action::Continue, |s| s.on_request_headers(num_headers, end_of_stream)))
}

#[no_mangle]
pub extern "C" fn proxy_on_request_body(context_id: u32, body_size: usize, end_of_stream: bool) -> Action {
    with(|d| d.streams.get_mut(&context_id).map_or(Action::Continue, |s| s.on_request_body(body_size, end_of_stream)))
}

#[no_mangle]
pub extern "C" fn proxy_on_request_trailers(context_id: u32, num_trailers: usize) -> Action {
    with(|d| d.streams.get_mut(&context_id).map_or(Action::Continue, |s| s.on_request_trailers(num_trailers)))
}

#[no_mangle]
pub extern "C" fn proxy_on_response_headers(context_id: u32, num_headers: usize, end_of_stream: bool) -> Action {
    with(|d| d.streams.get_mut(&context_id).map_or(Action::Continue, |s| s.on_response_headers(num_headers, end_of_stream)))
}

#[no_mangle]
pub extern "C" fn proxy_on_log(context_id: u32) {
    with(|d| {
        if let Some(s) = d.streams.get_mut(&context_id) {
            s.on_log();
        }
    });
}

#[no_mangle]
pub extern "C" fn proxy_on_done(context_id: u32) -> bool {
    with(|d| d.streams.get_mut(&context_id).is_none_or(|s| s.on_done()))
}

#[no_mangle]
pub extern "C" fn proxy_on_delete(context_id: u32) {
    with(|d| {
        if let Some(mut s) = d.streams.remove(&context_id) {
            s.on_delete();
        } else {
            d.roots.remove(&context_id);
        }
    });
}
