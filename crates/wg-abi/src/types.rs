//! Platform-neutral ABI types. Numeric values are the Proxy-Wasm ABI 0.2.1 constants.

/// Return value of `proxy_on_request_*` callbacks. `Pause` means StopIteration from the header
/// callback and StopIterationAndBuffer from a body callback.
#[repr(u32)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    Continue = 0,
    Pause = 1,
}

#[repr(u32)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LogLevel {
    Trace = 0,
    Debug = 1,
    Info = 2,
    Warn = 3,
    Error = 4,
    Critical = 5,
}

#[repr(u32)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MetricKind {
    Counter = 0,
    Gauge = 1,
    Histogram = 2,
}

#[repr(u32)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BufferKind {
    HttpRequestBody = 0,
    PluginConfiguration = 7,
}

#[repr(u32)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MapKind {
    RequestHeaders = 0,
    ResponseHeaders = 2,
}

/// Decoded header map: (name, value) byte pairs in host order.
pub type HeaderPairs = Vec<(Vec<u8>, Vec<u8>)>;

/// Handle returned by `proxy_define_metric`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct MetricId(pub u32);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HostError {
    /// The host reported "not found" (status 1).
    NotFound,
    /// Any other non-zero status, kept for logs.
    Status(u32),
    /// The call is not available (host model, or malformed data from the host).
    Unavailable,
}

impl HostError {
    pub fn from_status(status: u32) -> HostError {
        if status == 1 {
            HostError::NotFound
        } else {
            HostError::Status(status)
        }
    }
}

/// The host calls every module needs: metrics and log. `wg-passthrough` uses nothing else.
pub trait MetricsHost {
    fn define_metric(&self, kind: MetricKind, name: &str) -> Result<MetricId, HostError>;
    fn increment_metric(&self, id: MetricId, delta: i64);
    fn log(&self, level: LogLevel, message: &str);
}

/// Decode the host's serialized header map: `u32 count`, `count` pairs of `(u32 key_len, u32 value_len)`,
/// then each key and each value followed by a NUL byte. Returns `None` for any inconsistent input.
pub fn parse_header_pairs(data: &[u8]) -> Option<HeaderPairs> {
    fn u32_at(data: &[u8], at: usize) -> Option<usize> {
        let bytes: [u8; 4] = data.get(at..at.checked_add(4)?)?.try_into().ok()?;
        usize::try_from(u32::from_le_bytes(bytes)).ok()
    }
    let count = u32_at(data, 0)?;
    // Each pair needs at least 8 bytes of lengths and 2 NULs: reject absurd counts before allocating.
    if count.checked_mul(10)? > data.len() {
        return None;
    }
    let mut sizes = Vec::with_capacity(count);
    let mut cursor = 4usize;
    for _ in 0..count {
        sizes.push((u32_at(data, cursor)?, u32_at(data, cursor.checked_add(4)?)?));
        cursor = cursor.checked_add(8)?;
    }
    let mut pairs = Vec::with_capacity(count);
    for (key_len, value_len) in sizes {
        let key_end = cursor.checked_add(key_len)?;
        let key = data.get(cursor..key_end)?.to_vec();
        if *data.get(key_end)? != 0 {
            return None;
        }
        let value_start = key_end.checked_add(1)?;
        let value_end = value_start.checked_add(value_len)?;
        let value = data.get(value_start..value_end)?.to_vec();
        if *data.get(value_end)? != 0 {
            return None;
        }
        cursor = value_end.checked_add(1)?;
        pairs.push((key, value));
    }
    Some(pairs)
}

/// Encode a header map in the host's serialized form (the inverse of `parse_header_pairs`).
/// Lengths are `u32`; a header too large for that is dropped rather than truncated.
pub fn serialize_header_pairs(pairs: &[(&str, &str)]) -> Vec<u8> {
    let usable: Vec<&(&str, &str)> = pairs
        .iter()
        .filter(|(k, v)| u32::try_from(k.len()).is_ok() && u32::try_from(v.len()).is_ok())
        .collect();
    let mut out = u32::try_from(usable.len()).unwrap_or(0).to_le_bytes().to_vec();
    for (k, v) in &usable {
        out.extend_from_slice(&u32::try_from(k.len()).unwrap_or(0).to_le_bytes());
        out.extend_from_slice(&u32::try_from(v.len()).unwrap_or(0).to_le_bytes());
    }
    for (k, v) in &usable {
        out.extend_from_slice(k.as_bytes());
        out.push(0);
        out.extend_from_slice(v.as_bytes());
        out.push(0);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn serialize_round_trips_through_the_parser() {
        let pairs = [("content-type", "application/problem+json"), ("x-wiregraft-action", "block"), ("empty", "")];
        let decoded = parse_header_pairs(&serialize_header_pairs(&pairs)).unwrap();
        let want: Vec<(Vec<u8>, Vec<u8>)> = pairs.iter().map(|(k, v)| (k.as_bytes().to_vec(), v.as_bytes().to_vec())).collect();
        assert_eq!(decoded, want);
        assert_eq!(parse_header_pairs(&serialize_header_pairs(&[])).unwrap(), vec![]);
    }

    fn serialize(pairs: &[(&str, &str)]) -> Vec<u8> {
        let mut out = (pairs.len() as u32).to_le_bytes().to_vec();
        for (k, v) in pairs {
            out.extend_from_slice(&(k.len() as u32).to_le_bytes());
            out.extend_from_slice(&(v.len() as u32).to_le_bytes());
        }
        for (k, v) in pairs {
            out.extend_from_slice(k.as_bytes());
            out.push(0);
            out.extend_from_slice(v.as_bytes());
            out.push(0);
        }
        out
    }

    #[test]
    fn decodes_what_the_host_sends() {
        let data = serialize(&[(":path", "/a?b"), ("content-type", ""), ("x", "y z")]);
        let pairs = parse_header_pairs(&data).unwrap();
        assert_eq!(pairs.len(), 3);
        assert_eq!(pairs[0], (b":path".to_vec(), b"/a?b".to_vec()));
        assert_eq!(pairs[1].1, b"");
        assert_eq!(parse_header_pairs(&serialize(&[])).unwrap(), vec![]);
    }

    #[test]
    fn rejects_every_truncation_and_bad_terminator() {
        let data = serialize(&[("a", "b"), ("cc", "dd")]);
        for n in 0..data.len() {
            assert!(parse_header_pairs(&data[..n]).is_none(), "prefix {n}");
        }
        let mut bad = data.clone();
        let last = bad.len() - 1;
        bad[last] = 1;
        assert!(parse_header_pairs(&bad).is_none());
        // a huge claimed count must not allocate
        assert!(parse_header_pairs(&[0xFF, 0xFF, 0xFF, 0xFF]).is_none());
        assert!(parse_header_pairs(&[]).is_none());
    }

    #[test]
    fn enum_values_match_the_abi() {
        assert_eq!(Action::Pause as u32, 1);
        assert_eq!(BufferKind::PluginConfiguration as u32, 7);
        assert_eq!(MapKind::ResponseHeaders as u32, 2);
        assert_eq!(MetricKind::Gauge as u32, 1);
        assert_eq!(HostError::from_status(1), HostError::NotFound);
        assert_eq!(HostError::from_status(2), HostError::Status(2));
    }
}
