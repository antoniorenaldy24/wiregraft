//! Minimal HTTP/1.1 for the binaries: request parsing for `wg-api`, response writing, and a client used
//! over a Unix stream (Envoy admin) or a TCP stream (canaries, retire probe). Generic over `Read + Write`
//! so it is tested on any host with in-memory streams.

use std::io::{BufRead, BufReader, Read, Write};

use crate::api::{HttpRequest, HttpResponse};
use crate::error::{other, Reject};

pub const MAX_HEAD: usize = 16 * 1024;

fn reason(status: u16) -> &'static str {
    match status {
        200 => "OK",
        202 => "Accepted",
        400 => "Bad Request",
        401 => "Unauthorized",
        403 => "Forbidden",
        404 => "Not Found",
        405 => "Method Not Allowed",
        409 => "Conflict",
        413 => "Payload Too Large",
        429 => "Too Many Requests",
        500 => "Internal Server Error",
        503 => "Service Unavailable",
        504 => "Gateway Timeout",
        _ => "Status",
    }
}

/// Read one request. Only `content-length` bodies are accepted; chunked requests are refused.
pub fn read_request<R: Read>(r: R, peer_ip: &str, max_body: usize) -> Result<HttpRequest, Reject> {
    let mut reader = BufReader::new(r.take((MAX_HEAD + max_body + 1) as u64));
    let mut head = Vec::new();
    loop {
        let mut line = Vec::new();
        let n = reader.read_until(b'\n', &mut line).map_err(|e| other::bad_request(e.to_string()))?;
        if n == 0 {
            return Err(other::bad_request("connection closed before the request head ended"));
        }
        head.extend_from_slice(&line);
        if head.len() > MAX_HEAD {
            return Err(other::too_large("request head over 16 KiB"));
        }
        if line == b"\r\n" || line == b"\n" {
            break;
        }
    }
    let text = String::from_utf8(head).map_err(|_| other::bad_request("request head is not UTF-8"))?;
    let mut lines = text.lines();
    let mut rl = lines.next().unwrap_or("").split(' ');
    let (method, target) = (rl.next().unwrap_or(""), rl.next().unwrap_or(""));
    if method.is_empty() || !target.starts_with('/') {
        return Err(other::bad_request("bad request line"));
    }
    let mut req = HttpRequest::new(method, target, peer_ip);
    let mut len = 0usize;
    for l in lines.filter(|l| !l.is_empty()) {
        let (k, v) = l.split_once(':').ok_or_else(|| other::bad_request("bad header"))?;
        let k = k.trim().to_ascii_lowercase();
        if k == "transfer-encoding" {
            return Err(other::bad_request("chunked request bodies are not accepted"));
        }
        if k == "content-length" {
            len = v.trim().parse().map_err(|_| other::bad_request("bad content-length"))?;
        }
        req.headers.push((k, v.trim().to_string()));
    }
    if len > max_body {
        return Err(other::too_large("request body too large"));
    }
    let mut body = vec![0u8; len];
    reader.read_exact(&mut body).map_err(|e| other::bad_request(e.to_string()))?;
    req.body = body;
    Ok(req)
}

/// The head of an SSE response. The stream has no `content-length` and is not chunked, so HTTP/1.1 framing
/// (RFC 9112 §6.3) makes the body end when the server closes the connection: the head must say
/// `connection: close`. wg-api closes it after at most 10 minutes; clients resume with `Last-Event-ID`.
pub const SSE_HEAD: &str = "HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\ncache-control: no-store\r\nconnection: close\r\n\r\n";

pub fn write_response<W: Write>(w: &mut W, resp: &HttpResponse) -> std::io::Result<()> {
    if resp.sse.is_some() {
        w.write_all(SSE_HEAD.as_bytes())?;
        w.write_all(&resp.body)?;
        return w.flush();
    }
    write!(w, "HTTP/1.1 {} {}\r\ncontent-type: {}\r\ncontent-length: {}\r\ncache-control: no-store\r\nconnection: close\r\n\r\n", resp.status, reason(resp.status), resp.content_type, resp.body.len())?;
    w.write_all(&resp.body)?;
    w.flush()
}

/// A response as a client sees it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClientResponse {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

impl ClientResponse {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers.iter().find(|(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| v.as_str())
    }
}

/// Send one request with `connection: close` and read the whole response (content-length, chunked, or
/// until close), at most `max` bytes.
pub fn request<S: Read + Write>(s: &mut S, method: &str, host: &str, path: &str, headers: &[(String, String)], body: &[u8], max: usize) -> Result<ClientResponse, String> {
    let mut head = format!("{method} {path} HTTP/1.1\r\nhost: {host}\r\nconnection: close\r\ncontent-length: {}\r\n", body.len());
    for (k, v) in headers {
        head.push_str(&format!("{k}: {v}\r\n"));
    }
    head.push_str("\r\n");
    s.write_all(head.as_bytes()).and_then(|_| s.write_all(body)).and_then(|_| s.flush()).map_err(|e| e.to_string())?;
    let mut raw = Vec::new();
    s.take(max as u64 + 1).read_to_end(&mut raw).map_err(|e| e.to_string())?;
    if raw.len() > max {
        return Err("response too large".into());
    }
    parse_response(&raw)
}

pub fn parse_response(raw: &[u8]) -> Result<ClientResponse, String> {
    let end = raw.windows(4).position(|w| w == b"\r\n\r\n").ok_or("no response head")?;
    let head = std::str::from_utf8(raw.get(..end).unwrap_or(&[])).map_err(|_| "response head is not UTF-8")?;
    let mut lines = head.split("\r\n");
    let status: u16 = lines.next().and_then(|l| l.split(' ').nth(1)).and_then(|s| s.parse().ok()).ok_or("bad status line")?;
    let headers: Vec<(String, String)> = lines.filter_map(|l| l.split_once(':')).map(|(k, v)| (k.trim().to_ascii_lowercase(), v.trim().to_string())).collect();
    let rest = raw.get(end + 4..).unwrap_or(&[]);
    let chunked = headers.iter().any(|(k, v)| k == "transfer-encoding" && v.to_ascii_lowercase().contains("chunked"));
    let body = if chunked {
        let mut out = Vec::new();
        let mut r = rest;
        loop {
            let eol = r.windows(2).position(|w| w == b"\r\n").ok_or("bad chunk")?;
            let size = usize::from_str_radix(std::str::from_utf8(r.get(..eol).unwrap_or(&[])).map_err(|_| "bad chunk")?.split(';').next().unwrap_or("").trim(), 16).map_err(|_| "bad chunk size")?;
            r = r.get(eol + 2..).ok_or("bad chunk")?;
            if size == 0 {
                break;
            }
            out.extend_from_slice(r.get(..size).ok_or("short chunk")?);
            r = r.get(size + 2..).unwrap_or(&[]);
        }
        out
    } else {
        match headers.iter().find(|(k, _)| k == "content-length").and_then(|(_, v)| v.parse::<usize>().ok()) {
            Some(n) => rest.get(..n.min(rest.len())).unwrap_or(&[]).to_vec(),
            None => rest.to_vec(),
        }
    };
    Ok(ClientResponse { status, headers, body })
}
