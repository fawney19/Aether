use std::collections::{BTreeMap, VecDeque};
use std::future::Future;
use std::io::Error as IoError;
use std::time::{Duration, Instant};

use aether_contracts::{
    ExecutionError, ExecutionErrorKind, ExecutionPhase, ExecutionResponseObservation,
    ExecutionStreamTerminalSummary, ExecutionTelemetry, StreamFrame, StreamFramePayload,
    StreamFrameType,
};
use async_stream::stream;
use axum::body::Bytes;
use base64::Engine as _;
use futures_util::{Stream, StreamExt};
use serde_json::Value;
use tracing::warn;

use crate::execution::runtime::ndjson::encode_stream_frame_ndjson;
use crate::execution::runtime::stream::ClientVisibleStreamCompletionTracker;
use crate::execution::runtime::stream_read_timeout::{
    await_stream_idle_read, stream_idle_timeout_message,
};
use crate::execution::runtime::transport::{
    append_upstream_response_body_chunk, decode_response_body_bytes,
    direct_upstream_response_byte_stream, parse_response_json, stream_first_byte_timeout_message,
    DirectUpstreamResponse,
};
use crate::execution::runtime::DirectUpstreamStreamExecution;
use crate::execution::serving::api::{
    maybe_bridge_standard_sync_json_to_stream, maybe_build_provider_private_stream_normalizer,
    normalize_provider_private_report_context, StreamingStandardTerminalObserver,
};
use crate::GatewayError;

const UPSTREAM_STREAM_READ_ERROR_MESSAGE: &str = "Upstream response stream failed";

fn upstream_stream_error_category(response: &DirectUpstreamResponse) -> &'static str {
    match response {
        DirectUpstreamResponse::Reqwest(_) => "reqwest_body_read_failed",
        DirectUpstreamResponse::HyperH2c(_) => "hyper_body_read_failed",
        DirectUpstreamResponse::BrowserWreq(_) => "browser_body_read_failed",
        DirectUpstreamResponse::LocalTunnel(_) => "tunnel_body_read_failed",
    }
}

