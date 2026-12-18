use std::{
    borrow::Cow,
    collections::BTreeMap,
    fmt,
    io::Read,
    net::{IpAddr, SocketAddr},
    sync::LazyLock,
};

use crate::api::constants::*;
use axum::body::Bytes;
use flate2::read::{DeflateDecoder, GzDecoder, ZlibDecoder};
use serde_json::{Map, Value};
use uuid::Uuid;

const MAX_REQUEST_BODY_MB_ENV: &str = "AETHER_MAX_REQUEST_BODY_MB";
const MAX_REDACTED_SYNC_RESPONSE_BODY_MB_ENV: &str = "AETHER_MAX_REDACTED_SYNC_RESPONSE_BODY_MB";
const MAX_INTERNAL_BUFFERED_BODY_MB_ENV: &str = "AETHER_MAX_INTERNAL_BUFFERED_BODY_MB";
const TRUSTED_PROXY_CIDRS_ENV: &str = "AETHER_TRUSTED_PROXY_CIDRS";
const DEFAULT_MAX_REQUEST_BODY_BYTES: u64 = 256 * 1024 * 1024;
const DEFAULT_MAX_REDACTED_SYNC_RESPONSE_BODY_BYTES: u64 = 64 * 1024 * 1024;
const DEFAULT_MAX_INTERNAL_BUFFERED_BODY_BYTES: u64 = 64 * 1024 * 1024;
// A finite ceiling remains in force even when an operator uses the historical
// `0`/oversized value to request an effectively unlimited body.  This protects
// direct execution-runtime and internal aggregation paths that do not hold a
// frontdoor body-budget permit.  It does not apply to streaming bodies.
const MAX_CONFIGURED_BUFFERED_BODY_BYTES: u64 = 256 * 1024 * 1024;
const MAX_REQUEST_CONTENT_ENCODINGS: usize = 8;

/// Operator cap applied after Content-Encoding decoding, and to uncompressed
/// bodies as-is. A configured zero disables the optional lower cap, while the
/// finite safety ceiling still prevents an unbounded allocation.
static MAX_REQUEST_BODY_BYTES: LazyLock<u64> = LazyLock::new(|| {
    body_limit_bytes_from_env(MAX_REQUEST_BODY_MB_ENV, DEFAULT_MAX_REQUEST_BODY_BYTES)
});

static MAX_REDACTED_SYNC_RESPONSE_BODY_BYTES: LazyLock<u64> = LazyLock::new(|| {
    body_limit_bytes_from_env(
        MAX_REDACTED_SYNC_RESPONSE_BODY_MB_ENV,
        DEFAULT_MAX_REDACTED_SYNC_RESPONSE_BODY_BYTES,
    )
});

static MAX_INTERNAL_BUFFERED_BODY_BYTES: LazyLock<u64> = LazyLock::new(|| {
    body_limit_bytes_from_env(
        MAX_INTERNAL_BUFFERED_BODY_MB_ENV,
        DEFAULT_MAX_INTERNAL_BUFFERED_BODY_BYTES,
    )
});

fn body_limit_bytes_from_env(name: &str, default_bytes: u64) -> u64 {
    let value = std::env::var(name).ok();
    body_limit_bytes(value.as_deref(), default_bytes)
}

fn body_limit_bytes(value: Option<&str>, default_bytes: u64) -> u64 {
    let configured = match value.map(str::trim).filter(|value| !value.is_empty()) {
        Some("0") => MAX_CONFIGURED_BUFFERED_BODY_BYTES,
        Some(value) => match value.parse::<u64>() {
            Ok(value) if value > 0 => value
                .checked_mul(1024 * 1024)
                .unwrap_or(MAX_CONFIGURED_BUFFERED_BODY_BYTES),
            _ => default_bytes,
        },
        None => default_bytes,
    };
    configured.min(MAX_CONFIGURED_BUFFERED_BODY_BYTES)
}

static TRUSTED_PROXY_CIDRS: LazyLock<Vec<String>> = LazyLock::new(|| {
    std::env::var(TRUSTED_PROXY_CIDRS_ENV)
        .unwrap_or_else(|_| "127.0.0.0/8,::1/128".to_string())
        .split(',')
        .map(str::trim)
        .filter(|value| !value.is_empty() && valid_ip_or_cidr(value))
        .map(ToOwned::to_owned)
        .collect()
});

