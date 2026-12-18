//! Size limits for execution plans, wire bodies, and serialized results.
use std::io::Write;

use aether_contracts::ExecutionPlan;
use base64::Engine as _;
use serde::Serialize;
use serde_json::Value;

use super::request::execution_transport_header_value;
use super::ExecutionRuntimeTransportError;

pub(super) const EXECUTION_RESPONSE_BODY_LIMIT_HEADER: &str =
    "x-aether-execution-response-body-limit-bytes";
pub(super) const DEFAULT_SCOPED_RESPONSE_BODY_LIMIT_BYTES: usize = 8 * 1024 * 1024;
pub(super) const MIN_SCOPED_RESPONSE_BODY_LIMIT_BYTES: usize = 64 * 1024;
pub(super) const MAX_SCOPED_RESPONSE_BODY_LIMIT_BYTES: usize = 64 * 1024 * 1024;
// A remote execution result is JSON and may carry both the parsed JSON body
// and the original bytes.  Keep room for base64 expansion, the second body
// representation, and bounded response metadata while retaining a hard cap.
const MAX_EXECUTION_RESULT_ENVELOPE_BYTES: usize = 256 * 1024 * 1024;
const EXECUTION_RESULT_ENVELOPE_METADATA_BYTES: usize = 8 * 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum UpstreamResponseBodyPhase {
    Wire,
    Decoded,
}

impl std::fmt::Display for UpstreamResponseBodyPhase {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(match self {
            Self::Wire => "wire",
            Self::Decoded => "decoded",
        })
    }
}

pub(crate) fn with_upstream_response_body_limit(
    plan: &ExecutionPlan,
    limit_bytes: usize,
) -> ExecutionPlan {
    let mut bounded_plan = plan.clone();
    apply_upstream_response_body_limit(&mut bounded_plan, limit_bytes);
    bounded_plan
}

pub(crate) fn apply_upstream_response_body_limit(plan: &mut ExecutionPlan, limit_bytes: usize) {
    plan.headers
        .retain(|name, _| !name.eq_ignore_ascii_case(EXECUTION_RESPONSE_BODY_LIMIT_HEADER));
    plan.headers.insert(
        EXECUTION_RESPONSE_BODY_LIMIT_HEADER.to_string(),
        normalize_scoped_response_body_limit(limit_bytes)
            .unwrap_or(DEFAULT_SCOPED_RESPONSE_BODY_LIMIT_BYTES)
            .to_string(),
    );
}

pub(crate) fn execution_plan_response_body_limit_bytes(plan: &ExecutionPlan) -> usize {
    effective_response_body_limit_bytes(
        execution_transport_header_value(&plan.headers, EXECUTION_RESPONSE_BODY_LIMIT_HEADER),
        crate::api::headers::max_internal_buffered_body_bytes(),
    )
}

pub(super) fn effective_response_body_limit_bytes(
    raw_scoped_limit: Option<&str>,
    global_limit: usize,
) -> usize {
    let Some(raw_scoped_limit) = raw_scoped_limit else {
        return global_limit;
    };
    parse_scoped_response_body_limit(raw_scoped_limit)
        .unwrap_or(DEFAULT_SCOPED_RESPONSE_BODY_LIMIT_BYTES)
        .min(global_limit)
}

fn parse_scoped_response_body_limit(value: &str) -> Option<usize> {
    let raw_limit = value.trim().parse::<u64>().ok()?;
    usize::try_from(raw_limit)
        .ok()
        .and_then(normalize_scoped_response_body_limit)
}

fn normalize_scoped_response_body_limit(limit_bytes: usize) -> Option<usize> {
    (limit_bytes > 0).then_some(limit_bytes.clamp(
        MIN_SCOPED_RESPONSE_BODY_LIMIT_BYTES,
        MAX_SCOPED_RESPONSE_BODY_LIMIT_BYTES,
    ))
}

pub(crate) fn append_upstream_response_body_chunk(
    body: &mut Vec<u8>,
    chunk: &[u8],
) -> Result<(), ExecutionRuntimeTransportError> {
    append_upstream_response_body_chunk_with_limit(
        body,
        chunk,
        crate::api::headers::max_internal_buffered_body_bytes(),
    )
}

pub(crate) fn append_upstream_response_body_chunk_with_limit(
    body: &mut Vec<u8>,
    chunk: &[u8],
    limit_bytes: usize,
) -> Result<(), ExecutionRuntimeTransportError> {
    if body.len() > limit_bytes || chunk.len() > limit_bytes.saturating_sub(body.len()) {
        return Err(ExecutionRuntimeTransportError::UpstreamResponseTooLarge {
            phase: UpstreamResponseBodyPhase::Wire,
            limit_bytes,
        });
    }
    body.extend_from_slice(chunk);
    Ok(())
}