pub(crate) fn build_direct_execution_frame_stream(
    execution: DirectUpstreamStreamExecution,
) -> impl Stream<Item = Result<Bytes, IoError>> + Send + 'static {
    stream! {
        let DirectUpstreamStreamExecution {
            request_id: _,
            candidate_id: _,
            status_code,
            headers,
            upstream_content_length,
            provider_api_format,
            stream_summary_report_context,
            prefetched_body,
            stream_precommit_committed: _,
            response,
            started_at,
            response_observation,
            stream_first_byte_timeout,
            stream_idle_timeout,
            upstream_target_permit,
        } = execution;
        let _upstream_target_permit = upstream_target_permit;
        let upstream_error_category = upstream_stream_error_category(&response);

        let mut observer_context = stream_summary_report_context;
        if observer_context
            .get("provider_api_format")
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or_default()
            .is_empty()
        {
            if let Some(object) = observer_context.as_object_mut() {
                object.insert(
                    "provider_api_format".to_string(),
                    Value::String(provider_api_format.clone()),
                );
            }
        }
        let normalized_observer_context =
            normalize_provider_private_report_context(Some(&observer_context))
                .unwrap_or_else(|| observer_context.clone());
        let mut private_stream_normalizer =
            maybe_build_provider_private_stream_normalizer(Some(&observer_context));
        let mut stream_terminal_observer = StreamingStandardTerminalObserver::default();
        let mut stream_completion = ClientVisibleStreamCompletionTracker::default();

        if should_buffer_non_stream_response(
            &headers,
            upstream_content_length,
            &observer_context,
        ) {
            let original_headers = headers.clone();
            match buffer_non_sse_upstream_body(
                prefetched_body,
                response,
                started_at,
                stream_first_byte_timeout,
                stream_idle_timeout,
            )
            .await
            {
                Ok(buffered) => {
                    let mut response_headers = original_headers;
                    let mut response_body = Bytes::from(buffered.body_bytes);
                    let mut summary = None;
                    match maybe_bridge_non_sse_sync_json_to_stream(
                        status_code,
                        &response_headers,
                        response_body.as_ref(),
                        provider_api_format.as_str(),
                        &observer_context,
                    ) {
                        Ok(Some(outcome)) => {
                            response_headers = rewrite_headers_for_bridged_sse_response(
                                &response_headers,
                                outcome.sse_body.len(),
                            );
                            response_body = Bytes::from(outcome.sse_body);
                            summary = outcome.terminal_summary;
                        }
                        Ok(None) => {}
                        Err(_err) => {
                            yield Err(IoError::other(
                                "Execution runtime stream conversion failed",
                            ));
                            return;
                        }
                    }

                    match encode_headers_frame(
                        status_code,
                        response_headers,
                        &response_observation,
                    ) {
                        Ok(frame) => yield Ok(frame),
                        Err(err) => {
                            yield Err(err);
                            return;
                        }
                    }
                    if !response_body.is_empty() {
                        match encode_telemetry_frame(buffered.ttfb_ms, buffered.ttfb_ms, 0) {
                            Ok(frame) => yield Ok(frame),
                            Err(err) => {
                                yield Err(err);
                                return;
                            }
                        }
                        match encode_data_frame(&response_body) {
                            Ok(frame) => yield Ok(frame),
                            Err(err) => {
                                yield Err(err);
                                return;
                            }
                        }
                    }
                    match encode_telemetry_frame(
                        buffered.ttfb_ms,
                        Some(started_at.elapsed().as_millis() as u64),
                        buffered.upstream_bytes,
                    ) {
                        Ok(frame) => yield Ok(frame),
                        Err(err) => {
                            yield Err(err);
                            return;
                        }
                    }
                    match encode_stream_frame_ndjson(&StreamFrame::eof_with_summary(summary)) {
                        Ok(frame) => yield Ok(frame),
                        Err(err) => yield Err(err),
                    }
                }
                Err(BufferedUpstreamBodyError {
                    message,
                    ttfb_ms,
                    upstream_bytes,
                    first_byte_timeout,
                    idle_timeout,
                }) => {
                    match encode_headers_frame(
                        status_code,
                        original_headers,
                        &response_observation,
                    ) {
                        Ok(frame) => yield Ok(frame),
                        Err(err) => {
                            yield Err(err);
                            return;
                        }
                    }
                    let error_frame = if let Some(timeout) = first_byte_timeout {
                        encode_first_byte_timeout_frame(timeout)
                    } else if let Some(timeout) = idle_timeout {
                        encode_idle_timeout_frame(timeout)
                    } else {
                        encode_error_frame(message)
                    };
                    match error_frame {
                        Ok(frame) => yield Ok(frame),
                        Err(err) => {
                            yield Err(err);
                            return;
                        }
                    }
                    match encode_telemetry_frame(
                        ttfb_ms,
                        Some(started_at.elapsed().as_millis() as u64),
                        upstream_bytes,
                    ) {
                        Ok(frame) => yield Ok(frame),
                        Err(err) => {
                            yield Err(err);
                            return;
                        }
                    }
                    match encode_stream_frame_ndjson(&StreamFrame::eof_with_summary(None)) {
                        Ok(frame) => yield Ok(frame),
                        Err(err) => yield Err(err),
                    }
                }
            }
            return;
        }

        match encode_headers_frame(
            status_code,
            headers,
            &response_observation,
        ) {
            Ok(frame) => yield Ok(frame),
            Err(err) => {
                yield Err(err);
                return;
            }
        }

        let mut upstream_bytes = 0u64;
        let mut ttfb_ms = None;
        let mut first_chunk_telemetry_emitted = false;
        let mut prefetched_body_failed = false;
        for item in prefetched_body {
            match item {
                Ok(chunk) if chunk.is_empty() => continue,
                Ok(chunk) => {
                    stream_completion.observe_chunk(&chunk);
                    if ttfb_ms.is_none() {
                        ttfb_ms = Some(started_at.elapsed().as_millis() as u64);
                    }
                    if !first_chunk_telemetry_emitted {
                        match encode_telemetry_frame(ttfb_ms, ttfb_ms, upstream_bytes) {
                            Ok(frame) => yield Ok(frame),
                            Err(err) => {
                                yield Err(err);
                                return;
                            }
                        }
                        first_chunk_telemetry_emitted = true;
                    }
                    upstream_bytes += chunk.len() as u64;
                    observe_stream_chunk(
                        &mut stream_terminal_observer,
                        &normalized_observer_context,
                        private_stream_normalizer.as_mut(),
                        chunk.as_ref(),
                    );
                    match encode_data_frame(&chunk) {
                        Ok(frame) => yield Ok(frame),
                        Err(err) => {
                            yield Err(err);
                            return;
                        }
                    }
                }
                Err(_message) => {
                    warn!(
                        event_name = "stream_pump_body_read_error",
                        log_type = "ops",
                        status_code,
                        upstream_bytes,
                        error_category = "prefetched_body_read_failed",
                        "upstream body stream read error"
                    );
                    match encode_error_frame(UPSTREAM_STREAM_READ_ERROR_MESSAGE.to_string()) {
                        Ok(frame) => yield Ok(frame),
                        Err(encode_err) => {
                            yield Err(encode_err);
                            return;
                        }
                    }
                    prefetched_body_failed = true;
                    break;
                }
            }
        }
        if !prefetched_body_failed {
        let mut bytes_stream = direct_upstream_response_byte_stream(VecDeque::new(), response);
        loop {
            let item = if ttfb_ms.is_none() {
                match await_stream_first_byte(
                    bytes_stream.next(), started_at, stream_first_byte_timeout,
                ).await {
                    Ok(item) => item,
                    Err(timeout) => {
                        match encode_first_byte_timeout_frame(timeout) {
                            Ok(frame) => yield Ok(frame),
                            Err(err) => yield Err(err),
                        }
                        break;
                    }
                }
            } else {
                match await_stream_idle_read(bytes_stream.next(), stream_idle_timeout).await {
                    Ok(item) => item,
                    Err(timeout) => {
                        drop(bytes_stream);
                        if stream_completion.successful_completion()
                            || (!stream_completion.observed_terminal()
                                && stream_terminal_observer.latest_summary().is_some_and(|summary| {
                                summary.observed_finish && summary.parser_error.is_none()
                                    && summary.finish_reason.as_deref() != Some("error")
                            }))
                        {
                            break;
                        }
                        if stream_terminal_observer.latest_summary().is_some_and(|summary| {
                            summary.observed_finish && summary.parser_error.is_some()
                        }) {
                            // The terminal summary carries the original provider failure.
                            break;
                        }
                        match encode_idle_timeout_frame(timeout) {
                            Ok(frame) => yield Ok(frame),
                            Err(err) => yield Err(err),
                        }
                        break;
                    }
                }
            };
            let Some(item) = item else { break };
            match item {
                Ok(chunk) => {
                    stream_completion.observe_chunk(&chunk);
                    if ttfb_ms.is_none() {
                        ttfb_ms = Some(started_at.elapsed().as_millis() as u64);
                    }
                    if !first_chunk_telemetry_emitted {
                        match encode_telemetry_frame(ttfb_ms, ttfb_ms, upstream_bytes) {
                            Ok(frame) => yield Ok(frame),
                            Err(err) => {
                                yield Err(err);
                                return;
                            }
                        }
                        first_chunk_telemetry_emitted = true;
                    }
                    upstream_bytes += chunk.len() as u64;
                    observe_stream_chunk(
                        &mut stream_terminal_observer,
                        &normalized_observer_context,
                        private_stream_normalizer.as_mut(),
                        chunk.as_ref(),
                    );
                    match encode_data_frame(&chunk) {
                        Ok(frame) => yield Ok(frame),
                        Err(err) => {
                            yield Err(err);
                            return;
                        }
                    }
                }
                Err(_) => {
                    warn!(
                        event_name = "stream_pump_body_read_error",
                        log_type = "ops",
                        status_code,
                        upstream_bytes,
                        error_category = upstream_error_category,
                        "upstream body stream read error"
                    );
                    match encode_error_frame(UPSTREAM_STREAM_READ_ERROR_MESSAGE.to_string()) {
                        Ok(frame) => yield Ok(frame),
                        Err(err) => yield Err(err),
                    }
                    break;
                }
            }
        }
        }
        let summary = finalize_stream_terminal_summary(
            &mut stream_terminal_observer,
            &normalized_observer_context,
            private_stream_normalizer.as_mut(),
        );

        match encode_telemetry_frame(
            ttfb_ms,
            Some(started_at.elapsed().as_millis() as u64),
            upstream_bytes,
        ) {
            Ok(frame) => yield Ok(frame),
            Err(err) => {
                yield Err(err);
                return;
            }
        }
        match encode_stream_frame_ndjson(&StreamFrame::eof_with_summary(summary)) {
            Ok(frame) => yield Ok(frame),
            Err(err) => yield Err(err),
        }
    }
}