pub(crate) fn max_request_body_bytes() -> u64 {
    *MAX_REQUEST_BODY_BYTES
}

pub(crate) fn max_redacted_sync_response_body_bytes() -> u64 {
    *MAX_REDACTED_SYNC_RESPONSE_BODY_BYTES
}

pub(crate) fn max_internal_buffered_body_bytes() -> usize {
    usize::try_from(*MAX_INTERNAL_BUFFERED_BODY_BYTES)
        .unwrap_or(usize::MAX)
        .min(usize::try_from(MAX_CONFIGURED_BUFFERED_BODY_BYTES).unwrap_or(usize::MAX))
}

pub(crate) fn extract_or_generate_trace_id(headers: &http::HeaderMap) -> String {
    header_value_str(headers, TRACE_ID_HEADER).unwrap_or_else(|| Uuid::new_v4().to_string())
}

pub(crate) fn header_value_str(headers: &http::HeaderMap, key: &str) -> Option<String> {
    headers
        .get(key)
        .and_then(|value| value.to_str().ok())
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(ToOwned::to_owned)
}

pub(crate) fn header_value_u64(headers: &http::HeaderMap, key: &str) -> Option<u64> {
    header_value_str(headers, key).and_then(|value| value.parse::<u64>().ok())
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct RequestOrigin {
    pub(crate) client_ip: Option<String>,
    pub(crate) user_agent: Option<String>,
    pub(crate) forwarded_headers_trusted: bool,
}

pub(crate) fn request_origin_from_headers(headers: &http::HeaderMap) -> RequestOrigin {
    RequestOrigin {
        client_ip: None,
        user_agent: header_value_str(headers, http::header::USER_AGENT.as_str())
            .map(|value| truncate_chars(value.as_str(), 1_000)),
        forwarded_headers_trusted: false,
    }
}

pub(crate) fn request_origin_from_trusted_headers(headers: &http::HeaderMap) -> RequestOrigin {
    RequestOrigin {
        client_ip: client_ip_from_headers(headers),
        user_agent: header_value_str(headers, http::header::USER_AGENT.as_str())
            .map(|value| truncate_chars(value.as_str(), 1_000)),
        forwarded_headers_trusted: true,
    }
}

pub(crate) fn request_origin_from_headers_and_remote_addr(
    headers: &http::HeaderMap,
    remote_addr: &SocketAddr,
) -> RequestOrigin {
    RequestOrigin {
        client_ip: Some(effective_client_ip(headers, remote_addr).to_string()),
        user_agent: header_value_str(headers, http::header::USER_AGENT.as_str())
            .map(|value| truncate_chars(value.as_str(), 1_000)),
        forwarded_headers_trusted: trusted_proxy_ip(remote_addr.ip()),
    }
}

pub(crate) fn effective_client_ip(headers: &http::HeaderMap, remote_addr: &SocketAddr) -> IpAddr {
    let remote_ip = remote_addr.ip();
    if !trusted_proxy_ip(remote_ip) {
        return remote_ip;
    }

    let forwarded_ips = headers
        .get_all("x-forwarded-for")
        .iter()
        .filter_map(|value| value.to_str().ok())
        .flat_map(|value| value.split(','))
        .filter_map(|segment| segment.trim().parse::<IpAddr>().ok())
        .collect::<Vec<_>>();
    if let Some(client_ip) = forwarded_ips
        .iter()
        .rev()
        .copied()
        .find(|ip| !trusted_proxy_ip(*ip))
    {
        return client_ip;
    }

    let mut real_ip_values = headers.get_all("x-real-ip").iter();
    let real_ip = real_ip_values
        .next()
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.trim().parse::<IpAddr>().ok());
    if real_ip_values.next().is_none() {
        return real_ip.unwrap_or(remote_ip);
    }

    remote_ip
}

pub(crate) fn trusted_proxy_ip(ip: IpAddr) -> bool {
    TRUSTED_PROXY_CIDRS
        .iter()
        .any(|pattern| ip_or_cidr_matches(pattern, ip))
}

