//! How the MCP server reaches `wg-api`: a `POST` of a JSON body to one of the §8.4 paths.
//!
//! The HTTP implementation speaks HTTPS (rustls, webpki roots) to the configured `wg-api` and nothing
//! else: plain HTTP only to a loopback host, no redirects, no proxy from the environment, response
//! bodies capped at 1 MiB. The D1 token goes only to the `/api/v1/d1/*` endpoints and is never logged.

use std::io::Read;
use std::time::Duration;

use serde_json::Value;

/// The D1 endpoints the tools use, and the public stateless `/tier` (design §8.4).
pub const PATH_IR_SUGGEST: &str = "/api/v1/d1/ir_suggest";
pub const PATH_VERIFY: &str = "/api/v1/d1/verify";
pub const PATH_ACTIVATE_OBSERVE: &str = "/api/v1/d1/activate_observe";
pub const PATH_STATUS: &str = "/api/v1/d1/status";
pub const PATH_TIER: &str = "/api/v1/tier";

/// Every path the server may call. Nothing that enforces, approves, signs or revokes is here.
pub const ALLOWED_PATHS: [&str; 5] = [PATH_IR_SUGGEST, PATH_VERIFY, PATH_ACTIVATE_OBSERVE, PATH_STATUS, PATH_TIER];

pub const MAX_RESPONSE_BYTES: usize = 1 << 20;

#[derive(Debug, Clone, PartialEq)]
pub struct ApiReply {
    pub status: u16,
    pub body: Value,
}

pub trait Backend {
    /// `POST path` with a JSON body. `Err` is a transport failure (no HTTP status).
    fn post(&mut self, path: &str, body: &Value) -> Result<ApiReply, String>;
}

/// A backend that has no `wg-api` configured: every call fails with the same message.
#[derive(Debug, Clone, Default)]
pub struct NoBackend;

impl Backend for NoBackend {
    fn post(&mut self, _path: &str, _body: &Value) -> Result<ApiReply, String> {
        Err("no wg-api configured (start wg-mcp with --api-url and --token-file)".into())
    }
}

/// Is `host` a loopback name or address?
pub fn is_loopback(host: &str) -> bool {
    let h = host.trim_start_matches('[').trim_end_matches(']');
    if h.eq_ignore_ascii_case("localhost") || h == "::1" {
        return true;
    }
    match h.parse::<std::net::Ipv4Addr>() {
        Ok(ip) => ip.is_loopback(),
        Err(_) => false,
    }
}

/// Check and normalize the `wg-api` base URL: `https://host[:port]`, or `http://` to loopback only.
/// No user info, path, query or fragment.
pub fn check_base_url(url: &str) -> Result<String, String> {
    let (scheme, rest) = url.split_once("://").ok_or("the wg-api URL needs a scheme")?;
    let rest = rest.strip_suffix('/').unwrap_or(rest);
    if rest.is_empty() || rest.contains(['/', '?', '#', '@', ' ', '\\']) || rest.chars().any(|c| c.is_control()) {
        return Err("the wg-api URL must be scheme://host[:port] with no user info, path or query".into());
    }
    let host = if let Some(v6) = rest.strip_prefix('[') {
        let end = v6.find(']').ok_or("unterminated IPv6 host")?;
        v6.get(..end).unwrap_or("")
    } else {
        rest.split(':').next().unwrap_or("")
    };
    if host.is_empty() {
        return Err("the wg-api URL has no host".into());
    }
    match scheme {
        "https" => Ok(format!("https://{rest}")),
        "http" if is_loopback(host) => Ok(format!("http://{rest}")),
        "http" => Err("plain http is allowed to a loopback host only; use https".into()),
        _ => Err("the wg-api URL scheme must be https".into()),
    }
}

/// Check a D1 token: non-empty, printable ASCII without spaces (it goes into a header).
pub fn check_token(token: &str) -> Result<(), String> {
    if token.is_empty() {
        return Err("the D1 token file is empty".into());
    }
    if !token.bytes().all(|b| b.is_ascii_graphic()) {
        return Err("the D1 token must be printable ASCII without spaces".into());
    }
    Ok(())
}

