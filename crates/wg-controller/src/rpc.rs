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
pub const MAX_RPC_BYTES: usize = 64 * 1024;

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

pub fn encode<T: Serialize>(msg: &T) -> Result<Vec<u8>, String> {
    let mut v = serde_json::to_vec(msg).map_err(|e| e.to_string())?;
    if v.len() > MAX_RPC_BYTES {
        return Err("RPC message over 64 KiB".into());
    }
    v.push(b'\n');
    Ok(v)
}

/// Read one line of at most `MAX_RPC_BYTES`; `None` at end of stream.
pub fn read_line<R: BufRead>(r: &mut R) -> std::io::Result<Option<Vec<u8>>> {
    let mut buf = Vec::new();
    let n = std::io::Read::take(&mut *r, (MAX_RPC_BYTES + 2) as u64).read_until(b'\n', &mut buf)?;
    if n == 0 {
        return Ok(None);
    }
    if buf.last() == Some(&b'\n') {
        buf.pop();
    }
    Ok(Some(buf))
}

/// Serve one connection: each request line gets one response line.
pub fn serve_stream<S: std::io::Read + Write>(stream: S, handle: &mut dyn FnMut(RpcRequest) -> RpcResponse) -> std::io::Result<()> {
    let mut reader = std::io::BufReader::new(stream);
    while let Some(line) = read_line(&mut reader)? {
        let resp = match decode_request(&line) {
            Ok(req) => handle(req),
            Err(r) => RpcResponse::reject(&r),
        };
        let out = encode(&resp).unwrap_or_else(|_| b"{\"status\":500,\"code\":\"INTERNAL\",\"body\":null}\n".to_vec());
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
        let bytes = match encode(&req) {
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
        match read_line(&mut reader) {
            Ok(Some(line)) => serde_json::from_slice(&line).unwrap_or_else(|e| fail(format!("bad response: {e}"))),
            Ok(None) => fail("connection closed".into()),
            Err(e) => fail(e.to_string()),
        }
    }
}