fn valid_ip_or_cidr(value: &str) -> bool {
    if value.parse::<IpAddr>().is_ok() {
        return true;
    }
    let Some((network, prefix)) = value.split_once('/') else {
        return false;
    };
    let Ok(network) = network.trim().parse::<IpAddr>() else {
        return false;
    };
    let Ok(prefix) = prefix.trim().parse::<u8>() else {
        return false;
    };
    match network {
        IpAddr::V4(_) => prefix <= 32,
        IpAddr::V6(_) => prefix <= 128,
    }
}

fn ip_or_cidr_matches(pattern: &str, ip: IpAddr) -> bool {
    if let Ok(expected) = pattern.parse::<IpAddr>() {
        return expected == ip;
    }
    let Some((network, prefix)) = pattern.split_once('/') else {
        return false;
    };
    let Ok(prefix) = prefix.trim().parse::<u8>() else {
        return false;
    };
    match (network.trim().parse::<IpAddr>(), ip) {
        (Ok(IpAddr::V4(network)), IpAddr::V4(ip)) if prefix <= 32 => {
            let mask = if prefix == 0 {
                0
            } else {
                u32::MAX << (32 - prefix)
            };
            (u32::from(network) & mask) == (u32::from(ip) & mask)
        }
        (Ok(IpAddr::V6(network)), IpAddr::V6(ip)) if prefix <= 128 => {
            let mask = if prefix == 0 {
                0
            } else {
                u128::MAX << (128 - prefix)
            };
            (u128::from(network) & mask) == (u128::from(ip) & mask)
        }
        _ => false,
    }
}

pub(crate) fn request_origin_from_parts(parts: &http::request::Parts) -> RequestOrigin {
    parts
        .extensions
        .get::<RequestOrigin>()
        .cloned()
        .unwrap_or_else(|| request_origin_from_headers(&parts.headers))
}

pub(crate) fn tls_fingerprint_from_headers(headers: &http::HeaderMap) -> Option<Value> {
    let mut object = Map::new();

    copy_tls_header(headers, &mut object, "x-aether-tls-ja3", "ja3");
    copy_tls_header(headers, &mut object, "x-aether-tls-ja3-hash", "ja3_hash");
    copy_tls_header(headers, &mut object, "x-aether-tls-ja4", "ja4");
    copy_tls_header(headers, &mut object, "x-aether-tls-protocol", "protocol");
    copy_tls_header(headers, &mut object, "x-aether-tls-version", "tls_version");
    copy_tls_header(headers, &mut object, "x-aether-tls-cipher", "cipher");
    copy_tls_header(headers, &mut object, "x-aether-tls-sni", "sni");
    copy_tls_header(headers, &mut object, "x-aether-tls-alpn", "alpn");

    if object.is_empty() {
        return None;
    }

    let source = header_value_str(headers, "x-aether-tls-source")
        .unwrap_or_else(|| "forwarded_header".to_string());
    object.insert("source".to_string(), Value::String(source));

    Some(Value::Object(object))
}

fn copy_tls_header(
    headers: &http::HeaderMap,
    object: &mut Map<String, Value>,
    header_name: &str,
    field_name: &str,
) {
    let Some(value) = header_value_str(headers, header_name) else {
        return;
    };
    object.insert(
        field_name.to_string(),
        Value::String(truncate_chars(&value, 512)),
    );
}

fn client_ip_from_headers(headers: &http::HeaderMap) -> Option<String> {
    header_value_str(headers, "x-forwarded-for")
        .and_then(|value| {
            value
                .split(',')
                .map(str::trim)
                .find(|segment| !segment.is_empty() && !segment.eq_ignore_ascii_case("unknown"))
                .map(|segment| truncate_chars(segment, 45))
        })
        .or_else(|| {
            header_value_str(headers, "x-real-ip").and_then(|value| {
                let value = value.trim();
                (!value.is_empty() && !value.eq_ignore_ascii_case("unknown"))
                    .then(|| truncate_chars(value, 45))
            })
        })
}

fn truncate_chars(value: &str, max_chars: usize) -> String {
    value.chars().take(max_chars).collect()
}

pub(crate) fn should_skip_request_header(name: &str) -> bool {
    crate::provider_transport::should_skip_request_header(name)
}

pub(crate) fn should_skip_upstream_passthrough_header(name: &str) -> bool {
    crate::provider_transport::should_skip_upstream_passthrough_header(name)
}

