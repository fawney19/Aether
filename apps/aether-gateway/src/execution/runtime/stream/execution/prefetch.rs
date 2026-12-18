use super::super::commit_policy::{
    StreamCommitGate, StreamCommitPolicy, StreamPrecommitObservation,
};
use super::super::error::decode_stream_error_body;
use super::frame_reader::{
    decode_stream_data_chunk, read_next_observed_stream_frame, ObservedStreamFrame,
};
use super::passthrough::await_direct_passthrough_first_item;
use super::upstream::next_direct_upstream_response_chunk;
use crate::dispatch::candidates::runtime::record_local_request_candidate_status;
use crate::execution::orchestration::{
    classify_failure_disposition, FailureDisposition, LocalFailoverAnalysis,
};
use crate::execution::runtime::transport::DirectUpstreamStreamExecution;
use crate::execution::runtime::{
    resolve_local_candidate_failover_analysis_stream, MAX_ERROR_BODY_BYTES,
};
use crate::execution::serving::api::{
    maybe_build_provider_private_stream_normalizer, maybe_build_stream_response_rewriter,
    normalize_provider_private_report_context, OPENAI_IMAGE_STREAM_PLAN_KIND,
};
use crate::infrastructure::clock::current_unix_ms as current_request_candidate_unix_ms;
use crate::{AppState, GatewayError};
use aether_contracts::{ExecutionPlan, StreamFramePayload};
use aether_data_contracts::repository::candidates::RequestCandidateStatus;
use aether_scheduling_selection::SchedulerRequestCandidateStatusUpdate;
use serde_json::{json, Value};
use std::collections::{BTreeMap, VecDeque};
use std::time::{Duration, Instant};
use tokio_util::codec::{FramedRead, LinesCodec};

const OAUTH_ERROR_PREFETCH_MAX_WAIT: Duration = Duration::from_millis(750);

#[derive(Debug)]
pub(super) struct PrefetchedStreamFailure {
    status_code: u16,
    response_text: String,
}

#[derive(Debug)]
pub(super) struct AnalyzedPrefetchedStreamFailure {
    pub(super) status_code: u16,
    pub(super) response_text: String,
    #[allow(dead_code)]
    pub(super) analysis: LocalFailoverAnalysis,
    pub(super) disposition: FailureDisposition,
}

pub(super) async fn analyze_prefetched_stream_failure(
    state: &AppState,
    plan: &ExecutionPlan,
    report_context: Option<&Value>,
    failure: PrefetchedStreamFailure,
) -> AnalyzedPrefetchedStreamFailure {
    let analysis = resolve_local_candidate_failover_analysis_stream(
        state,
        plan,
        report_context,
        failure.status_code,
        Some(failure.response_text.as_str()),
    )
    .await;
    let disposition = classify_failure_disposition(
        plan.provider_api_format.as_str(),
        analysis.classification,
        failure.status_code,
    );
    AnalyzedPrefetchedStreamFailure {
        status_code: failure.status_code,
        response_text: failure.response_text,
        analysis,
        disposition,
    }
}