fn encode_headers_frame(
    status_code: u16,
    headers: BTreeMap<String, String>,
    response_observation: &ExecutionResponseObservation,
) -> Result<Bytes, IoError> {
    encode_stream_frame_ndjson(&StreamFrame {
        frame_type: StreamFrameType::Headers,
        payload: StreamFramePayload::Headers {
            status_code,
            headers,
            response_observation: Some(response_observation.clone()),
        },
    })
}

fn encode_telemetry_frame(
    ttfb_ms: Option<u64>,
    elapsed_ms: Option<u64>,
    upstream_bytes: u64,
) -> Result<Bytes, IoError> {
    encode_stream_frame_ndjson(&StreamFrame {
        frame_type: StreamFrameType::Telemetry,
        payload: StreamFramePayload::Telemetry {
            telemetry: ExecutionTelemetry {
                ttfb_ms,
                elapsed_ms,
                upstream_bytes: Some(upstream_bytes),
            },
        },
    })
}

fn encode_data_frame(chunk: &Bytes) -> Result<Bytes, IoError> {
    encode_stream_frame_ndjson(&StreamFrame {
        frame_type: StreamFrameType::Data,
        payload: StreamFramePayload::Data {
            chunk_b64: Some(base64::engine::general_purpose::STANDARD.encode(chunk)),
            text: None,
        },
    })
}