pub(crate) fn should_skip_response_header(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    name == "set-cookie"
        || name.starts_with("x-aether-")
        // CORS is a gateway policy. If an upstream can supply these fields,
        // it can opt an otherwise-disallowed browser origin into reading a
        // credentialed gateway response after the CORS middleware declines
        // to add its own headers.
        || name.starts_with("access-control-")
        // Browser security policy is owned by the gateway.  Besides weakening
        // active-content protections, an upstream-controlled report-only
        // policy / Reporting API endpoint can make a browser disclose gateway
        // URLs and diagnostics to an attacker-controlled collector.
        || name.starts_with("content-security-policy")
        // These response headers are interpreted by common reverse proxies
        // and application servers as privileged internal redirects or local
        // file-send instructions. Upstream providers are untrusted at this
        // boundary and must not be able to make the gateway's front proxy
        // fetch an internal URL or disclose a local file.
        || name.starts_with("x-accel-")
        || matches!(
            name.as_str(),
            "accept-ch"
                | "alt-svc"
                | "authentication-info"
                | "connection"
                | "clear-site-data"
                | "content-length"
                | "critical-ch"
                | "keep-alive"
                | "nel"
                | "proxy-authenticate"
                | "proxy-authentication-info"
                | "proxy-authorization"
                | "proxy-connection"
                | "referrer-policy"
                | "refresh"
                | "report-to"
                | "reporting-endpoints"
                | "strict-transport-security"
                | "te"
                | "timing-allow-origin"
                | "trailer"
                | "transfer-encoding"
                | "upgrade"
                | "x-content-type-options"
                | "x-httpd-send-file"
                | "x-lighttpd-send-file"
                | "x-litespeed-location"
                | "x-reproxy-url"
                | "x-send-file"
                | "x-sendfile"
                | "x-sendfile2"
        )
}

pub(crate) fn collect_control_headers(headers: &http::HeaderMap) -> BTreeMap<String, String> {
    let connection_declared = aether_http::connection_declared_header_names(
        headers
            .get_all(http::header::CONNECTION)
            .iter()
            .filter_map(|value| value.to_str().ok()),
    );
    headers
        .iter()
        .filter_map(|(name, value)| {
            let normalized = name.as_str().to_ascii_lowercase();
            if normalized == http::header::CONNECTION.as_str()
                || connection_declared.contains(&normalized)
            {
                return None;
            }
            value
                .to_str()
                .ok()
                .map(|value| (normalized, value.trim().to_string()))
        })
        .collect()
}

pub(crate) fn is_json_request(headers: &http::HeaderMap) -> bool {
    header_value_str(headers, http::header::CONTENT_TYPE.as_str())
        .map(|value| value.to_ascii_lowercase().contains("application/json"))
        .unwrap_or(false)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum RequestBodyNormalizationError {
    InvalidBodyFraming,
    AmbiguousBodyFraming,
    UnsupportedContentEncoding(String),
    DecodeFailed {
        encoding: String,
        reason: String,
    },
    DecompressedBodyTooLarge {
        encoding: String,
        limit_bytes: u64,
    },
    RequestBodyTooLarge {
        limit_bytes: u64,
    },
    BodyBufferOverloaded {
        requested_bytes: usize,
        budget_bytes: usize,
    },
}

impl RequestBodyNormalizationError {
    pub(crate) fn client_message(&self) -> String {
        match self {
            Self::InvalidBodyFraming | Self::AmbiguousBodyFraming => {
                "Invalid request body framing".to_string()
            }
            Self::UnsupportedContentEncoding(encoding) => {
                format!("Unsupported request Content-Encoding: {encoding}")
            }
            Self::DecodeFailed { encoding, .. } => {
                format!("Failed to decode request body with Content-Encoding: {encoding}")
            }
            Self::DecompressedBodyTooLarge {
                encoding,
                limit_bytes,
            } => format!(
                "Decoded request body with Content-Encoding {encoding} exceeds {limit_bytes} bytes"
            ),
            Self::RequestBodyTooLarge { limit_bytes } => {
                format!("Request body exceeds {limit_bytes} bytes")
            }
            Self::BodyBufferOverloaded { .. } => {
                "Request body buffering capacity is temporarily exhausted".to_string()
            }
        }
    }

    pub(crate) fn http_status(&self) -> http::StatusCode {
        match self {
            Self::InvalidBodyFraming | Self::AmbiguousBodyFraming => http::StatusCode::BAD_REQUEST,
            Self::DecompressedBodyTooLarge { .. } | Self::RequestBodyTooLarge { .. } => {
                http::StatusCode::PAYLOAD_TOO_LARGE
            }
            Self::UnsupportedContentEncoding(_) | Self::DecodeFailed { .. } => {
                http::StatusCode::BAD_REQUEST
            }
            Self::BodyBufferOverloaded { .. } => http::StatusCode::SERVICE_UNAVAILABLE,
        }
    }
}

impl fmt::Display for RequestBodyNormalizationError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidBodyFraming => write!(f, "invalid request body framing"),
            Self::AmbiguousBodyFraming => write!(f, "ambiguous request body framing"),
            Self::UnsupportedContentEncoding(encoding) => {
                write!(f, "unsupported request Content-Encoding: {encoding}")
            }
            Self::DecodeFailed { encoding, reason } => {
                write!(
                    f,
                    "failed to decode request body with Content-Encoding {encoding}: {reason}"
                )
            }
            Self::DecompressedBodyTooLarge {
                encoding,
                limit_bytes,
            } => write!(
                f,
                "decoded request body with Content-Encoding {encoding} exceeds {limit_bytes} bytes"
            ),
            Self::RequestBodyTooLarge { limit_bytes } => {
                write!(f, "request body exceeds {limit_bytes} bytes")
            }
            Self::BodyBufferOverloaded { requested_bytes, budget_bytes } => write!(
                f,
                "request body buffering needs {requested_bytes} bytes of a {budget_bytes} byte budget"
            ),
        }
    }
}

