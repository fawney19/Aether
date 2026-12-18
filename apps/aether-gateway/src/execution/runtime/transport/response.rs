//! Decode a buffered upstream response and retain its wire form when requested.
use std::{borrow::Cow, collections::BTreeMap, io::Read};

use aether_contracts::{ExecutionResponseBodyMode, ResponseBody};
use base64::Engine as _;
use brotli::Decompressor as BrotliDecoder;
use flate2::read::{DeflateDecoder, GzDecoder};
use serde_json::Value;

use super::{ExecutionRuntimeTransportError, UpstreamResponseBodyPhase};
use crate::execution::serving::api::extract_provider_private_stream_error_body;

pub(crate) fn decode_response_body_bytes<'a>(
    headers: &BTreeMap<String, String>,
    body_bytes: &'a [u8],
) -> Result<Cow<'a, [u8]>, ExecutionRuntimeTransportError> {
    decode_response_body_bytes_with_limit(
        headers,
        body_bytes,
        crate::api::headers::max_internal_buffered_body_bytes(),
    )
}

pub(crate) fn decode_response_body_bytes_with_limit<'a>(
    headers: &BTreeMap<String, String>,
    body_bytes: &'a [u8],
    limit_bytes: usize,
) -> Result<Cow<'a, [u8]>, ExecutionRuntimeTransportError> {
    let encoding = headers
        .get("content-encoding")
        .map(String::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(|value| value.to_ascii_lowercase());
    match encoding.as_deref() {
        Some("gzip") => {
            let mut decoder = GzDecoder::new(body_bytes);
            read_upstream_response_decoder_with_limit("gzip", &mut decoder, limit_bytes)
                .map(Cow::Owned)
        }
        Some("deflate") => {
            let mut decoder = DeflateDecoder::new(body_bytes);
            read_upstream_response_decoder_with_limit("deflate", &mut decoder, limit_bytes)
                .map(Cow::Owned)
        }
        Some("br") => {
            let mut decoder = BrotliDecoder::new(body_bytes, 4_096);
            read_upstream_response_decoder_with_limit("br", &mut decoder, limit_bytes)
                .map(Cow::Owned)
        }
        _ => Ok(Cow::Borrowed(body_bytes)),
    }
}

fn read_upstream_response_decoder_with_limit(
    encoding: &str,
    decoder: &mut impl Read,
    limit_bytes: usize,
) -> Result<Vec<u8>, ExecutionRuntimeTransportError> {
    let read_limit = u64::try_from(limit_bytes)
        .unwrap_or(u64::MAX)
        .saturating_add(1);
    let mut limited = decoder.take(read_limit);
    let mut out = Vec::new();
    limited.read_to_end(&mut out).map_err(|error| {
        ExecutionRuntimeTransportError::UpstreamResponseDecode {
            encoding: encoding.to_string(),
            message: error.to_string(),
        }
    })?;
    if out.len() > limit_bytes {
        return Err(ExecutionRuntimeTransportError::UpstreamResponseTooLarge {
            phase: UpstreamResponseBodyPhase::Decoded,
            limit_bytes,
        });
    }
    Ok(out)
}

/// A Connect envelope has its own frame boundaries even when its payload is
/// JSON. For untyped responses, keep a successful parse to avoid parsing twice.
pub(crate) fn parse_response_json(
    headers: &BTreeMap<String, String>,
    body_bytes: &[u8],
) -> Result<Option<Value>, serde_json::Error> {
    let content_type = headers
        .get("content-type")
        .map(|value| value.to_ascii_lowercase())
        .unwrap_or_default();
    if content_type.contains("application/connect+json")
        || content_type.contains("application/connect+proto")
    {
        return Ok(None);
    }
    match serde_json::from_slice(body_bytes) {
        Ok(value) => Ok(Some(value)),
        Err(error) if content_type.contains("json") => Err(error),
        Err(_) => Ok(None),
    }
}

pub(crate) fn build_execution_response_body(
    headers: &BTreeMap<String, String>,
    body_bytes: &[u8],
    decoded_body_bytes: &[u8],
    stream: bool,
    response_body_mode: ExecutionResponseBodyMode,
) -> Result<Option<ResponseBody>, ExecutionRuntimeTransportError> {
    if body_bytes.is_empty() {
        return Ok(None);
    }

    if !stream {
        if let Some(body_json) = parse_response_json(headers, decoded_body_bytes)
            .map_err(ExecutionRuntimeTransportError::InvalidJson)?
        {
            return Ok(Some(ResponseBody {
                json_body: Some(body_json),
                body_bytes_b64: (response_body_mode == ExecutionResponseBodyMode::PreserveBytes)
                    .then(|| base64::engine::general_purpose::STANDARD.encode(body_bytes)),
            }));
        }
    }

    if let Some(body_json) = extract_provider_private_stream_error_body(None, decoded_body_bytes)
        .or_else(|| extract_provider_private_stream_error_body(None, body_bytes))
    {
        return Ok(Some(ResponseBody {
            json_body: Some(body_json),
            body_bytes_b64: None,
        }));
    }

    Ok(Some(ResponseBody {
        json_body: None,
        body_bytes_b64: Some(base64::engine::general_purpose::STANDARD.encode(body_bytes)),
    }))
}