pub(super) async fn prefetch_direct_anthropic_stream_failure(
    execution: &mut DirectUpstreamStreamExecution,
    plan: &ExecutionPlan,
    report_context: Option<&Value>,
) -> Option<PrefetchedStreamFailure> {
    if execution.status_code != 200 {
        return None;
    }
    let normalized_stream_report_context =
        normalize_provider_private_report_context(report_context);
    let policy = StreamCommitPolicy::for_response(
        true,
        execution.headers.get("content-type").map(String::as_str),
        plan.provider_api_format.as_str(),
        plan.client_api_format.as_str(),
        maybe_build_provider_private_stream_normalizer(report_context).is_some(),
        maybe_build_stream_response_rewriter(normalized_stream_report_context.as_ref()).is_some(),
        false,
    );
    if !policy.is_native_anthropic() {
        return None;
    }

    let mut gate = StreamCommitGate::new(policy);
    let mut semantic_commit_observed = false;
    let precommit_started_at = Instant::now();
    let max_wait = policy.max_precommit_wait()?;
    let mut observed_first_body = execution
        .prefetched_body
        .iter()
        .any(|item| item.as_ref().is_ok_and(|chunk| !chunk.is_empty()));
    while gate.is_uncommitted() {
        let wait = select_direct_anthropic_prefetch_wait(
            precommit_started_at,
            max_wait,
            execution.started_at,
            execution.stream_first_byte_timeout,
            observed_first_body,
            Instant::now(),
        );
        if wait.remaining.is_zero() {
            if wait.commit_on_timeout {
                gate.commit();
            }
            break;
        }
        let next_chunk = match tokio::time::timeout(
            wait.remaining,
            next_direct_upstream_response_chunk(&mut execution.response),
        )
        .await
        {
            Ok(result) => result,
            Err(_) => {
                if wait.commit_on_timeout {
                    gate.commit();
                }
                break;
            }
        };
        let chunk = match next_chunk {
            Ok(Some(chunk)) => chunk,
            Ok(None) => break,
            Err(error) => {
                execution.prefetched_body.push_back(Err(error));
                break;
            }
        };
        if chunk.is_empty() {
            continue;
        }
        observed_first_body = true;
        execution.prefetched_body.push_back(Ok(chunk.clone()));
        match gate.observe_provider_bytes(&chunk) {
            StreamPrecommitObservation::Pending => {}
            StreamPrecommitObservation::Commit => {
                semantic_commit_observed = true;
                break;
            }
            StreamPrecommitObservation::UpstreamError {
                status_code,
                body_json,
            } => {
                let response_text = serde_json::to_string(&body_json)
                    .unwrap_or_else(|_| String::from_utf8_lossy(&chunk).into_owned());
                return Some(PrefetchedStreamFailure {
                    status_code,
                    response_text,
                });
            }
        }
    }
    execution.stream_precommit_committed = semantic_commit_observed;
    None
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct DirectAnthropicPrefetchWait {
    pub(super) remaining: Duration,
    pub(super) commit_on_timeout: bool,
}

pub(super) fn select_direct_anthropic_prefetch_wait(
    precommit_started_at: Instant,
    max_precommit_wait: Duration,
    upstream_started_at: Instant,
    first_byte_timeout: Option<Duration>,
    observed_first_body: bool,
    now: Instant,
) -> DirectAnthropicPrefetchWait {
    let precommit_remaining =
        max_precommit_wait.saturating_sub(now.saturating_duration_since(precommit_started_at));
    if observed_first_body {
        return DirectAnthropicPrefetchWait {
            remaining: precommit_remaining,
            commit_on_timeout: true,
        };
    }
    let Some(first_byte_timeout) = first_byte_timeout else {
        return DirectAnthropicPrefetchWait {
            remaining: precommit_remaining,
            commit_on_timeout: true,
        };
    };
    let first_byte_remaining =
        first_byte_timeout.saturating_sub(now.saturating_duration_since(upstream_started_at));
    if first_byte_remaining <= precommit_remaining {
        DirectAnthropicPrefetchWait {
            remaining: first_byte_remaining,
            commit_on_timeout: false,
        }
    } else {
        DirectAnthropicPrefetchWait {
            remaining: precommit_remaining,
            commit_on_timeout: true,
        }
    }
}

pub(super) async fn prefetch_direct_stream_error_body(
    execution: &mut DirectUpstreamStreamExecution,
) -> Option<String> {
    let prefetch_started_at = Instant::now();
    let mut inspected = Vec::with_capacity(MAX_ERROR_BODY_BYTES);
    let mut fully_buffered = false;
    while inspected.len() < MAX_ERROR_BODY_BYTES {
        let remaining = OAUTH_ERROR_PREFETCH_MAX_WAIT.saturating_sub(prefetch_started_at.elapsed());
        if remaining.is_zero() {
            break;
        }
        let next_chunk = if execution.prefetched_body.is_empty() {
            match tokio::time::timeout(
                remaining,
                await_direct_passthrough_first_item(
                    next_direct_upstream_response_chunk(&mut execution.response),
                    execution.started_at,
                    execution.stream_first_byte_timeout,
                ),
            )
            .await
            {
                Ok(Ok(item)) => item,
                Ok(Err(_)) | Err(_) => break,
            }
        } else {
            match tokio::time::timeout(
                remaining,
                next_direct_upstream_response_chunk(&mut execution.response),
            )
            .await
            {
                Ok(item) => item,
                Err(_) => break,
            }
        };
        let chunk = match next_chunk {
            Ok(Some(chunk)) => chunk,
            Ok(None) => {
                fully_buffered = true;
                break;
            }
            Err(error) => {
                execution.prefetched_body.push_back(Err(error));
                break;
            }
        };
        if chunk.is_empty() {
            continue;
        }

        let remaining = MAX_ERROR_BODY_BYTES.saturating_sub(inspected.len());
        inspected.extend_from_slice(&chunk[..chunk.len().min(remaining)]);
        execution.prefetched_body.push_back(Ok(chunk));

        let response_text = String::from_utf8_lossy(&inspected);
        if aether_provider_transport::is_codex_agent_identity_invalid_task_response(
            execution.status_code,
            Some(response_text.as_ref()),
        ) {
            break;
        }
    }

    if inspected.is_empty() {
        return None;
    }
    if fully_buffered {
        let (body_json, _) = decode_stream_error_body(&execution.headers, &inspected);
        if let Some(body_json) = body_json {
            if let Ok(response_text) = serde_json::to_string(&body_json) {
                return Some(response_text);
            }
        }
    }
    Some(String::from_utf8_lossy(&inspected).into_owned())
}

pub(super) fn should_limit_direct_finalize_prefetch(
    plan_kind: &str,
    has_local_stream_rewriter: bool,
) -> bool {
    plan_kind == OPENAI_IMAGE_STREAM_PLAN_KIND || has_local_stream_rewriter
}

pub(super) fn should_skip_direct_finalize_prefetch(
    direct_stream_finalize_kind: Option<&str>,
    content_type: Option<&str>,
    provider_api_format: &str,
    client_api_format: &str,
    has_private_stream_normalizer: bool,
    has_local_stream_rewriter: bool,
    force_prefetch: bool,
) -> bool {
    StreamCommitPolicy::for_response(
        direct_stream_finalize_kind.is_some(),
        content_type,
        provider_api_format,
        client_api_format,
        has_private_stream_normalizer,
        has_local_stream_rewriter,
        force_prefetch,
    )
    .commits_on_response_headers()
}

pub(super) fn prefetched_openai_responses_body_has_output_boundary(body: &[u8]) -> bool {
    let Ok(text) = std::str::from_utf8(body) else {
        return true;
    };
    for line in text.lines() {
        let Some(data) = line.trim().strip_prefix("data:").map(str::trim) else {
            continue;
        };
        if data.is_empty() {
            continue;
        }
        if data == "[DONE]" {
            return true;
        }
        let Ok(event) = serde_json::from_str::<Value>(data) else {
            continue;
        };
        let event_type = event.get("type").and_then(Value::as_str).map(str::trim);
        if !event_type.is_some_and(|event_type| {
            matches!(
                event_type,
                "response.created" | "response.in_progress" | "response.queued"
            )
        }) {
            return true;
        }
    }
    false
}

pub(super) fn should_probe_success_failover_before_stream(
    headers: &BTreeMap<String, String>,
) -> bool {
    let content_type = headers
        .get("content-type")
        .map(String::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .unwrap_or_default()
        .to_ascii_lowercase();

    content_type.contains("json") || content_type.ends_with("+json")
}

pub(super) async fn record_prefetch_success_failover(
    state: &AppState,
    plan: &ExecutionPlan,
    report_context: Option<&Value>,
    elapsed_ms: u64,
) {
    let finished_at = current_request_candidate_unix_ms();
    record_local_request_candidate_status(
        state,
        plan,
        report_context,
        SchedulerRequestCandidateStatusUpdate {
            status: RequestCandidateStatus::Failed,
            status_code: Some(200),
            error_type: Some("success_failover_pattern".to_string()),
            error_message: Some("HTTP 200 response matched a precommit failover rule".to_string()),
            latency_ms: Some(elapsed_ms),
            started_at_unix_ms: None,
            finished_at_unix_ms: Some(finished_at),
        },
    )
    .await;
}

pub(super) async fn probe_local_stream_success_failover_text<R>(
    buffered_frames: &mut VecDeque<ObservedStreamFrame>,
    lines: &mut FramedRead<R, LinesCodec>,
) -> Result<Option<String>, GatewayError>
where
    R: tokio::io::AsyncRead + Unpin,
{
    while let Some(observed_frame) = read_next_observed_stream_frame(lines).await? {
        let probe_text = match &observed_frame.frame.payload {
            StreamFramePayload::Data { chunk_b64, text } => {
                match decode_stream_data_chunk(chunk_b64.as_deref(), text.as_deref()) {
                    Ok(chunk) if !chunk.is_empty() => {
                        Some(String::from_utf8_lossy(&chunk).into_owned())
                    }
                    Ok(_) | Err(_) => None,
                }
            }
            StreamFramePayload::Error { .. } | StreamFramePayload::Eof { .. } => None,
            StreamFramePayload::Headers { .. } | StreamFramePayload::Telemetry { .. } => None,
        };
        buffered_frames.push_back(observed_frame);
        if probe_text.is_some() {
            return Ok(probe_text);
        }
    }

    Ok(None)
}