fn encode_error_frame(_message: String) -> Result<Bytes, IoError> {
    encode_stream_frame_ndjson(&StreamFrame {
        frame_type: StreamFrameType::Error,
        payload: StreamFramePayload::Error {
            error: ExecutionError {
                kind: ExecutionErrorKind::ProtocolError,
                phase: ExecutionPhase::StreamRead,
                message: UPSTREAM_STREAM_READ_ERROR_MESSAGE.to_string(),
                upstream_status: None,
                retryable: true,
                failover_recommended: true,
            },
        },
    })
}

fn encode_first_byte_timeout_frame(timeout: Duration) -> Result<Bytes, IoError> {
    encode_stream_frame_ndjson(&StreamFrame {
        frame_type: StreamFrameType::Error,
        payload: StreamFramePayload::Error {
            error: ExecutionError {
                kind: ExecutionErrorKind::FirstByteTimeout,
                phase: ExecutionPhase::FirstByte,
                message: stream_first_byte_timeout_message(timeout),
                upstream_status: None,
                retryable: true,
                failover_recommended: true,
            },
        },
    })
}

fn encode_idle_timeout_frame(timeout: Duration) -> Result<Bytes, IoError> {
    encode_stream_frame_ndjson(&StreamFrame {
        frame_type: StreamFrameType::Error,
        payload: StreamFramePayload::Error {
            error: ExecutionError {
                kind: ExecutionErrorKind::ReadTimeout,
                phase: ExecutionPhase::StreamRead,
                message: stream_idle_timeout_message(timeout),
                upstream_status: None,
                retryable: true,
                failover_recommended: true,
            },
        },
    })
}

async fn await_stream_first_byte<T, F>(
    future: F,
    started_at: Instant,
    timeout: Option<Duration>,
) -> Result<T, Duration>
where
    F: Future<Output = T>,
{
    let Some(timeout) = timeout else {
        return Ok(future.await);
    };
    let Some(remaining) = timeout.checked_sub(started_at.elapsed()) else {
        return Err(timeout);
    };
    if remaining.is_zero() {
        return Err(timeout);
    }
    tokio::time::timeout(remaining, future)
        .await
        .map_err(|_| timeout)
}

