//! The narrow, fixed-schema RPC between `wg-api` (D3b, no keys) and `wg-controller` (D3a), over a Unix
//! socket: one JSON object per line each way (task 1, §4.1).
//!
//! Every message has a closed schema (`deny_unknown_fields`), a version and a size cap. The caller
//! identity is set by `wg-api` from the authenticated request; the controller never reads identity from a
//! body field.

use std::io::{BufRead, Write};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::error::Reject;
use crate::types::Identity;

pub const RPC_VERSION: u32 = 1;
/// Largest request line (wg-api → controller). wg-api itself accepts at most 64 KiB bodies.
pub const MAX_RPC_BYTES: usize = 64 * 1024;
/// Largest response line (controller → wg-api): `Op::Events` pages fit in it (`events::MAX_EVENTS_PAGE_BYTES`).
pub const MAX_RPC_RESPONSE_BYTES: usize = 1024 * 1024;

/// One newline-terminated line read with a size cap.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Line {
    Data(Vec<u8>),
    /// Longer than the cap. The rest of the line was read and dropped, so the next line starts cleanly.
    TooLong,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub enum Op {
    ListGrafts,
    GetGraft { graft_id: String },
    GetCert { sha256: String },
    Events { after_seq: Option<u64>, room_session: Option<String> },
    OpenRoom,
    RoomBreak { room_session: String },
    RoomProbe { room_session: String },
    RoomCheat { room_session: String },
    RoomRetire { room_session: String },
    /// `approver` is the identity `wg-api` authenticated (demo session); keyed identities come from the
    /// signature, auto_demo from policy.
    Approve { approval: Value, approver: Identity },
    IrSuggest { route_id: Option<String> },
    Verify { ir: Value },
    ActivateObserve { graft_id: String },
    Status { graft_id: String },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RpcRequest {
    pub v: u32,
    pub caller: Identity,
    pub op: Op,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RpcResponse {
    pub status: u16,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub code: Option<String>,
    pub body: Value,
}

impl RpcResponse {
    pub fn ok(body: Value) -> RpcResponse {
        RpcResponse { status: 200, code: None, body }
    }

    pub fn accepted(body: Value) -> RpcResponse {
        RpcResponse { status: 202, code: None, body }
    }

    pub fn reject(r: &Reject) -> RpcResponse {
        RpcResponse { status: r.status, code: Some(r.code.to_string()), body: r.to_json() }
    }
}

pub fn decode_request(line: &[u8]) -> Result<RpcRequest, Reject> {
    if line.len() > MAX_RPC_BYTES {
        return Err(crate::error::other::too_large("RPC message over 64 KiB"));
    }
    let req: RpcRequest = serde_json::from_slice(line).map_err(|e| crate::error::other::bad_request(format!("rpc: {e}")))?;
    if req.v != RPC_VERSION {
        return Err(crate::error::other::bad_request(format!("rpc version {} is not {RPC_VERSION}", req.v)));
    }
    Ok(req)
}

fn encode_capped<T: Serialize>(msg: &T, max: usize) -> Result<Vec<u8>, String> {
    let mut v = serde_json::to_vec(msg).map_err(|e| e.to_string())?;
    if v.len() > max {
        return Err(format!("RPC message of {} bytes is over {max}", v.len()));
    }
    v.push(b'\n');
    Ok(v)
}

/// One JSON line of at most `MAX_RPC_RESPONSE_BYTES` (the largest line either side reads).
pub fn encode<T: Serialize>(msg: &T) -> Result<Vec<u8>, String> {
    encode_capped(msg, MAX_RPC_RESPONSE_BYTES)
}

/// A request line: at most `MAX_RPC_BYTES`, what the controller accepts.
pub fn encode_request(req: &RpcRequest) -> Result<Vec<u8>, String> {
    encode_capped(req, MAX_RPC_BYTES)
}

/// Read one `\n`-terminated line of at most `max` bytes (the newline excluded); `None` at end of stream.
/// Memory stays bounded by `max` plus the reader's buffer, whatever the peer sends.
pub fn read_line_capped<R: BufRead>(r: &mut R, max: usize) -> std::io::Result<Option<Line>> {
    let mut buf = Vec::new();
    let mut too_long = false;
    let mut any = false;
    loop {
        let (done, used) = {
            let avail = match r.fill_buf() {
                Ok(b) => b,
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(e) => return Err(e),
            };
            if avail.is_empty() {
                (true, 0)
            } else {
                any = true;
                let (chunk, done, used) = match avail.iter().position(|b| *b == b'\n') {
                    Some(i) => (avail.get(..i).unwrap_or(&[]), true, i.saturating_add(1)),
                    None => (avail, false, avail.len()),
                };
                if !too_long {
                    if buf.len().saturating_add(chunk.len()) > max {
                        too_long = true;
                        buf = Vec::new();
                    } else {
                        buf.extend_from_slice(chunk);
                    }
                }
                (done, used)
            }
        };
        r.consume(used);
        if done {
            break;
        }
    }
    if !any {
        return Ok(None);
    }
    Ok(Some(if too_long { Line::TooLong } else { Line::Data(buf) }))
}

/// Serve one connection: each request line gets one response line. An over-long request is answered with
/// `413` and the connection stays usable.
pub fn serve_stream<S: std::io::Read + Write>(stream: S, handle: &mut dyn FnMut(RpcRequest) -> RpcResponse) -> std::io::Result<()> {
    let mut reader = std::io::BufReader::new(stream);
    while let Some(line) = read_line_capped(&mut reader, MAX_RPC_BYTES)? {
        let resp = match line {
            Line::Data(bytes) => match decode_request(&bytes) {
                Ok(req) => handle(req),
                Err(r) => RpcResponse::reject(&r),
            },
            Line::TooLong => RpcResponse::reject(&crate::error::other::too_large("RPC message over 64 KiB")),
        };
        let out = encode(&resp).unwrap_or_else(|_| b"{\"status\":500,\"code\":\"RESPONSE_TOO_LARGE\",\"body\":null}\n".to_vec());
        reader.get_mut().write_all(&out)?;
        reader.get_mut().flush()?;
    }
    Ok(())
}

/// Client side: anything that can deliver a request and return the response.
pub trait Rpc {
    fn call(&mut self, req: RpcRequest) -> RpcResponse;
}

/// A client over a fresh stream per call (`connect` opens a Unix socket in the container).
pub struct StreamClient<F> {
    pub connect: F,
}

impl<S: std::io::Read + Write, F: FnMut() -> std::io::Result<S>> Rpc for StreamClient<F> {
    fn call(&mut self, req: RpcRequest) -> RpcResponse {
        let fail = |m: String| RpcResponse { status: 503, code: Some("CONTROLLER_UNAVAILABLE".into()), body: serde_json::json!({"error": "CONTROLLER_UNAVAILABLE", "detail": m}) };
        let bytes = match encode_request(&req) {
            Ok(b) => b,
            Err(e) => return fail(e),
        };
        let mut s = match (self.connect)() {
            Ok(s) => s,
            Err(e) => return fail(e.to_string()),
        };
        if let Err(e) = s.write_all(&bytes).and_then(|_| s.flush()) {
            return fail(e.to_string());
        }
        let mut reader = std::io::BufReader::new(s);
        match read_line_capped(&mut reader, MAX_RPC_RESPONSE_BYTES) {
            Ok(Some(Line::Data(line))) => serde_json::from_slice(&line).unwrap_or_else(|e| fail(format!("bad response: {e}"))),
            Ok(Some(Line::TooLong)) => fail(format!("response over {MAX_RPC_RESPONSE_BYTES} bytes")),
            Ok(None) => fail("connection closed".into()),
            Err(e) => fail(e.to_string()),
        }
    }
}