impl std::error::Error for RequestBodyNormalizationError {}

pub(crate) fn normalize_request_body_headers_and_bytes(
    headers: &mut http::HeaderMap,
    body_bytes: Bytes,
) -> Result<Bytes, RequestBodyNormalizationError> {
    normalize_request_body_headers_and_bytes_with_limit(
        headers,
        body_bytes,
        max_request_body_bytes(),
    )
}

pub(crate) fn normalize_request_body_headers_and_bytes_with_limit(
    headers: &mut http::HeaderMap,
    body_bytes: Bytes,
    limit_bytes: u64,
) -> Result<Bytes, RequestBodyNormalizationError> {
    normalize_request_body_headers_and_bytes_with_budget(
        headers,
        body_bytes,
        limit_bytes,
        &mut |_| Ok(()),
    )
}

pub(crate) fn normalize_request_body_headers_and_bytes_with_budget(
    headers: &mut http::HeaderMap,
    body_bytes: Bytes,
    limit_bytes: u64,
    budget: &mut impl FnMut(usize) -> Result<(), RequestBodyNormalizationError>,
) -> Result<Bytes, RequestBodyNormalizationError> {
    let body_was_encoded = !request_content_encodings(headers).is_empty();
    let decoded =
        decoded_request_body_bytes_with_budget(headers, body_bytes.as_ref(), limit_bytes, budget)?;
    if !body_was_encoded {
        return Ok(body_bytes);
    }

    headers.remove(http::header::CONTENT_ENCODING);
    headers.remove(http::header::CONTENT_LENGTH);
    Ok(Bytes::from(decoded.into_owned()))
}

/// Rejects a request whose declared `Content-Length` already exceeds the body
/// limit, before the body is buffered into memory. Chunked or length-less
/// requests pass this check and stay bounded by the post-decode guard instead.
pub(crate) fn check_request_content_length(
    headers: &http::HeaderMap,
) -> Result<(), RequestBodyNormalizationError> {
    check_request_content_length_with_limit(headers, max_request_body_bytes())
}

pub(crate) fn check_request_content_length_with_limit(
    headers: &http::HeaderMap,
    limit: u64,
) -> Result<(), RequestBodyNormalizationError> {
    validate_request_body_framing(headers)?;
    let declared = declared_request_content_length(headers)?;
    if declared.is_some_and(|value| value > limit) {
        return Err(RequestBodyNormalizationError::RequestBodyTooLarge { limit_bytes: limit });
    }
    Ok(())
}

