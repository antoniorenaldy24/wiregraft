//! Request eligibility (REQ-N-02, REQ-N-08; design §7.3 step 3, §5.3 rules 8, 9, 11).
//! One function, used identically by OBSERVE and ENFORCE, so both modes bypass the same requests.

use crate::config::ModuleConfig;

/// Why a request is left alone. Deterministic: the first failing check in this order wins.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Bypass {
    /// `:path` (without query) or `:method` is not the route scope.
    Route,
    /// No `content-type`.
    NoContentType,
    /// More than one `content-type` or `content-length`: ambiguous framing or media type.
    AmbiguousHeader,
    /// Media type not declared by the IR (or not UTF-8 text).
    MediaType,
    /// `charset` present and not `utf-8`.
    Charset,
    /// Any `content-encoding`.
    ContentEncoding,
    /// A signed-request header is present.
    Signed,
    /// `Idempotency-Key` on a route that does not compute its fingerprint after parsing.
    Idempotency,
    /// `content-length` is not a plain decimal number.
    BadContentLength,
    /// Declared `content-length` above `MAX_BODY` (counted as `wg.overflow_bypass`).
    Oversize,
}

/// What the stream needs to remember about an eligible request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Eligible {
    /// The request has a `content-length` header (so it must be replaced after a splice, I-3).
    pub has_content_length: bool,
    /// Per-source cap key (`x-envoy-external-address` [VERIFY-BUILD]).
    pub source: String,
    /// Index of the request's media type in the IR's `media_types` (selects the `wg.healthy_mt_*` counter).
    pub media_index: usize,
}

fn is(name: &[u8], want: &str) -> bool {
    name.eq_ignore_ascii_case(want.as_bytes())
}

/// Signed-request headers (§5.3 rule 8): `Signature`, `*-Signature`, `Signature-Input`, `Content-Digest`,
/// `Digest`, `Content-MD5`, `x-amz-content-sha256`, `Authorization: AWS4-HMAC*`.
pub fn is_signed_header(name: &[u8], value: &[u8]) -> bool {
    if is(name, "signature")
        || is(name, "signature-input")
        || is(name, "content-digest")
        || is(name, "digest")
        || is(name, "content-md5")
        || is(name, "x-amz-content-sha256")
    {
        return true;
    }
    if name.len() > 10 {
        let tail = name.get(name.len().saturating_sub(10)..).unwrap_or(&[]);
        if tail.eq_ignore_ascii_case(b"-signature") {
            return true;
        }
    }
    is(name, "authorization") && value.get(..9).is_some_and(|p| p.eq_ignore_ascii_case(b"AWS4-HMAC"))
}

/// The index of the declared media type the `content-type` names, after the charset check.
fn media_ok(value: &[u8], cfg: &ModuleConfig) -> Result<usize, Bypass> {
    let text = std::str::from_utf8(value).map_err(|_| Bypass::MediaType)?;
    let mut parts = text.split(';');
    let media = parts.next().unwrap_or("").trim().to_ascii_lowercase();
    let Some(index) = cfg.media_types.iter().position(|m| m.eq_ignore_ascii_case(&media)) else {
        return Err(Bypass::MediaType);
    };
    for param in parts {
        let Some((name, raw)) = param.split_once('=') else { continue };
        if name.trim().eq_ignore_ascii_case("charset") {
            let v = raw.trim().trim_matches('"');
            if !v.eq_ignore_ascii_case("utf-8") {
                return Err(Bypass::Charset);
            }
        }
    }
    Ok(index)
}

fn parse_length(value: &[u8]) -> Option<u64> {
    let text = std::str::from_utf8(value).ok()?.trim();
    if text.is_empty() || !text.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    text.parse::<u64>().ok()
}

pub fn analyze(pairs: &[(Vec<u8>, Vec<u8>)], cfg: &ModuleConfig) -> Result<Eligible, Bypass> {
    let mut path: Option<&[u8]> = None;
    let mut method: Option<&[u8]> = None;
    let mut content_types: Vec<&[u8]> = Vec::new();
    let mut lengths: Vec<&[u8]> = Vec::new();
    let mut encoded = false;
    let mut signed = false;
    let mut idempotent = false;
    let mut source: Option<&[u8]> = None;
    for (k, v) in pairs {
        let (k, v) = (k.as_slice(), v.as_slice());
        if is(k, ":path") {
            path = Some(v);
        } else if is(k, ":method") {
            method = Some(v);
        } else if is(k, "content-type") {
            content_types.push(v);
        } else if is(k, "content-length") {
            lengths.push(v);
        } else if is(k, "content-encoding") {
            encoded = true;
        } else if is(k, "idempotency-key") || is(k, "x-idempotency-key") {
            idempotent = true;
        } else if is(k, "x-envoy-external-address") {
            source = Some(v);
        }
        if is_signed_header(k, v) {
            signed = true;
        }
    }

    let path_only = path.and_then(|p| p.split(|b| *b == b'?').next());
    if path_only != Some(cfg.path.as_bytes()) || method != Some(cfg.method.as_bytes()) {
        return Err(Bypass::Route);
    }
    let content_type = match content_types.as_slice() {
        [] => return Err(Bypass::NoContentType),
        [one] => *one,
        _ => return Err(Bypass::AmbiguousHeader),
    };
    let media_index = media_ok(content_type, cfg)?;
    if encoded {
        return Err(Bypass::ContentEncoding);
    }
    if signed {
        return Err(Bypass::Signed);
    }
    if idempotent && !cfg.idempotency_post_parse {
        return Err(Bypass::Idempotency);
    }
    let has_content_length = match lengths.as_slice() {
        [] => false,
        [one] => {
            let n = parse_length(one).ok_or(Bypass::BadContentLength)?;
            if usize::try_from(n).map_or(true, |n| n > cfg.limits.max_body) {
                return Err(Bypass::Oversize);
            }
            true
        }
        _ => return Err(Bypass::AmbiguousHeader),
    };
    let source = source
        .map(|s| String::from_utf8_lossy(s).trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "unknown".to_string());
    Ok(Eligible { has_content_length, source, media_index })
}