pub struct HttpBackend {
    agent: ureq::Agent,
    base: String,
    token: Option<String>,
}

impl std::fmt::Debug for HttpBackend {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // Never print the token.
        f.debug_struct("HttpBackend").field("base", &self.base).field("token", &self.token.as_ref().map(|_| "<set>")).finish()
    }
}

impl HttpBackend {
    pub fn new(api_url: &str, token: Option<String>, timeout: Duration) -> Result<HttpBackend, String> {
        let base = check_base_url(api_url)?;
        if let Some(t) = &token {
            check_token(t)?;
        }
        let agent = ureq::AgentBuilder::new().timeout(timeout).redirects(0).try_proxy_from_env(false).build();
        Ok(HttpBackend { agent, base, token })
    }

    pub fn base(&self) -> &str {
        &self.base
    }

    pub fn has_token(&self) -> bool {
        self.token.is_some()
    }
}

fn read_body(resp: ureq::Response) -> Result<ApiReply, String> {
    let status = resp.status();
    let mut buf = Vec::new();
    resp.into_reader()
        .take(u64::try_from(MAX_RESPONSE_BYTES).unwrap_or(u64::MAX).saturating_add(1))
        .read_to_end(&mut buf)
        .map_err(|e| format!("reading the wg-api response: {}", e.kind()))?;
    if buf.len() > MAX_RESPONSE_BYTES {
        return Err("the wg-api response is over 1 MiB".into());
    }
    let body = if buf.is_empty() { Value::Null } else { serde_json::from_slice(&buf).map_err(|_| format!("wg-api answered {status} with a body that is not JSON"))? };
    Ok(ApiReply { status, body })
}

impl Backend for HttpBackend {
    fn post(&mut self, path: &str, body: &Value) -> Result<ApiReply, String> {
        if !ALLOWED_PATHS.contains(&path) {
            return Err(format!("{path} is not a path this server calls"));
        }
        let bytes = serde_json::to_vec(body).map_err(|e| e.to_string())?;
        let mut req = self.agent.post(&format!("{}{path}", self.base)).set("content-type", "application/json").set("accept", "application/json");
        if path.starts_with("/api/v1/d1/") {
            let t = self.token.as_deref().ok_or("no D1 token configured (--token-file)")?;
            req = req.set("authorization", &format!("Bearer {t}"));
        }
        match req.send_bytes(&bytes) {
            Ok(resp) => read_body(resp),
            Err(ureq::Error::Status(_, resp)) => read_body(resp),
            // The transport error names the host and the kind of failure, never the token.
            Err(ureq::Error::Transport(t)) => Err(format!("cannot reach wg-api: {}", t.kind())),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn https_or_loopback_http_only() {
        assert_eq!(check_base_url("https://wg-api.example:8443/").unwrap(), "https://wg-api.example:8443");
        assert_eq!(check_base_url("http://127.0.0.1:9000").unwrap(), "http://127.0.0.1:9000");
        assert_eq!(check_base_url("http://localhost").unwrap(), "http://localhost");
        assert_eq!(check_base_url("http://[::1]:80").unwrap(), "http://[::1]:80");
        for bad in ["http://wg-api.example", "ftp://x", "https://", "https://u:p@host", "https://host/api", "https://host?x", "wg-api", "http://127.0.0.1.evil"] {
            assert!(check_base_url(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn tokens_are_header_safe_and_never_printed() {
        assert!(check_token("").is_err());
        assert!(check_token("a b").is_err());
        assert!(check_token("a\r\nx: y").is_err());
        let b = HttpBackend::new("https://wg-api.example", Some("s3cret-token".into()), Duration::from_secs(1)).unwrap();
        assert!(!format!("{b:?}").contains("s3cret"));
    }

    #[test]
    fn only_the_five_paths() {
        let mut b = HttpBackend::new("http://127.0.0.1:9", None, Duration::from_millis(50)).unwrap();
        assert!(b.post("/api/v1/approvals", &Value::Null).unwrap_err().contains("not a path"));
        assert!(b.post(PATH_STATUS, &Value::Null).unwrap_err().contains("no D1 token"));
    }
}