pub(crate) fn decoded_request_body_bytes<'a>(
    headers: &http::HeaderMap,
    body_bytes: &'a [u8],
) -> Result<Cow<'a, [u8]>, RequestBodyNormalizationError> {
    decoded_request_body_bytes_with_limit(headers, body_bytes, max_request_body_bytes())
}

pub(crate) fn decoded_request_body_bytes_with_limit<'a>(
    headers: &http::HeaderMap,
    body_bytes: &'a [u8],
    limit: u64,
) -> Result<Cow<'a, [u8]>, RequestBodyNormalizationError> {
    decoded_request_body_bytes_with_budget(headers, body_bytes, limit, &mut |_| Ok(()))
}

fn decoded_request_body_bytes_with_budget<'a>(
    headers: &http::HeaderMap,
    body_bytes: &'a [u8],
    limit: u64,
    budget: &mut impl FnMut(usize) -> Result<(), RequestBodyNormalizationError>,
) -> Result<Cow<'a, [u8]>, RequestBodyNormalizationError> {
    validate_request_body_framing(headers)?;
    let encodings = request_content_encodings(headers);
    if encodings.is_empty() {
        if body_bytes.len() as u64 > limit {
            return Err(RequestBodyNormalizationError::RequestBodyTooLarge { limit_bytes: limit });
        }
        return Ok(Cow::Borrowed(body_bytes));
    }

    let mut decoded = Cow::Borrowed(body_bytes);
    for encoding in encodings.iter().rev() {
        let retained_input_bytes = body_bytes.len().saturating_add(match &decoded {
            Cow::Borrowed(_) => 0,
            Cow::Owned(bytes) => bytes.capacity(),
        });
        decoded = Cow::Owned(decode_single_request_body_with_budget(
            encoding,
            decoded.as_ref(),
            limit,
            retained_input_bytes,
            budget,
        )?);
    }
    Ok(decoded)
}

fn request_content_encodings(headers: &http::HeaderMap) -> Vec<String> {
    headers
        .get_all(http::header::CONTENT_ENCODING)
        .iter()
        .flat_map(|value| value.to_str().unwrap_or_default().split(','))
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_ascii_lowercase)
        .filter(|value| value != "identity")
        .collect()
}

fn validate_request_body_framing(
    headers: &http::HeaderMap,
) -> Result<(), RequestBodyNormalizationError> {
    let _ = declared_request_content_length(headers)?;
    if headers.contains_key(http::header::CONTENT_LENGTH)
        && headers.contains_key(http::header::TRANSFER_ENCODING)
    {
        return Err(RequestBodyNormalizationError::AmbiguousBodyFraming);
    }
    let mut encoding_count = 0usize;
    if headers
        .get_all(http::header::CONTENT_ENCODING)
        .iter()
        .nth(1)
        .is_some()
    {
        return Err(RequestBodyNormalizationError::AmbiguousBodyFraming);
    }
    for value in headers.get_all(http::header::CONTENT_ENCODING).iter() {
        let value = value
            .to_str()
            .map_err(|_| RequestBodyNormalizationError::InvalidBodyFraming)?;
        for encoding in value.split(',') {
            if encoding.trim().is_empty() {
                return Err(RequestBodyNormalizationError::InvalidBodyFraming);
            }
            encoding_count = encoding_count.saturating_add(1);
            if encoding_count > MAX_REQUEST_CONTENT_ENCODINGS {
                return Err(RequestBodyNormalizationError::InvalidBodyFraming);
            }
        }
    }
    Ok(())
}

fn declared_request_content_length(
    headers: &http::HeaderMap,
) -> Result<Option<u64>, RequestBodyNormalizationError> {
    let mut values = headers.get_all(http::header::CONTENT_LENGTH).iter();
    let Some(value) = values.next() else {
        return Ok(None);
    };
    if values.next().is_some() {
        return Err(RequestBodyNormalizationError::AmbiguousBodyFraming);
    }
    let value = value
        .to_str()
        .map_err(|_| RequestBodyNormalizationError::InvalidBodyFraming)?
        .trim();
    if value.is_empty() || value.contains(',') {
        return Err(RequestBodyNormalizationError::AmbiguousBodyFraming);
    }
    value
        .parse::<u64>()
        .map(Some)
        .map_err(|_| RequestBodyNormalizationError::InvalidBodyFraming)
}

