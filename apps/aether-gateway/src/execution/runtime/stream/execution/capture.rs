use super::super::capture_budget::StreamBodyCapture;
use crate::AppState;
use aether_data_contracts::repository::usage::UsageBodyCaptureState;
use aether_usage_runtime::UsageRequestRecordLevel;
use async_stream::stream;
use base64::Engine as _;
use tracing::warn;

pub(super) const BASIC_STREAM_BODY_ANALYSIS_LIMIT_BYTES: usize = 5 * 1024 * 1024;

pub(super) fn stream_body_buffer_limit_for_record_level(
    record_level: UsageRequestRecordLevel,
) -> usize {
    match record_level {
        UsageRequestRecordLevel::Basic => BASIC_STREAM_BODY_ANALYSIS_LIMIT_BYTES,
        UsageRequestRecordLevel::Full => crate::execution::runtime::MAX_STREAM_BODY_CAPTURE_BYTES,
    }
}

pub(super) async fn resolve_stream_body_buffer_limit(state: &AppState) -> usize {
    if !state.usage_runtime.is_enabled() {
        return BASIC_STREAM_BODY_ANALYSIS_LIMIT_BYTES;
    }

    match state
        .usage_runtime
        .body_capture_policy_for(state.usage_lifecycle_data_state().as_ref())
        .await
    {
        Ok(policy) => stream_body_buffer_limit_for_record_level(policy.record_level),
        Err(_error) => {
            warn!(
                event_name = "stream_body_capture_policy_read_failed",
                log_type = "ops",
                error_category = "capture_policy_read_failed",
                fallback = "basic",
                "gateway could not resolve stream body capture policy"
            );
            BASIC_STREAM_BODY_ANALYSIS_LIMIT_BYTES
        }
    }
}

pub(super) fn build_stream_body_capture(
    body: &[u8],
    truncated: bool,
) -> (Option<String>, Option<UsageBodyCaptureState>) {
    build_stream_body_capture_with_limit(
        body,
        truncated,
        crate::execution::runtime::MAX_STREAM_BODY_CAPTURE_BYTES,
    )
}

pub(super) fn build_stream_body_capture_with_limit(
    body: &[u8],
    truncated: bool,
    max_bytes: usize,
) -> (Option<String>, Option<UsageBodyCaptureState>) {
    let captured = &body[..body.len().min(max_bytes)];
    let body_base64 =
        (!captured.is_empty()).then(|| base64::engine::general_purpose::STANDARD.encode(captured));
    let body_state = Some(if truncated || captured.len() < body.len() {
        UsageBodyCaptureState::Truncated
    } else if captured.is_empty() {
        UsageBodyCaptureState::None
    } else {
        UsageBodyCaptureState::Inline
    });
    (body_base64, body_state)
}

pub(super) fn append_stream_capture_bytes(
    buffer: &mut Vec<u8>,
    chunk: &[u8],
    max_bytes: usize,
    truncated: &mut bool,
) {
    if chunk.is_empty() || max_bytes == 0 {
        return;
    }
    if buffer.len() >= max_bytes {
        *truncated = true;
        return;
    }
    let remaining = max_bytes - buffer.len();
    let keep_len = remaining.min(chunk.len());
    buffer.extend_from_slice(&chunk[..keep_len]);
    if keep_len < chunk.len() {
        *truncated = true;
    }
}

pub(super) fn append_budgeted_stream_capture_bytes(
    buffer: &mut StreamBodyCapture,
    chunk: &[u8],
    max_bytes: usize,
    truncated: &mut bool,
) {
    buffer.append(chunk, max_bytes, truncated);
}