struct BufferedUpstreamBody {
    body_bytes: Vec<u8>,
    ttfb_ms: Option<u64>,
    upstream_bytes: u64,
}

struct BufferedUpstreamBodyError {
    message: String,
    ttfb_ms: Option<u64>,
    upstream_bytes: u64,
    first_byte_timeout: Option<Duration>,
    idle_timeout: Option<Duration>,
}

fn append_buffered_upstream_body_chunk(
    body_bytes: &mut Vec<u8>,
    chunk: &[u8],
    ttfb_ms: Option<u64>,
    upstream_bytes: &mut u64,
) -> Result<(), BufferedUpstreamBodyError> {
    *upstream_bytes = upstream_bytes.saturating_add(chunk.len() as u64);
    append_upstream_response_body_chunk(body_bytes, chunk).map_err(|error| {
        BufferedUpstreamBodyError {
            message: error.to_string(),
            ttfb_ms,
            upstream_bytes: *upstream_bytes,
            first_byte_timeout: None,
            idle_timeout: None,
        }
    })
}

fn response_headers_indicate_sse(headers: &BTreeMap<String, String>) -> bool {
    headers
        .get("content-type")
        .is_some_and(|value| value.to_ascii_lowercase().contains("text/event-stream"))
}

fn should_treat_upstream_response_as_stream(
    headers: &BTreeMap<String, String>,
    report_context: &Value,
) -> bool {
    if response_headers_indicate_sse(headers) {
        return true;
    }

    report_context
        .get("envelope_name")
        .and_then(Value::as_str)
        .is_some_and(|value| {
            value.eq_ignore_ascii_case(crate::execution::serving::KIRO_ENVELOPE_NAME)
        })
}

fn should_buffer_non_stream_response(
    headers: &BTreeMap<String, String>,
    upstream_content_length: Option<u64>,
    report_context: &Value,
) -> bool {
    if should_treat_upstream_response_as_stream(headers, report_context) {
        return false;
    }

    if report_context
        .get("upstream_is_stream")
        .and_then(Value::as_bool)
        == Some(false)
    {
        return true;
    }

    // `content-length` is intentionally removed from the response header map
    // before it reaches the execution stream.  Retain its parsed value as
    // internal metadata so only a declared fixed-length JSON response is
    // converted to the client's SSE contract.
    if report_context
        .get("upstream_is_stream")
        .and_then(Value::as_bool)
        == Some(true)
        && upstream_content_length.is_some()
        && headers
            .get("content-type")
            .is_some_and(|value| value.to_ascii_lowercase().contains("json"))
    {
        return true;
    }

    headers
        .get("content-length")
        .and_then(|value| value.trim().parse::<u64>().ok())
        .is_some()
}

async fn buffer_non_sse_upstream_body(
    prefetched_body: VecDeque<Result<Bytes, String>>,
    response: DirectUpstreamResponse,
    started_at: Instant,
    stream_first_byte_timeout: Option<Duration>,
    stream_idle_timeout: Option<Duration>,
) -> Result<BufferedUpstreamBody, BufferedUpstreamBodyError> {
    let mut body_bytes = Vec::new();
    let mut upstream_bytes = 0u64;
    let mut ttfb_ms = None;
    let upstream_error_category = upstream_stream_error_category(&response);
    let mut bytes_stream = direct_upstream_response_byte_stream(prefetched_body, response);
    loop {
        let item = if ttfb_ms.is_none() {
            match await_stream_first_byte(
                bytes_stream.next(),
                started_at,
                stream_first_byte_timeout,
            )
            .await
            {
                Ok(item) => item,
                Err(timeout) => {
                    return Err(BufferedUpstreamBodyError {
                        message: stream_first_byte_timeout_message(timeout),
                        ttfb_ms,
                        upstream_bytes,
                        first_byte_timeout: Some(timeout),
                        idle_timeout: None,
                    })
                }
            }
        } else {
            match await_stream_idle_read(bytes_stream.next(), stream_idle_timeout).await {
                Ok(item) => item,
                Err(timeout) => {
                    return Err(BufferedUpstreamBodyError {
                        message: stream_idle_timeout_message(timeout),
                        ttfb_ms,
                        upstream_bytes,
                        first_byte_timeout: None,
                        idle_timeout: Some(timeout),
                    })
                }
            }
        };
        let Some(item) = item else { break };
        match item {
            Ok(chunk) => {
                if ttfb_ms.is_none() {
                    ttfb_ms = Some(started_at.elapsed().as_millis() as u64);
                }
                append_buffered_upstream_body_chunk(
                    &mut body_bytes,
                    &chunk,
                    ttfb_ms,
                    &mut upstream_bytes,
                )?;
            }
            Err(_) => {
                warn!(
                    event_name = "stream_pump_body_read_error",
                    log_type = "ops",
                    upstream_bytes,
                    error_category = upstream_error_category,
                    "upstream body stream read error"
                );
                return Err(BufferedUpstreamBodyError {
                    message: UPSTREAM_STREAM_READ_ERROR_MESSAGE.to_string(),
                    ttfb_ms,
                    upstream_bytes,
                    first_byte_timeout: None,
                    idle_timeout: None,
                });
            }
        }
    }
    Ok(BufferedUpstreamBody {
        body_bytes,
        ttfb_ms,
        upstream_bytes,
    })
}