fn decode_single_request_body(
    encoding: &str,
    body_bytes: &[u8],
) -> Result<Vec<u8>, RequestBodyNormalizationError> {
    decode_single_request_body_with_limit(encoding, body_bytes, max_request_body_bytes())
}

fn decode_single_request_body_with_limit(
    encoding: &str,
    body_bytes: &[u8],
    limit: u64,
) -> Result<Vec<u8>, RequestBodyNormalizationError> {
    decode_single_request_body_with_budget(
        encoding,
        body_bytes,
        limit,
        body_bytes.len(),
        &mut |_| Ok(()),
    )
}

fn decode_single_request_body_with_budget(
    encoding: &str,
    body_bytes: &[u8],
    limit: u64,
    retained_input_bytes: usize,
    budget: &mut impl FnMut(usize) -> Result<(), RequestBodyNormalizationError>,
) -> Result<Vec<u8>, RequestBodyNormalizationError> {
    match encoding {
        "gzip" | "x-gzip" => {
            let mut decoder = GzDecoder::new(body_bytes);
            read_request_decoder_to_end_with_budget(
                encoding,
                &mut decoder,
                limit,
                retained_input_bytes,
                budget,
            )
        }
        "deflate" => decode_deflate_body_with_budget(
            encoding,
            body_bytes,
            limit,
            retained_input_bytes,
            budget,
        ),
        "zstd" => {
            let mut decoder = zstd::stream::read::Decoder::new(body_bytes).map_err(|err| {
                RequestBodyNormalizationError::DecodeFailed {
                    encoding: encoding.to_string(),
                    reason: err.to_string(),
                }
            })?;
            read_request_decoder_to_end_with_budget(
                encoding,
                &mut decoder,
                limit,
                retained_input_bytes,
                budget,
            )
        }
        _ => Err(RequestBodyNormalizationError::UnsupportedContentEncoding(
            encoding.to_string(),
        )),
    }
}

fn decode_gzip_body(
    encoding: &str,
    body_bytes: &[u8],
) -> Result<Vec<u8>, RequestBodyNormalizationError> {
    decode_gzip_body_with_limit(encoding, body_bytes, max_request_body_bytes())
}

fn decode_gzip_body_with_limit(
    encoding: &str,
    body_bytes: &[u8],
    limit: u64,
) -> Result<Vec<u8>, RequestBodyNormalizationError> {
    let mut decoder = GzDecoder::new(body_bytes);
    read_request_decoder_to_end_with_limit(encoding, &mut decoder, limit)
}

fn decode_deflate_body(
    encoding: &str,
    body_bytes: &[u8],
) -> Result<Vec<u8>, RequestBodyNormalizationError> {
    decode_deflate_body_with_limit(encoding, body_bytes, max_request_body_bytes())
}

fn decode_deflate_body_with_limit(
    encoding: &str,
    body_bytes: &[u8],
    limit: u64,
) -> Result<Vec<u8>, RequestBodyNormalizationError> {
    decode_deflate_body_with_budget(encoding, body_bytes, limit, body_bytes.len(), &mut |_| {
        Ok(())
    })
}

fn decode_deflate_body_with_budget(
    encoding: &str,
    body_bytes: &[u8],
    limit: u64,
    retained_input_bytes: usize,
    budget: &mut impl FnMut(usize) -> Result<(), RequestBodyNormalizationError>,
) -> Result<Vec<u8>, RequestBodyNormalizationError> {
    let mut zlib_decoder = ZlibDecoder::new(body_bytes);
    match read_request_decoder_to_end_with_budget(
        encoding,
        &mut zlib_decoder,
        limit,
        retained_input_bytes,
        budget,
    ) {
        Ok(decoded) => Ok(decoded),
        Err(zlib_error @ RequestBodyNormalizationError::DecodeFailed { .. }) => {
            let mut raw_decoder = DeflateDecoder::new(body_bytes);
            read_request_decoder_to_end_with_budget(
                encoding,
                &mut raw_decoder,
                limit,
                retained_input_bytes,
                budget,
            )
            .map_err(|raw_error| match raw_error {
                RequestBodyNormalizationError::DecodeFailed { .. } => {
                    RequestBodyNormalizationError::DecodeFailed {
                        encoding: encoding.to_string(),
                        reason: format!("{zlib_error}; raw deflate fallback failed: {raw_error}"),
                    }
                }
                error => error,
            })
        }
        Err(error) => Err(error),
    }
}