/// Return the maximum base64 text length that can decode to at most
/// `decoded_limit` bytes.  This is intentionally checked before invoking the
/// base64 decoder, whose allocation is based on the input text length.
pub(crate) fn maximum_base64_len_for_decoded_limit(decoded_limit: usize) -> usize {
    decoded_limit
        .checked_add(2)
        .and_then(|value| value.checked_div(3))
        .and_then(|value| value.checked_mul(4))
        .unwrap_or(usize::MAX)
}

/// Decode a body carried in an execution plan/result only after enforcing a
/// decoded-size bound.  Both representations are checked: the encoded check
/// prevents an attacker-controlled allocation, while the decoded check covers
/// padding and decoder edge cases.
pub(crate) fn decode_base64_body_with_limit(
    body_base64: &str,
    decoded_limit: usize,
) -> Result<Vec<u8>, ExecutionRuntimeTransportError> {
    if body_base64.len() > maximum_base64_len_for_decoded_limit(decoded_limit) {
        return Err(ExecutionRuntimeTransportError::BodyTooLarge {
            limit_bytes: decoded_limit,
        });
    }

    let bytes = base64::engine::general_purpose::STANDARD
        .decode(body_base64)
        .map_err(ExecutionRuntimeTransportError::BodyDecode)?;
    if bytes.len() > decoded_limit {
        return Err(ExecutionRuntimeTransportError::BodyTooLarge {
            limit_bytes: decoded_limit,
        });
    }
    Ok(bytes)
}

struct JsonSerializedSizeLimiter {
    remaining: usize,
}

impl Write for JsonSerializedSizeLimiter {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        if bytes.len() > self.remaining {
            return Err(std::io::Error::other("serialized JSON exceeds limit"));
        }
        self.remaining -= bytes.len();
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

pub(crate) fn json_value_fits_serialized_limit(value: &Value, limit_bytes: usize) -> bool {
    serde_json::to_writer(
        JsonSerializedSizeLimiter {
            remaining: limit_bytes,
        },
        value,
    )
    .is_ok()
}

/// Bound the JSON envelope used by the test/compatibility remote execution
/// runtime.  A result can contain a raw JSON representation and a base64 wire
/// representation at the same time, so the limit is larger than either body
/// limit.  It remains capped even when the raw-body cap is explicitly
/// disabled (`usize::MAX`).
pub(crate) fn execution_result_envelope_limit_bytes(decoded_body_limit: usize) -> usize {
    maximum_base64_len_for_decoded_limit(decoded_body_limit)
        .saturating_add(decoded_body_limit)
        .saturating_add(EXECUTION_RESULT_ENVELOPE_METADATA_BYTES)
        .min(MAX_EXECUTION_RESULT_ENVELOPE_BYTES)
}

/// Serialize a JSON body without allowing serde_json to grow an unbounded
/// temporary `Vec`.  The value itself is already owned by the execution plan;
/// this bound covers the wire representation that will be sent upstream.
pub(crate) fn serialize_json_body_with_limit(
    body: &Value,
    limit_bytes: usize,
) -> Result<Vec<u8>, ExecutionRuntimeTransportError> {
    serialize_serializable_with_limit(body, limit_bytes)
}

pub(crate) fn serialize_serializable_with_limit<T: Serialize>(
    value: &T,
    limit_bytes: usize,
) -> Result<Vec<u8>, ExecutionRuntimeTransportError> {
    let mut writer = LimitedJsonWriter::new(limit_bytes);
    match serde_json::to_writer(&mut writer, value) {
        Ok(()) => Ok(writer.bytes),
        Err(_error) if writer.exceeded => {
            Err(ExecutionRuntimeTransportError::BodyTooLarge { limit_bytes })
        }
        Err(error) => Err(ExecutionRuntimeTransportError::BodyEncode(error)),
    }
}

struct LimitedJsonWriter {
    bytes: Vec<u8>,
    limit: usize,
    exceeded: bool,
}

impl LimitedJsonWriter {
    fn new(limit: usize) -> Self {
        Self {
            bytes: Vec::with_capacity(limit.min(16 * 1024)),
            limit,
            exceeded: false,
        }
    }
}

impl Write for LimitedJsonWriter {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        if bytes.len() > self.limit.saturating_sub(self.bytes.len()) {
            self.exceeded = true;
            return Err(std::io::Error::new(
                std::io::ErrorKind::WriteZero,
                "json body exceeds configured limit",
            ));
        }
        self.bytes.extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}