fn maybe_bridge_non_sse_sync_json_to_stream(
    status_code: u16,
    headers: &BTreeMap<String, String>,
    body_bytes: &[u8],
    provider_api_format: &str,
    report_context: &Value,
) -> Result<Option<crate::execution::serving::SyncToStreamBridgeOutcome>, GatewayError> {
    if !(200..300).contains(&status_code) || body_bytes.is_empty() {
        return Ok(None);
    }

    let decoded_body_bytes = decode_response_body_bytes(headers, body_bytes).map_err(|_error| {
        GatewayError::Internal("execution runtime response decode failed".to_string())
    })?;
    let Some(body_json) =
        parse_response_json(headers, decoded_body_bytes.as_ref()).map_err(|_| {
            GatewayError::Internal("execution runtime response JSON decode failed".to_string())
        })?
    else {
        return Ok(None);
    };
    let client_api_format = report_context
        .get("client_api_format")
        .and_then(Value::as_str)
        .unwrap_or(provider_api_format);
    maybe_bridge_standard_sync_json_to_stream(
        &body_json,
        provider_api_format,
        client_api_format,
        Some(report_context),
    )
}

fn rewrite_headers_for_bridged_sse_response(
    headers: &BTreeMap<String, String>,
    body_len: usize,
) -> BTreeMap<String, String> {
    let mut rewritten = headers.clone();
    rewritten.remove("content-encoding");
    rewritten.insert("content-type".to_string(), "text/event-stream".to_string());
    rewritten.insert("content-length".to_string(), body_len.to_string());
    rewritten
}

fn observe_stream_chunk(
    observer: &mut StreamingStandardTerminalObserver,
    report_context: &Value,
    private_stream_normalizer: Option<
        &mut crate::execution::serving::ProviderPrivateStreamNormalizer<'_>,
    >,
    chunk: &[u8],
) {
    if let Some(normalizer) = private_stream_normalizer {
        match normalizer.push_chunk(chunk) {
            Ok(normalized) => observer.push_bytes(report_context, &normalized),
            Err(_err) => {
                observer.disable_with_error("provider stream normalization failed");
            }
        }
    } else {
        observer.push_bytes(report_context, chunk);
    }
}

fn finalize_stream_terminal_summary(
    observer: &mut StreamingStandardTerminalObserver,
    report_context: &Value,
    private_stream_normalizer: Option<
        &mut crate::execution::serving::ProviderPrivateStreamNormalizer<'_>,
    >,
) -> Option<ExecutionStreamTerminalSummary> {
    if let Some(normalizer) = private_stream_normalizer {
        match normalizer.finish() {
            Ok(flushed) => observer.push_bytes(report_context, &flushed),
            Err(_err) => observer.disable_with_error("provider stream normalization failed"),
        }
    }

    match observer.finish(report_context) {
        Ok(summary) => summary,
        Err(_err) => {
            observer.disable_with_error("stream usage parsing failed");
            observer.latest_summary().cloned()
        }
    }
}

#[cfg(test)]
mod tests;