fn decode_zstd_body(
    encoding: &str,
    body_bytes: &[u8],
) -> Result<Vec<u8>, RequestBodyNormalizationError> {
    decode_zstd_body_with_limit(encoding, body_bytes, max_request_body_bytes())
}

fn decode_zstd_body_with_limit(
    encoding: &str,
    body_bytes: &[u8],
    limit: u64,
) -> Result<Vec<u8>, RequestBodyNormalizationError> {
    let mut decoder = zstd::stream::read::Decoder::new(body_bytes).map_err(|err| {
        RequestBodyNormalizationError::DecodeFailed {
            encoding: encoding.to_string(),
            reason: err.to_string(),
        }
    })?;
    read_request_decoder_to_end_with_limit(encoding, &mut decoder, limit)
}

fn read_request_decoder_to_end(
    encoding: &str,
    decoder: &mut impl Read,
) -> Result<Vec<u8>, RequestBodyNormalizationError> {
    read_request_decoder_to_end_with_limit(encoding, decoder, max_request_body_bytes())
}

fn read_request_decoder_to_end_with_limit(
    encoding: &str,
    decoder: &mut impl Read,
    limit: u64,
) -> Result<Vec<u8>, RequestBodyNormalizationError> {
    read_request_decoder_to_end_with_budget(encoding, decoder, limit, 0, &mut |_| Ok(()))
}

fn read_request_decoder_to_end_with_budget(
    encoding: &str,
    decoder: &mut impl Read,
    limit: u64,
    retained_input_bytes: usize,
    budget: &mut impl FnMut(usize) -> Result<(), RequestBodyNormalizationError>,
) -> Result<Vec<u8>, RequestBodyNormalizationError> {
    let capacity_limit = usize::try_from(limit).unwrap_or(usize::MAX);
    let mut scratch = [0_u8; 8 * 1024];
    let mut out = Vec::new();
    loop {
        let remaining = limit.saturating_sub(out.len() as u64).saturating_add(1);
        let read_limit = scratch
            .len()
            .min(usize::try_from(remaining).unwrap_or(usize::MAX));
        let read = decoder.read(&mut scratch[..read_limit]).map_err(|err| {
            RequestBodyNormalizationError::DecodeFailed {
                encoding: encoding.to_string(),
                reason: err.to_string(),
            }
        })?;
        if read == 0 {
            return Ok(out);
        }
        let next_len = out.len().saturating_add(read);
        if next_len as u64 > limit {
            return Err(RequestBodyNormalizationError::DecompressedBodyTooLarge {
                encoding: encoding.to_string(),
                limit_bytes: limit,
            });
        }
        if next_len > out.capacity() {
            let mut capacity = out
                .capacity()
                .saturating_mul(2)
                .max(next_len)
                .min(capacity_limit);
            // The encoded body and previous decoding layer remain alive during growth.
            match budget(retained_input_bytes.saturating_add(capacity)) {
                Ok(()) => {}
                Err(RequestBodyNormalizationError::BodyBufferOverloaded { .. })
                    if capacity > next_len =>
                {
                    // Rejected reservations leave the budget unchanged. Spare capacity
                    // must not reject a body whose actual bytes still fit.
                    capacity = next_len;
                    budget(retained_input_bytes.saturating_add(capacity))?;
                }
                Err(error) => return Err(error),
            }
            out.try_reserve_exact(capacity.saturating_sub(out.len()))
                .map_err(|err| RequestBodyNormalizationError::DecodeFailed {
                    encoding: encoding.to_string(),
                    reason: err.to_string(),
                })?;
            if out.capacity() > capacity {
                budget(retained_input_bytes.saturating_add(out.capacity()))?;
            }
        }
        out.extend_from_slice(&scratch[..read]);
    }
}

pub(crate) fn header_equals(
    headers: &reqwest::header::HeaderMap,
    key: &'static str,
    expected: &str,
) -> bool {
    headers
        .get(key)
        .and_then(|value| value.to_str().ok())
        .map(|value| value.eq_ignore_ascii_case(expected))
        .unwrap_or(false)
}

#[cfg(test)]
mod tests;
