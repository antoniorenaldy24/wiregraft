//! Host imports (`env` module) behind safe functions. wasm32 only.
//!
//! SAFETY (whole module): the host writes through the out-pointers we pass and, for returned
//! buffers, allocates them by calling our `proxy_on_memory_allocate` export, so every returned
//! `(ptr, len)` is a live allocation made by `dispatch::allocate` with capacity exactly `len`.
//! `take` is the only place that turns such a pair back into a `Vec`.
#![allow(unsafe_code)]

use crate::types::{parse_header_pairs, BufferKind, HeaderPairs, HostError, LogLevel, MapKind, MetricId, MetricKind};
use core::ptr::null_mut;

#[link(wasm_import_module = "env")]
extern "C" {
    fn proxy_log(level: u32, data: *const u8, size: usize) -> u32;
    fn proxy_get_current_time_nanoseconds(ret: *mut u64) -> u32;
    fn proxy_get_buffer_bytes(kind: u32, start: usize, max: usize, ret_data: *mut *mut u8, ret_size: *mut usize) -> u32;
    fn proxy_set_buffer_bytes(kind: u32, start: usize, size: usize, data: *const u8, len: usize) -> u32;
    fn proxy_get_header_map_value(map: u32, key: *const u8, key_len: usize, ret_data: *mut *mut u8, ret_size: *mut usize) -> u32;
    fn proxy_get_header_map_pairs(map: u32, ret_data: *mut *mut u8, ret_size: *mut usize) -> u32;
    fn proxy_replace_header_map_value(map: u32, key: *const u8, key_len: usize, value: *const u8, value_len: usize) -> u32;
    fn proxy_add_header_map_value(map: u32, key: *const u8, key_len: usize, value: *const u8, value_len: usize) -> u32;
    fn proxy_define_metric(kind: u32, name: *const u8, name_len: usize, ret_id: *mut u32) -> u32;
    fn proxy_increment_metric(id: u32, offset: i64) -> u32;
}

fn check(status: u32) -> Result<(), HostError> {
    if status == 0 {
        Ok(())
    } else {
        Err(HostError::from_status(status))
    }
}

/// Take ownership of a host-returned buffer. A null pointer is an empty buffer.
fn take(ptr: *mut u8, len: usize) -> Vec<u8> {
    if ptr.is_null() {
        return Vec::new();
    }
    // SAFETY: see the module note; `ptr` came from `allocate(len)`, an exactly-`len` allocation of `u8`.
    unsafe { Vec::from_raw_parts(ptr, len, len) }
}

pub fn log(level: LogLevel, message: &str) {
    // SAFETY: pointer and length describe `message`, which outlives the call.
    let _ = unsafe { proxy_log(level as u32, message.as_ptr(), message.len()) };
}

pub fn current_time_ns() -> Result<u64, HostError> {
    let mut now = 0u64;
    // SAFETY: `now` is a valid out-pointer for the call.
    check(unsafe { proxy_get_current_time_nanoseconds(&mut now) })?;
    Ok(now)
}

pub fn get_buffer(kind: BufferKind, start: usize, max: usize) -> Result<Vec<u8>, HostError> {
    let (mut data, mut size) = (null_mut::<u8>(), 0usize);
    // SAFETY: out-pointers are valid locals.
    check(unsafe { proxy_get_buffer_bytes(kind as u32, start, max, &mut data, &mut size) })?;
    Ok(take(data, size))
}

/// Replace `[start, start + size)` of the buffer with `value`.
pub fn set_buffer(kind: BufferKind, start: usize, size: usize, value: &[u8]) -> Result<(), HostError> {
    // SAFETY: pointer and length describe `value`, which outlives the call.
    check(unsafe { proxy_set_buffer_bytes(kind as u32, start, size, value.as_ptr(), value.len()) })
}

pub fn header_value(map: MapKind, key: &str) -> Result<Option<Vec<u8>>, HostError> {
    let (mut data, mut size) = (null_mut::<u8>(), 0usize);
    // SAFETY: key pointer/length describe `key`; out-pointers are valid locals.
    match unsafe { proxy_get_header_map_value(map as u32, key.as_ptr(), key.len(), &mut data, &mut size) } {
        0 => Ok(Some(take(data, size))),
        1 => Ok(None),
        status => Err(HostError::from_status(status)),
    }
}

pub fn header_pairs(map: MapKind) -> Result<HeaderPairs, HostError> {
    let (mut data, mut size) = (null_mut::<u8>(), 0usize);
    // SAFETY: out-pointers are valid locals.
    check(unsafe { proxy_get_header_map_pairs(map as u32, &mut data, &mut size) })?;
    parse_header_pairs(&take(data, size)).ok_or(HostError::Unavailable)
}

pub fn replace_header(map: MapKind, key: &str, value: &[u8]) -> Result<(), HostError> {
    // SAFETY: pointers and lengths describe `key` and `value`, which outlive the call.
    check(unsafe { proxy_replace_header_map_value(map as u32, key.as_ptr(), key.len(), value.as_ptr(), value.len()) })
}

pub fn add_header(map: MapKind, key: &str, value: &[u8]) -> Result<(), HostError> {
    // SAFETY: pointers and lengths describe `key` and `value`, which outlive the call.
    check(unsafe { proxy_add_header_map_value(map as u32, key.as_ptr(), key.len(), value.as_ptr(), value.len()) })
}

pub fn define_metric(kind: MetricKind, name: &str) -> Result<MetricId, HostError> {
    let mut id = 0u32;
    // SAFETY: name pointer/length describe `name`; `id` is a valid out-pointer.
    check(unsafe { proxy_define_metric(kind as u32, name.as_ptr(), name.len(), &mut id) })?;
    Ok(MetricId(id))
}

pub fn increment_metric(id: MetricId, delta: i64) -> Result<(), HostError> {
    // SAFETY: plain integers.
    check(unsafe { proxy_increment_metric(id.0, delta) })
}
