use super::super::capture_budget::StreamBodyCapture;
use super::super::commit_policy::{
    anthropic_error_status_code, StreamCommitGate, StreamCommitPolicy, StreamPrecommitObservation,
};
use super::super::error::{
    build_synthetic_non_success_stream_error_body, collect_error_body, decode_stream_error_body,
    inspect_prefetched_stream_body, read_next_frame,
    should_synthesize_non_success_stream_error_body,
    stream_client_error_status_code_for_upstream_status, synthetic_error_response_headers,
    StreamPrefetchInspection,
};
use super::capture::{
    append_budgeted_stream_capture_bytes, append_stream_capture_bytes,
    resolve_stream_body_buffer_limit,
};
use super::failures::{
    build_stream_failure_from_execution_error, build_stream_failure_from_provider_error_body,
    build_stream_failure_report, build_stream_transport_failure_report,
    handle_prefetch_provider_private_stream_error, handle_prefetch_stream_failure,
    submit_midstream_stream_failure, StreamFailureReport,
};
use super::frame_reader::{
    activate_post_stop_frame_read_budget, decode_stream_data_chunk, execution_stream_frame_codec,
    next_stream_frame, serialized_stream_frame_len, PostStopFrameReadBudget,
    PostStopLimitedStreamReader,
};
use super::inspection::ProviderStreamErrorInspection;
use super::kiro_usage::{
    maybe_apply_kiro_prompt_cache_usage_to_stream_summary, seed_kiro_report_context_input_tokens,
    seed_kiro_report_context_prompt_cache_usage, seed_kiro_simulated_cache_enabled,
};
use super::observation::{
    ensure_stream_terminal_summary_for_missing_observed_finish, finalize_stream_usage_observer,
    merge_observed_stream_terminal_summary, merge_stream_terminal_summary,
    observe_stream_usage_bytes, stream_requires_observed_terminal_event,
    stream_terminal_summary_missing_observed_finish_with_requirement,
    stream_terminal_summary_represents_failure_with_requirement, StreamUsageObservationBuffer,
};
use super::prefetch::{
    prefetched_openai_responses_body_has_output_boundary, probe_local_stream_success_failover_text,
    record_prefetch_success_failover, should_limit_direct_finalize_prefetch,
    should_probe_success_failover_before_stream,
};
use super::response::{
    anthropic_premature_eof_error_body, build_anthropic_premature_eof_failure,
    encode_openai_image_failed_event, encode_terminal_sse_error_event_for_plan,
    normalize_declared_stream_response_headers, parse_prefetched_sync_json_body,
    resolve_provider_stream_error_status_code, response_headers_indicate_sse,
    should_normalize_declared_stream_response_headers, success_failover_matchable_body,
    wrap_non_json_binary_stream_error_for_client,
};
use super::settlement::{
    build_stream_error_sync_payload, build_stream_usage_payload, record_stream_pending_lifecycle,
    record_stream_terminal_usage, record_sync_terminal_usage_with_handoff,
    with_stream_error_trace_context,
};
use super::sse::{
    build_sse_body_stream, client_format_allows_proxy_generated_sse_control_blocks,
    ClientVisibleStreamCompletionTracker, SSE_KEEPALIVE_INTERVAL,
};
use super::telemetry::{
    build_terminal_stream_telemetry, maybe_capture_first_stream_event_telemetry,
    report_context_with_request_diagnostics, report_context_with_stage_trace,
    should_refresh_stream_usage_telemetry, stream_elapsed_ms_at, stream_elapsed_ms_since,
    usage_refresh_telemetry, StageElapsedGuard,
};
use crate::api::constants::{CONTROL_CANDIDATE_ID_HEADER, CONTROL_REQUEST_ID_HEADER};
use crate::api::control::GatewayControlDecision;
use crate::api::response::{
    attach_control_metadata_headers, build_client_response_from_parts,
    build_client_response_from_parts_with_mutator,
};
use crate::dispatch::candidates::runtime::{
    record_local_request_candidate_status, record_local_request_candidate_status_snapshot,
    snapshot_local_request_candidate_status,
};
use crate::dispatch::provider_pool_demand::ProviderPoolInFlightGuard;
use crate::execution::orchestration::{
    apply_local_execution_effect, classify_failure_disposition, spawn_local_oauth_success_effect,
    LocalAdaptiveRateLimitEffect, LocalAdaptiveSuccessEffect, LocalAttemptFailureEffect,
    LocalExecutionEffect, LocalExecutionEffectContext, LocalHealthFailureEffect,
    LocalHealthSuccessEffect, LocalOAuthInvalidationEffect, LocalOAuthSuccessEffect,
    LocalPoolErrorEffect,
};
use crate::execution::runtime::kiro_cache::kiro_simulated_cache_enabled_from_report_context;
use crate::execution::runtime::submission::submit_local_core_error_or_sync_finalize;
use crate::execution::runtime::transport::record_manual_proxy_stream_error;
use crate::execution::runtime::{
    ai_attempt_retry_scope_from_failure_disposition, apply_endpoint_response_header_rules,
    attach_provider_response_headers_to_report_context, local_failover_response_text,
    resolve_core_stream_direct_finalize_report_kind,
    resolve_core_stream_error_finalize_report_kind,
    resolve_local_candidate_failover_analysis_stream, should_fallback_to_control_stream,
    should_retry_next_local_candidate_stream, LocalFailoverDecision, MAX_STREAM_PREFETCH_BYTES,
    MAX_STREAM_PREFETCH_FRAMES,
};
use crate::execution::serving::api::{
    extract_provider_private_stream_error_body, maybe_bridge_standard_sync_json_to_stream,
    maybe_build_provider_private_stream_normalizer, maybe_build_stream_response_rewriter,
    normalize_provider_private_report_context, StreamingStandardTerminalObserver,
    OPENAI_IMAGE_STREAM_PLAN_KIND,
};
use crate::execution::serving::is_openai_responses_family_format;
use crate::infrastructure::clock::current_unix_ms as current_request_candidate_unix_ms;
use crate::observability::log_ids::short_request_id;
use crate::observability::request_diagnostics::current_request_diagnostics;
use crate::observability::stage_metrics::{observe_gateway_stage_trace_ms, RequestStageTrace};
use crate::usage::submit_stream_report;
use crate::{AppState, GatewayError};
use aether_ai_serving::AiAttemptRetryScope;
use aether_contracts::{
    ExecutionPlan, ExecutionResponseObservation, ExecutionStreamTerminalSummary,
    ExecutionTelemetry, StreamFramePayload,
};
use aether_data_contracts::repository::candidates::RequestCandidateStatus;
use aether_scheduling_selection::{
    parse_request_candidate_report_context, SchedulerRequestCandidateStatusUpdate,
};
use aether_usage_runtime::build_lifecycle_usage_seed;
use async_stream::stream;
use axum::body::{Body, Bytes};
use axum::http::Response;
use futures_util::stream::BoxStream;
use serde_json::json;
use std::collections::VecDeque;
use std::io::Error as IoError;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::mpsc;
use tokio::time::MissedTickBehavior;
use tokio_util::codec::FramedRead;
use tracing::{debug, warn};

const STREAM_IDLE_LOG_INTERVAL: Duration = Duration::from_secs(60);
const STREAM_IDLE_LOG_INTERVAL_MS: u64 = 60_000;
const REWRITTEN_STREAM_PREFETCH_TIMEOUT: Duration = Duration::from_millis(750);

const ANTHROPIC_POST_STOP_DRAIN_MAX_WAIT: Duration = Duration::from_millis(250);
const ANTHROPIC_POST_STOP_DRAIN_MAX_FRAMES: usize = 8;
pub(super) const ANTHROPIC_POST_STOP_DRAIN_MAX_BYTES: usize = 64 * 1024;

pub(super) async fn execute_stream_from_frame_stream(
    state: &AppState,
    plan: ExecutionPlan,
    trace_id: &str,
    decision: &GatewayControlDecision,
    plan_kind: &str,
    report_kind: Option<String>,
    report_context: Option<serde_json::Value>,
    candidate_started_unix_secs: u64,
    stream_started_at: Instant,
    stage_trace: RequestStageTrace,
    lifecycle_pending_recorded: bool,
    frame_stream: BoxStream<'static, Result<Bytes, IoError>>,
    in_flight_guard: Option<ProviderPoolInFlightGuard>,
) -> Result<Option<Response<Body>>, GatewayError> {
    execute_stream_from_frame_stream_with_retry_scope(
        state,
        plan,
        trace_id,
        decision,
        plan_kind,
        report_kind,
        report_context,
        candidate_started_unix_secs,
        stream_started_at,
        stage_trace,
        lifecycle_pending_recorded,
        frame_stream,
        false,
        in_flight_guard,
        None,
        None,
        None,
    )
    .await
}

#[allow(clippy::too_many_arguments)]
pub(super) async fn execute_stream_from_frame_stream_with_retry_scope(
    state: &AppState,
    plan: ExecutionPlan,
    trace_id: &str,
    decision: &GatewayControlDecision,
    plan_kind: &str,
    report_kind: Option<String>,
    report_context: Option<serde_json::Value>,
    candidate_started_unix_secs: u64,
    stream_started_at: Instant,
    mut stage_trace: RequestStageTrace,
    lifecycle_pending_recorded: bool,
    frame_stream: BoxStream<'static, Result<Bytes, IoError>>,
    stream_precommit_committed: bool,
    in_flight_guard: Option<ProviderPoolInFlightGuard>,
    mut retry_scope_out: Option<&mut AiAttemptRetryScope>,
    mut retry_fallback_out: Option<&mut Option<Response<Body>>>,
    fallback_response_observation: Option<ExecutionResponseObservation>,
) -> Result<Option<Response<Body>>, GatewayError> {
    let request_id = plan.request_id.as_str();
    let request_id_for_log = short_request_id(request_id);
    let candidate_id = plan.candidate_id.as_deref();
    let provider_name = plan.provider_name.as_deref().unwrap_or("-");
    let model_name = plan.model_name.as_deref().unwrap_or("-");
    let lifecycle_seed = build_lifecycle_usage_seed(&plan, report_context.as_ref());
    if !lifecycle_pending_recorded {
        record_stream_pending_lifecycle(state, &lifecycle_seed, &mut stage_trace).await;
    }
    let max_stream_body_buffer_bytes = resolve_stream_body_buffer_limit(state).await;
    let request_candidate_status_snapshot =
        snapshot_local_request_candidate_status(&plan, report_context.as_ref());
    let candidate_index = parse_request_candidate_report_context(report_context.as_ref())
        .and_then(|context| context.candidate_index)
        .map(|value| value.to_string())
        .unwrap_or_else(|| "-".to_string());
    let reader = PostStopLimitedStreamReader::new(frame_stream, PostStopFrameReadBudget::new());
    let mut lines = FramedRead::new(reader, execution_stream_frame_codec());

    let first_frame_started_at = Instant::now();
    let first_frame = read_next_frame(&mut lines).await?.ok_or_else(|| {
        GatewayError::Internal("execution runtime stream ended before headers frame".to_string())
    })?;
    observe_gateway_stage_trace_ms(
        &mut stage_trace,
        "stream_first_frame",
        first_frame_started_at.elapsed().as_millis() as u64,
    );
    let StreamFramePayload::Headers {
        status_code,
        mut headers,
        response_observation,
    } = first_frame.payload
    else {
        return Err(GatewayError::Internal(
            "execution runtime stream must start with headers frame".to_string(),
        ));
    };
    let response_observation = response_observation
        .or(fallback_response_observation)
        .unwrap_or(ExecutionResponseObservation {
            request_started_at_unix_ms: candidate_started_unix_secs,
            response_headers_observed_at_unix_ms: current_request_candidate_unix_ms(),
            request_order_id: uuid::Uuid::now_v7().to_string(),
        });
    let mut report_context = attach_provider_response_headers_to_report_context(
        report_context,
        &headers,
        response_observation.request_started_at_unix_ms,
        response_observation.response_headers_observed_at_unix_ms,
        &response_observation.request_order_id,
    );
    spawn_local_oauth_success_effect(
        state.clone(),
        &plan,
        report_context.as_ref(),
        LocalOAuthSuccessEffect {
            status_code,
            request_started_at_unix_ms: Some(response_observation.request_started_at_unix_ms),
            request_order_id: Some(&response_observation.request_order_id),
        },
    );
    if status_code == 200 {
        seed_kiro_simulated_cache_enabled(state, &plan, &mut report_context).await;
        if kiro_simulated_cache_enabled_from_report_context(report_context.as_ref()) {
            seed_kiro_report_context_input_tokens(&plan, &mut report_context);
        }
        seed_kiro_report_context_prompt_cache_usage(state, &plan, &mut report_context).await;
    }
    let mut buffered_frames = VecDeque::new();
    let mut stream_terminal_summary: Option<ExecutionStreamTerminalSummary> = None;
    let direct_stream_finalize_kind = resolve_core_stream_direct_finalize_report_kind(plan_kind);
    if status_code == 200
        && direct_stream_finalize_kind.is_none()
        && should_probe_success_failover_before_stream(&headers)
    {
        let success_probe_text =
            probe_local_stream_success_failover_text(&mut buffered_frames, &mut lines).await?;
        if should_retry_next_local_candidate_stream(
            state,
            &plan,
            plan_kind,
            report_context.as_ref(),
            status_code,
            success_probe_text.as_deref(),
        )
        .await
        {
            let terminal_unix_secs = current_request_candidate_unix_ms();
            record_local_request_candidate_status(
                state,
                &plan,
                report_context.as_ref(),
                SchedulerRequestCandidateStatusUpdate {
                    status: RequestCandidateStatus::Failed,
                    status_code: Some(status_code),
                    error_type: Some("success_failover_pattern".to_string()),
                    error_message: Some(
                        "execution runtime stream matched provider success failover rule"
                            .to_string(),
                    ),
                    latency_ms: None,
                    started_at_unix_ms: Some(candidate_started_unix_secs),
                    finished_at_unix_ms: Some(terminal_unix_secs),
                },
            )
            .await;
            warn!(
                event_name = "local_stream_candidate_retry_scheduled",
                log_type = "event",
                trace_id = %trace_id,
                request_id = %request_id_for_log,
                status_code,
                provider_name = provider_name,
                endpoint_id = %plan.endpoint_id,
                key_id = %plan.key_id,
                model_name,
                candidate_index = candidate_index.as_str(),
                "gateway local stream decision retrying next candidate after success failover rule match"
            );
            return Ok(None);
        }
    }

    let stream_error_finalize_kind =
        resolve_core_stream_error_finalize_report_kind(plan_kind, status_code);

    if !(200..300).contains(&status_code) {
        let provider_error_body = collect_error_body(&mut lines).await?;
        let private_error_body_json = extract_provider_private_stream_error_body(
            report_context.as_ref(),
            &provider_error_body,
        );
        let provider_private_error_decoded = private_error_body_json.is_some();
        let synthetic_body_json = (!provider_private_error_decoded
            && should_synthesize_non_success_stream_error_body(status_code, &provider_error_body))
        .then(|| build_synthetic_non_success_stream_error_body(status_code, &headers));
        let (provider_body_json, provider_body_base64) =
            if let Some(error_body_json) = private_error_body_json {
                (Some(error_body_json), None)
            } else {
                decode_stream_error_body(&headers, &provider_error_body)
            };
        let client_status_code = stream_client_error_status_code_for_upstream_status(status_code);
        let wrapped_binary_body_json = if provider_private_error_decoded {
            None
        } else {
            wrap_non_json_binary_stream_error_for_client(plan_kind, &headers, &provider_error_body)?
        };
        let (client_body_json, client_error_body, payload_client_body_json) =
            if let Some(body_json) = synthetic_body_json.or(wrapped_binary_body_json) {
                let body_bytes = serde_json::to_vec(&body_json)
                    .map_err(|err| GatewayError::Internal(err.to_string()))?;
                (Some(body_json.clone()), body_bytes, Some(body_json))
            } else if provider_private_error_decoded {
                let body_json = provider_body_json.clone().ok_or_else(|| {
                    GatewayError::Internal(
                        "decoded provider private stream error body is missing".to_string(),
                    )
                })?;
                let body_bytes = serde_json::to_vec(&body_json)
                    .map_err(|err| GatewayError::Internal(err.to_string()))?;
                (Some(body_json), body_bytes, None)
            } else {
                (
                    provider_body_json.clone(),
                    provider_error_body.clone(),
                    provider_body_json.clone(),
                )
            };
        let error_response_text =
            local_failover_response_text(client_body_json.as_ref(), &client_error_body, None);
        let failover_analysis = resolve_local_candidate_failover_analysis_stream(
            state,
            &plan,
            report_context.as_ref(),
            status_code,
            error_response_text.as_deref(),
        )
        .await;
        apply_local_execution_effect(
            state,
            LocalExecutionEffectContext {
                plan: &plan,
                report_context: report_context.as_ref(),
            },
            LocalExecutionEffect::AttemptFailure(LocalAttemptFailureEffect {
                status_code,
                classification: failover_analysis.classification,
            }),
        )
        .await;
        apply_local_execution_effect(
            state,
            LocalExecutionEffectContext {
                plan: &plan,
                report_context: report_context.as_ref(),
            },
            LocalExecutionEffect::AdaptiveRateLimit(LocalAdaptiveRateLimitEffect {
                status_code,
                classification: failover_analysis.classification,
                headers: Some(&headers),
            }),
        )
        .await;
        apply_local_execution_effect(
            state,
            LocalExecutionEffectContext {
                plan: &plan,
                report_context: report_context.as_ref(),
            },
            LocalExecutionEffect::HealthFailure(LocalHealthFailureEffect {
                status_code,
                classification: failover_analysis.classification,
            }),
        )
        .await;
        apply_local_execution_effect(
            state,
            LocalExecutionEffectContext {
                plan: &plan,
                report_context: report_context.as_ref(),
            },
            LocalExecutionEffect::OauthInvalidation(LocalOAuthInvalidationEffect {
                status_code,
                response_text: error_response_text.as_deref(),
            }),
        )
        .await;
        apply_local_execution_effect(
            state,
            LocalExecutionEffectContext {
                plan: &plan,
                report_context: report_context.as_ref(),
            },
            LocalExecutionEffect::PoolError(LocalPoolErrorEffect {
                status_code,
                classification: failover_analysis.classification,
                headers: &headers,
                error_body: error_response_text.as_deref(),
            }),
        )
        .await;
        let failover_decision = failover_analysis.decision;
        debug!(
            event_name = "execution_runtime_stream_failover_decided",
            log_type = "debug",
            trace_id = %trace_id,
            request_id = %request_id_for_log,
            candidate_id = ?candidate_id,
            plan_kind,
            status_code,
            provider_name,
            endpoint_id = %plan.endpoint_id,
            key_id = %plan.key_id,
            model_name,
            candidate_index = candidate_index.as_str(),
            failover_decision = failover_decision.as_str(),
            "gateway resolved execution runtime stream failover decision"
        );
        if matches!(failover_decision, LocalFailoverDecision::RetryNextCandidate) {
            let failure_disposition = classify_failure_disposition(
                &plan.provider_api_format,
                failover_analysis.classification,
                status_code,
            );
            if let Some(retry_scope) = retry_scope_out.as_deref_mut() {
                *retry_scope = ai_attempt_retry_scope_from_failure_disposition(failure_disposition);
            }
            if failure_disposition.preserve_upstream_error {
                if let Some(retry_fallback) = retry_fallback_out.as_deref_mut() {
                    let mut fallback_headers = headers.clone();
                    apply_endpoint_response_header_rules(
                        state,
                        &plan,
                        &mut fallback_headers,
                        provider_body_json.as_ref(),
                    )
                    .await?;
                    *retry_fallback = Some(attach_control_metadata_headers(
                        build_client_response_from_parts(
                            status_code,
                            &fallback_headers,
                            Body::from(provider_error_body.clone()),
                            trace_id,
                            Some(decision),
                        )?,
                        Some(request_id),
                        candidate_id,
                    )?);
                }
            }
            let terminal_unix_secs = current_request_candidate_unix_ms();
            let error_trace_report_context = with_stream_error_trace_context(
                report_context.as_ref(),
                status_code,
                &headers,
                provider_body_json.as_ref(),
                &provider_error_body,
                error_response_text.as_deref(),
                failover_analysis,
            );
            record_local_request_candidate_status(
                state,
                &plan,
                error_trace_report_context
                    .as_ref()
                    .or(report_context.as_ref()),
                SchedulerRequestCandidateStatusUpdate {
                    status: RequestCandidateStatus::Failed,
                    status_code: Some(status_code),
                    error_type: Some("retryable_upstream_status".to_string()),
                    error_message: Some(format!(
                        "execution runtime stream returned retryable status {status_code}"
                    )),
                    latency_ms: None,
                    started_at_unix_ms: Some(candidate_started_unix_secs),
                    finished_at_unix_ms: Some(terminal_unix_secs),
                },
            )
            .await;
            warn!(
                event_name = "local_stream_candidate_retry_scheduled",
                log_type = "event",
                trace_id = %trace_id,
                request_id = %request_id_for_log,
                status_code,
                provider_name = provider_name,
                endpoint_id = %plan.endpoint_id,
                key_id = %plan.key_id,
                model_name,
                candidate_index = candidate_index.as_str(),
                "gateway local stream decision retrying next candidate after retryable execution runtime status"
            );
            return Ok(None);
        }

        if !matches!(failover_decision, LocalFailoverDecision::StopLocalFailover)
            && should_fallback_to_control_stream(
                plan_kind,
                status_code,
                stream_error_finalize_kind.is_some(),
            )
        {
            let terminal_unix_secs = current_request_candidate_unix_ms();
            let error_trace_report_context = with_stream_error_trace_context(
                report_context.as_ref(),
                status_code,
                &headers,
                provider_body_json.as_ref(),
                &provider_error_body,
                error_response_text.as_deref(),
                failover_analysis,
            );
            record_local_request_candidate_status(
                state,
                &plan,
                error_trace_report_context
                    .as_ref()
                    .or(report_context.as_ref()),
                SchedulerRequestCandidateStatusUpdate {
                    status: RequestCandidateStatus::Failed,
                    status_code: Some(status_code),
                    error_type: Some("control_fallback".to_string()),
                    error_message: Some(format!(
                        "stream decision fell back to control after status {status_code}"
                    )),
                    latency_ms: None,
                    started_at_unix_ms: Some(candidate_started_unix_secs),
                    finished_at_unix_ms: Some(terminal_unix_secs),
                },
            )
            .await;
            return Ok(None);
        }

        let mut client_headers = if (300..400).contains(&status_code) {
            let mut headers = synthetic_error_response_headers(headers.clone());
            headers.insert(
                "x-aether-upstream-status".to_string(),
                status_code.to_string(),
            );
            headers
        } else {
            headers.clone()
        };
        if provider_private_error_decoded {
            client_headers.remove("content-encoding");
            client_headers.remove("content-length");
            client_headers.insert("content-type".to_string(), "application/json".to_string());
        }
        apply_endpoint_response_header_rules(
            state,
            &plan,
            &mut client_headers,
            client_body_json.as_ref(),
        )
        .await?;

        let client_response_headers = client_headers.clone();
        let error_trace_report_context = with_stream_error_trace_context(
            report_context.as_ref(),
            status_code,
            &headers,
            provider_body_json.as_ref(),
            &provider_error_body,
            error_response_text.as_deref(),
            failover_analysis,
        );
        let payload = build_stream_error_sync_payload(
            trace_id,
            stream_error_finalize_kind
                .as_deref()
                .or(report_kind.as_deref())
                .unwrap_or_default()
                .to_string(),
            error_trace_report_context.or(report_context),
            status_code,
            headers.clone(),
            provider_body_json,
            provider_body_base64,
            client_headers,
            payload_client_body_json,
            None,
        );
        record_sync_terminal_usage_with_handoff(
            state,
            &plan,
            payload.report_context.as_ref(),
            &payload,
        )
        .await;
        let terminal_unix_secs = current_request_candidate_unix_ms();
        record_local_request_candidate_status(
            state,
            &plan,
            payload.report_context.as_ref(),
            SchedulerRequestCandidateStatusUpdate {
                status: RequestCandidateStatus::Failed,
                status_code: Some(status_code),
                error_type: Some("execution_runtime_stream_non_success_status".to_string()),
                error_message: Some(format!(
                    "execution runtime stream returned non-success status {status_code}"
                )),
                latency_ms: None,
                started_at_unix_ms: Some(candidate_started_unix_secs),
                finished_at_unix_ms: Some(terminal_unix_secs),
            },
        )
        .await;
        if stream_error_finalize_kind.is_some() {
            let response =
                submit_local_core_error_or_sync_finalize(state, trace_id, decision, payload)
                    .await?;
            return Ok(Some(attach_control_metadata_headers(
                response,
                Some(request_id),
                candidate_id,
            )?));
        }
        let response = if (300..400).contains(&status_code) {
            build_client_response_from_parts_with_mutator(
                client_status_code,
                &client_response_headers,
                Body::from(client_error_body),
                trace_id,
                Some(decision),
                |headers| {
                    headers.insert(
                        http::HeaderName::from_static("x-aether-upstream-status"),
                        http::HeaderValue::from_str(&status_code.to_string())
                            .map_err(|error| GatewayError::Internal(error.to_string()))?,
                    );
                    Ok(())
                },
            )?
        } else {
            build_client_response_from_parts(
                client_status_code,
                &client_response_headers,
                Body::from(client_error_body),
                trace_id,
                Some(decision),
            )?
        };
        return Ok(Some(attach_control_metadata_headers(
            response,
            Some(request_id),
            candidate_id,
        )?));
    }

    let normalized_stream_report_context =
        normalize_provider_private_report_context(report_context.as_ref());
    // Observers follow the live protocol stream across prefetch and transfer.
    // Diagnostic capture limits must never determine parser state.
    let stream_usage_report_context = normalized_stream_report_context.clone().or_else(|| {
        Some(json!({
            "provider_api_format": plan.provider_api_format.as_str(),
            "client_api_format": plan.client_api_format.as_str(),
        }))
    });
    let mut stream_usage_observer = stream_usage_report_context
        .as_ref()
        .map(|_| StreamingStandardTerminalObserver::default());
    let mut stream_usage_observer_buffered =
        StreamUsageObservationBuffer::new(max_stream_body_buffer_bytes);
    let mut provider_error_inspection = ProviderStreamErrorInspection::default();
    let mut prefetched_provider_error = None;
    let upstream_headers = headers.clone();
    let mut private_stream_normalizer =
        maybe_build_provider_private_stream_normalizer(report_context.as_ref());
    let mut local_stream_rewriter =
        maybe_build_stream_response_rewriter(normalized_stream_report_context.as_ref());
    if private_stream_normalizer.is_some() || local_stream_rewriter.is_some() {
        headers.remove("content-encoding");
        headers.remove("content-length");
        headers.insert("content-type".to_string(), "text/event-stream".to_string());
    }
    let upstream_content_type = upstream_headers.get("content-type").map(String::as_str);
    let normalized_declared_stream_headers = private_stream_normalizer.is_none()
        && local_stream_rewriter.is_none()
        && should_normalize_declared_stream_response_headers(
            plan_kind,
            status_code,
            &upstream_headers,
            report_context.as_ref(),
        );
    if normalized_declared_stream_headers {
        normalize_declared_stream_response_headers(&mut headers);
        debug!(
            event_name = "execution_runtime_stream_content_type_corrected",
            log_type = "debug",
            trace_id = %trace_id,
            request_id = %request_id_for_log,
            candidate_id = ?candidate_id,
            plan_kind,
            provider_name,
            endpoint_id = %plan.endpoint_id,
            key_id = %plan.key_id,
            model_name,
            candidate_index = candidate_index.as_str(),
            upstream_content_type = upstream_content_type.unwrap_or("-"),
            "gateway normalized declared upstream stream response headers for the client"
        );
    }
    let prefetch_for_cyber_failover =
        is_openai_responses_family_format(plan.provider_api_format.as_str())
            && crate::execution::orchestration::routing_execution_policy_from_report_context(
                report_context.as_ref(),
            )
            .is_some_and(|policy| policy.cyber_continue_failover);
    let prefetch_failover_policy = crate::execution::orchestration::resolve_local_failover_policy(
        state,
        &plan,
        report_context.as_ref(),
    )
    .await;
    let prefetch_success_patterns = prefetch_failover_policy
        .routing_rules
        .success_failover_patterns
        .iter()
        .map(|rule| (&rule.pattern, &rule.status_codes))
        .chain(
            prefetch_failover_policy
                .success_failover_patterns
                .iter()
                .map(|rule| (&rule.pattern, &rule.status_codes)),
        )
        .filter(|_| {
            !crate::execution::runtime::fallback::openai_image_success_disables_local_success_failover(
                &plan,
                status_code,
            )
        })
        .filter(|(_, status_codes)| status_codes.is_empty() || status_codes.contains(&200))
        .filter_map(|(pattern, _)| regex::Regex::new(pattern.trim()).ok())
        .collect::<Vec<_>>();
    let stream_commit_policy = StreamCommitPolicy::for_response(
        direct_stream_finalize_kind.is_some(),
        upstream_content_type,
        plan.provider_api_format.as_str(),
        plan.client_api_format.as_str(),
        private_stream_normalizer.is_some(),
        local_stream_rewriter.is_some(),
        prefetch_for_cyber_failover || !prefetch_success_patterns.is_empty(),
    )
    .with_precommit_wait(Duration::from_millis(
        plan.timeouts
            .as_ref()
            .and_then(|timeouts| timeouts.first_byte_ms)
            .unwrap_or(30_000)
            .max(1),
    ));
    let reuse_committed_precommit = stream_precommit_committed
        && stream_commit_policy.is_native_anthropic()
        && prefetch_success_patterns.is_empty();
    let skip_direct_finalize_prefetch =
        stream_commit_policy.commits_on_response_headers() || reuse_committed_precommit;
    let limit_direct_finalize_prefetch =
        should_limit_direct_finalize_prefetch(plan_kind, local_stream_rewriter.is_some())
            || stream_commit_policy.requires_bounded_frame_wait()
            || !prefetch_success_patterns.is_empty();
    let mut stream_commit_gate = StreamCommitGate::new(stream_commit_policy);
    let mut prefetch_client_completion_tracker = ClientVisibleStreamCompletionTracker::default();
    let mut prefetched_client_visible_stream_completed = false;
    let mut prefetched_anthropic_message_stop_observed_at = None;
    let mut prefetched_anthropic_post_stop_buffer_over_limit = false;
    if reuse_committed_precommit {
        stream_commit_gate.commit();
    }
    let mut prefetched_chunks: Vec<Bytes> = Vec::new();
    let mut provider_prefetched_body = StreamBodyCapture::default();
    let mut provider_prefetched_bytes = 0_u64;
    let mut provider_prefetched_body_truncated = false;
    let mut prefetched_body = Vec::new();
    let mut prefetched_inspection_body = Vec::new();
    let mut prefetched_inspection_body_truncated = false;
    let mut prefetched_telemetry: Option<ExecutionTelemetry> = None;
    let mut prefetched_usage_telemetry: Option<ExecutionTelemetry> = None;
    let mut reached_eof = false;
    let mut sync_json_stream_bridge_active = false;
    let precommit_started_at = Instant::now();
    if skip_direct_finalize_prefetch {
        debug!(
            event_name = "execution_runtime_stream_prefetch_skipped",
            log_type = "debug",
            trace_id = %trace_id,
            request_id = %request_id_for_log,
            candidate_id = ?candidate_id,
            plan_kind,
            provider_name,
            endpoint_id = %plan.endpoint_id,
            key_id = %plan.key_id,
            model_name,
            candidate_index = candidate_index.as_str(),
            content_type = upstream_content_type.unwrap_or("-"),
            provider_api_format = plan.provider_api_format.as_str(),
            client_api_format = plan.client_api_format.as_str(),
            "gateway skipped direct finalize prefetch for same-format passthrough stream"
        );
    }
    if let Some(report_kind) = direct_stream_finalize_kind
        .as_ref()
        .filter(|_| !skip_direct_finalize_prefetch)
    {
        while (stream_commit_policy.requires_bounded_frame_wait()
            || prefetched_chunks.len() < MAX_STREAM_PREFETCH_FRAMES)
            && prefetched_inspection_body.len() < MAX_STREAM_PREFETCH_BYTES
        {
            let next_frame_result = if limit_direct_finalize_prefetch {
                let prefetch_timeout = stream_commit_policy
                    .max_precommit_wait()
                    .map(|max_wait| max_wait.saturating_sub(precommit_started_at.elapsed()))
                    .unwrap_or(REWRITTEN_STREAM_PREFETCH_TIMEOUT);
                if prefetch_timeout.is_zero() && !stream_commit_policy.requires_bounded_frame_wait()
                {
                    stream_commit_gate.commit();
                    debug!(
                        event_name = "execution_runtime_stream_prefetch_limited",
                        log_type = "debug",
                        trace_id = %trace_id,
                        request_id = %request_id_for_log,
                        candidate_id = ?candidate_id,
                        plan_kind,
                        report_kind,
                        provider_name,
                        endpoint_id = %plan.endpoint_id,
                        key_id = %plan.key_id,
                        model_name,
                        candidate_index = candidate_index.as_str(),
                        timeout_ms = stream_commit_policy
                            .max_precommit_wait()
                            .unwrap_or(REWRITTEN_STREAM_PREFETCH_TIMEOUT)
                            .as_millis() as u64,
                        "gateway reached bounded stream precommit deadline"
                    );
                    break;
                }
                match tokio::time::timeout(
                    prefetch_timeout,
                    next_stream_frame(&mut buffered_frames, &mut lines),
                )
                .await
                {
                    Ok(result) => result,
                    Err(_) => {
                        if stream_commit_policy.requires_bounded_frame_wait() {
                            let failure = build_stream_transport_failure_report(
                                "first_byte_timeout", "Upstream did not produce a semantic event before the first byte deadline", 504,
                            );
                            return handle_prefetch_stream_failure(
                                state,
                                trace_id,
                                decision,
                                &plan,
                                report_context,
                                request_id,
                                candidate_id,
                                report_kind,
                                headers,
                                prefetched_usage_telemetry.clone(),
                                &provider_prefetched_body,
                                candidate_started_unix_secs,
                                stream_elapsed_ms_since(stream_started_at),
                                failure,
                                retry_scope_out.as_deref_mut(),
                            )
                            .await;
                        }
                        stream_commit_gate.commit();
                        debug!(
                            event_name = "execution_runtime_stream_prefetch_limited",
                            log_type = "debug",
                            trace_id = %trace_id,
                            request_id = %request_id_for_log,
                            candidate_id = ?candidate_id,
                            plan_kind,
                            report_kind,
                            provider_name,
                            endpoint_id = %plan.endpoint_id,
                            key_id = %plan.key_id,
                            model_name,
                            candidate_index = candidate_index.as_str(),
                            timeout_ms = stream_commit_policy
                                .max_precommit_wait()
                                .unwrap_or(REWRITTEN_STREAM_PREFETCH_TIMEOUT)
                                .as_millis() as u64,
                            "gateway stopped bounded stream prefetch before client-visible body"
                        );
                        break;
                    }
                }
            } else {
                next_stream_frame(&mut buffered_frames, &mut lines).await
            };
            let Some(observed_frame) = (match next_frame_result {
                Ok(frame) => frame,
                Err(err) => {
                    let failure = build_stream_failure_report(
                        "execution_runtime_stream_frame_decode_error",
                        format!("failed to decode execution runtime stream frame: {err:?}"),
                        502,
                    );
                    return handle_prefetch_stream_failure(
                        state,
                        trace_id,
                        decision,
                        &plan,
                        report_context,
                        request_id,
                        candidate_id,
                        report_kind,
                        headers,
                        prefetched_usage_telemetry.clone(),
                        &provider_prefetched_body,
                        candidate_started_unix_secs,
                        stream_elapsed_ms_since(stream_started_at),
                        failure,
                        None,
                    )
                    .await;
                }
            }) else {
                if stream_commit_policy.requires_bounded_frame_wait()
                    && stream_commit_gate.is_uncommitted()
                {
                    let error_body_json = anthropic_premature_eof_error_body(
                        "upstream stream ended before the first semantic event",
                    );
                    let error_status_code = anthropic_error_status_code(&error_body_json);
                    return handle_prefetch_provider_private_stream_error(
                        state,
                        trace_id,
                        decision,
                        &plan,
                        report_context,
                        request_id,
                        candidate_id,
                        report_kind,
                        headers,
                        prefetched_usage_telemetry.clone(),
                        &provider_prefetched_body,
                        status_code,
                        error_status_code,
                        error_body_json,
                        retry_scope_out.as_deref_mut(),
                        None,
                    )
                    .await;
                }
                reached_eof = true;
                break;
            };
            let frame_observed_at = observed_frame.observed_at;
            match observed_frame.frame.payload {
                StreamFramePayload::Data { chunk_b64, text } => {
                    if maybe_capture_first_stream_event_telemetry(
                        stream_started_at,
                        frame_observed_at,
                        prefetched_telemetry.as_ref(),
                        &mut prefetched_usage_telemetry,
                    ) {
                        observe_gateway_stage_trace_ms(
                            &mut stage_trace,
                            "stream_first_data",
                            stream_elapsed_ms_at(stream_started_at, frame_observed_at),
                        );
                        state.usage_runtime.record_stream_started(
                            state.usage_lifecycle_data_state().as_ref(),
                            &lifecycle_seed,
                            status_code,
                            prefetched_usage_telemetry.as_ref(),
                        );
                    }
                    let mut chunk =
                        match decode_stream_data_chunk(chunk_b64.as_deref(), text.as_deref()) {
                            Ok(chunk) => chunk,
                            Err(err) => {
                                let failure = build_stream_failure_report(
                                    "execution_runtime_stream_chunk_decode_error",
                                    format!(
                                        "failed to decode execution runtime stream chunk: {err:?}"
                                    ),
                                    502,
                                );
                                return handle_prefetch_stream_failure(
                                    state,
                                    trace_id,
                                    decision,
                                    &plan,
                                    report_context,
                                    request_id,
                                    candidate_id,
                                    report_kind,
                                    headers,
                                    prefetched_usage_telemetry.clone(),
                                    &prefetched_body,
                                    candidate_started_unix_secs,
                                    stream_elapsed_ms_since(stream_started_at),
                                    failure,
                                    None,
                                )
                                .await;
                            }
                        };

                    if chunk.is_empty() {
                        continue;
                    }
                    if stream_commit_policy.is_native_anthropic() {
                        if prefetched_client_visible_stream_completed {
                            continue;
                        }
                        if let Some(terminal_end) = prefetch_client_completion_tracker
                            .observe_anthropic_message_stop_terminal_end(&chunk)
                        {
                            chunk.truncate(terminal_end);
                            prefetched_client_visible_stream_completed = true;
                            prefetched_anthropic_message_stop_observed_at
                                .get_or_insert_with(Instant::now);
                            prefetched_anthropic_post_stop_buffer_over_limit |=
                                activate_post_stop_frame_read_budget(&mut lines);
                        }
                    }

                    provider_prefetched_bytes =
                        provider_prefetched_bytes.saturating_add(chunk.len() as u64);
                    append_budgeted_stream_capture_bytes(
                        &mut provider_prefetched_body,
                        &chunk,
                        max_stream_body_buffer_bytes,
                        &mut provider_prefetched_body_truncated,
                    );
                    append_stream_capture_bytes(
                        &mut prefetched_inspection_body,
                        &chunk,
                        MAX_STREAM_PREFETCH_BYTES,
                        &mut prefetched_inspection_body_truncated,
                    );

                    let semantic_commit_ready =
                        match stream_commit_gate.observe_provider_bytes(&chunk) {
                            StreamPrecommitObservation::Pending => false,
                            StreamPrecommitObservation::Commit => true,
                            StreamPrecommitObservation::UpstreamError {
                                status_code: error_status_code,
                                body_json: error_body_json,
                            } => {
                                let error_status_code = if plan
                                    .provider_api_format
                                    .eq_ignore_ascii_case("claude:messages")
                                {
                                    anthropic_error_status_code(&error_body_json)
                                } else {
                                    error_status_code
                                };
                                return handle_prefetch_provider_private_stream_error(
                                    state,
                                    trace_id,
                                    decision,
                                    &plan,
                                    report_context,
                                    request_id,
                                    candidate_id,
                                    report_kind,
                                    headers,
                                    prefetched_usage_telemetry.clone(),
                                    &provider_prefetched_body,
                                    status_code,
                                    error_status_code,
                                    error_body_json,
                                    retry_scope_out.as_deref_mut(),
                                    retry_fallback_out.as_deref_mut(),
                                )
                                .await;
                            }
                        };

                    if !semantic_commit_ready || private_stream_normalizer.is_some() {
                        if let Some(error_body_json) = extract_provider_private_stream_error_body(
                            report_context.as_ref(),
                            &prefetched_inspection_body,
                        ) {
                            let error_status_code = resolve_provider_stream_error_status_code(
                                plan.provider_api_format.as_str(),
                                status_code,
                                &error_body_json,
                            );
                            return handle_prefetch_provider_private_stream_error(
                                state,
                                trace_id,
                                decision,
                                &plan,
                                report_context,
                                request_id,
                                candidate_id,
                                report_kind,
                                headers,
                                prefetched_usage_telemetry.clone(),
                                &provider_prefetched_body,
                                status_code,
                                error_status_code,
                                error_body_json,
                                retry_scope_out.as_deref_mut(),
                                retry_fallback_out.as_deref_mut(),
                            )
                            .await;
                        }
                    }

                    let inspection = if stream_commit_policy.requires_bounded_frame_wait() {
                        StreamPrefetchInspection::NeedMore
                    } else {
                        inspect_prefetched_stream_body(
                            &upstream_headers,
                            &prefetched_inspection_body,
                        )
                    };
                    match inspection {
                        StreamPrefetchInspection::EmbeddedError(body_json) => {
                            let error_status_code = resolve_provider_stream_error_status_code(
                                plan.provider_api_format.as_str(),
                                status_code,
                                &body_json,
                            );
                            return handle_prefetch_provider_private_stream_error(
                                state,
                                trace_id,
                                decision,
                                &plan,
                                report_context,
                                request_id,
                                candidate_id,
                                report_kind,
                                headers,
                                prefetched_usage_telemetry.clone(),
                                &provider_prefetched_body,
                                status_code,
                                error_status_code,
                                body_json,
                                retry_scope_out.as_deref_mut(),
                                retry_fallback_out.as_deref_mut(),
                            )
                            .await;
                        }
                        StreamPrefetchInspection::NeedMore => {}
                        StreamPrefetchInspection::NonError => {}
                    }

                    if !prefetch_success_patterns.is_empty()
                        && crate::execution::orchestration::attempt_identity_from_report_context(
                            report_context.as_ref(),
                        )
                        .is_some()
                    {
                        if let Some(matchable_body) = success_failover_matchable_body(
                            &upstream_headers,
                            &prefetched_inspection_body,
                        ) {
                            let response_text = String::from_utf8_lossy(matchable_body);
                            if prefetch_success_patterns.iter().any(|pattern| pattern.is_match(&response_text))
                                && crate::execution::orchestration::classify_local_failover(
                                    &prefetch_failover_policy,
                                    crate::execution::orchestration::LocalFailoverInput::new(status_code, Some(&response_text)),
                                ) == crate::execution::orchestration::LocalFailoverClassification::RetrySuccessPattern
                            {
                                record_prefetch_success_failover(state, &plan, report_context.as_ref(), stream_elapsed_ms_since(stream_started_at)).await;
                                if let Some(retry_scope) = retry_scope_out.as_deref_mut() {
                                    *retry_scope = AiAttemptRetryScope::Candidate;
                                }
                                warn!(event_name = "local_stream_candidate_retry_scheduled", log_type = "event", trace_id, request_id, status_code, "gateway retrying after a precommit success pattern match");
                                return Ok(None);
                            }
                        }
                    }

                    if !response_headers_indicate_sse(&upstream_headers)
                        && (200..300).contains(&status_code)
                    {
                        if let Some(body_json) =
                            parse_prefetched_sync_json_body(&prefetched_inspection_body)
                        {
                            match maybe_bridge_standard_sync_json_to_stream(
                                &body_json,
                                plan.provider_api_format.as_str(),
                                plan.client_api_format.as_str(),
                                report_context.as_ref(),
                            ) {
                                Ok(Some(outcome)) => {
                                    if let Some(record) = outcome.response_history_record {
                                        crate::execution::serving::persist_response_history_record(
                                            state, record,
                                        )
                                        .await;
                                    }
                                    headers.remove("content-encoding");
                                    headers.remove("content-length");
                                    headers.insert(
                                        "content-type".to_string(),
                                        "text/event-stream".to_string(),
                                    );
                                    stream_terminal_summary = outcome.terminal_summary;
                                    prefetched_body.extend_from_slice(&outcome.sse_body);
                                    prefetched_chunks.push(Bytes::from(outcome.sse_body));
                                    sync_json_stream_bridge_active = true;
                                    break;
                                }
                                Ok(None) => {}
                                Err(err) => {
                                    let failure = build_stream_failure_report(
                                        "execution_runtime_sync_json_stream_bridge_error",
                                        format!(
                                            "failed to bridge execution runtime sync json to stream: {err:?}"
                                        ),
                                        502,
                                    );
                                    return handle_prefetch_stream_failure(
                                        state,
                                        trace_id,
                                        decision,
                                        &plan,
                                        report_context,
                                        request_id,
                                        candidate_id,
                                        report_kind,
                                        headers,
                                        prefetched_usage_telemetry.clone(),
                                        &provider_prefetched_body,
                                        candidate_started_unix_secs,
                                        stream_elapsed_ms_since(stream_started_at),
                                        failure,
                                        None,
                                    )
                                    .await;
                                }
                            }
                        }
                    }

                    let normalized_chunk = if let Some(normalizer) =
                        private_stream_normalizer.as_mut()
                    {
                        match normalizer.push_chunk(&chunk) {
                            Ok(normalized_chunk) => normalized_chunk,
                            Err(err) => {
                                let failure = build_stream_failure_report(
                                    "execution_runtime_stream_rewrite_error",
                                    format!(
                                        "failed to normalize execution runtime stream chunk: {err:?}"
                                    ),
                                    502,
                                );
                                return handle_prefetch_stream_failure(
                                    state,
                                    trace_id,
                                    decision,
                                    &plan,
                                    report_context,
                                    request_id,
                                    candidate_id,
                                    report_kind,
                                    headers,
                                    prefetched_usage_telemetry.clone(),
                                    &provider_prefetched_body,
                                    candidate_started_unix_secs,
                                    stream_elapsed_ms_since(stream_started_at),
                                    failure,
                                    None,
                                )
                                .await;
                            }
                        }
                    } else {
                        chunk
                    };
                    if let Some(error) = provider_error_inspection
                        .observe(stream_usage_report_context.as_ref(), &normalized_chunk)
                    {
                        prefetched_provider_error.get_or_insert(error);
                    }
                    if let (Some(observer), Some(context)) = (
                        stream_usage_observer.as_mut(),
                        stream_usage_report_context.as_ref(),
                    ) {
                        observe_stream_usage_bytes(
                            observer,
                            context,
                            &mut stream_usage_observer_buffered,
                            &normalized_chunk,
                        );
                    }
                    let rewritten_chunk = if let Some(rewriter) = local_stream_rewriter.as_mut() {
                        match rewriter.push_chunk(&normalized_chunk) {
                            Ok(rewritten_chunk) => rewritten_chunk,
                            Err(err) => {
                                let failure = build_stream_failure_report(
                                    "execution_runtime_stream_rewrite_error",
                                    format!(
                                        "failed to rewrite execution runtime stream chunk: {err:?}"
                                    ),
                                    502,
                                );
                                return handle_prefetch_stream_failure(
                                    state,
                                    trace_id,
                                    decision,
                                    &plan,
                                    report_context,
                                    request_id,
                                    candidate_id,
                                    report_kind,
                                    headers,
                                    prefetched_usage_telemetry.clone(),
                                    &provider_prefetched_body,
                                    candidate_started_unix_secs,
                                    stream_elapsed_ms_since(stream_started_at),
                                    failure,
                                    None,
                                )
                                .await;
                            }
                        }
                    } else {
                        normalized_chunk
                    };
                    if !rewritten_chunk.is_empty() {
                        prefetched_body.extend_from_slice(&rewritten_chunk);
                        prefetched_chunks.push(Bytes::from(rewritten_chunk));
                    }

                    if semantic_commit_ready
                        || (matches!(inspection, StreamPrefetchInspection::NonError)
                            && (prefetch_success_patterns.is_empty()
                                || response_headers_indicate_sse(&upstream_headers)
                                || parse_prefetched_sync_json_body(&prefetched_inspection_body)
                                    .is_some())
                            && (!prefetch_for_cyber_failover
                                || prefetched_openai_responses_body_has_output_boundary(
                                    &prefetched_inspection_body,
                                )))
                    {
                        break;
                    }
                }
                StreamFramePayload::Telemetry {
                    telemetry: frame_telemetry,
                } => {
                    prefetched_telemetry = Some(frame_telemetry);
                }
                StreamFramePayload::Eof { summary } => {
                    if stream_commit_policy.requires_bounded_frame_wait()
                        && stream_commit_gate.is_uncommitted()
                    {
                        let error_body_json = anthropic_premature_eof_error_body(
                            "upstream stream ended before the first semantic event",
                        );
                        let error_status_code = anthropic_error_status_code(&error_body_json);
                        return handle_prefetch_provider_private_stream_error(
                            state,
                            trace_id,
                            decision,
                            &plan,
                            report_context,
                            request_id,
                            candidate_id,
                            report_kind,
                            headers,
                            prefetched_usage_telemetry.clone(),
                            &provider_prefetched_body,
                            status_code,
                            error_status_code,
                            error_body_json,
                            retry_scope_out.as_deref_mut(),
                            None,
                        )
                        .await;
                    }
                    if summary.is_some() {
                        stream_terminal_summary = summary;
                    }
                    reached_eof = true;
                    break;
                }
                StreamFramePayload::Error { error } => {
                    warn!(
                        event_name = "stream_execution_prefetch_error_frame",
                        log_type = "ops",
                        trace_id = %trace_id,
                        request_id,
                        candidate_id = ?candidate_id,
                        error_kind = ?error.kind,
                        error_phase = ?error.phase,
                        upstream_status = ?error.upstream_status,
                        "execution runtime stream emitted error frame during prefetch"
                    );
                    return handle_prefetch_stream_failure(
                        state,
                        trace_id,
                        decision,
                        &plan,
                        report_context,
                        request_id,
                        candidate_id,
                        report_kind,
                        headers,
                        prefetched_usage_telemetry.clone(),
                        &provider_prefetched_body,
                        candidate_started_unix_secs,
                        stream_elapsed_ms_since(stream_started_at),
                        build_stream_failure_from_execution_error(&error),
                        retry_scope_out.as_deref_mut(),
                    )
                    .await;
                }
                StreamFramePayload::Headers { .. } => {}
            }
        }
    }
    if stream_commit_gate.is_uncommitted() {
        stream_commit_gate.commit();
    }
    if let Some(record) = local_stream_rewriter
        .as_mut()
        .and_then(|rewriter| rewriter.take_response_history_record())
    {
        crate::execution::serving::persist_response_history_record(state, record).await;
    }
    // Keep partial records and conversion state; replaying the bounded
    // inspection/capture prefix loses any bytes consumed beyond that prefix.
    let mut private_stream_normalizer = private_stream_normalizer.map(|parser| parser.into_owned());
    let mut local_stream_rewriter = local_stream_rewriter.map(|parser| parser.into_owned());
    if sync_json_stream_bridge_active {
        private_stream_normalizer = None;
        local_stream_rewriter = None;
        stream_usage_observer = None;
    }

    let initial_usage_telemetry = prefetched_usage_telemetry.clone().or_else(|| {
        prefetched_telemetry
            .as_ref()
            .map(|telemetry| usage_refresh_telemetry(telemetry, None))
    });
    state.usage_runtime.record_stream_started(
        state.usage_lifecycle_data_state().as_ref(),
        &lifecycle_seed,
        status_code,
        initial_usage_telemetry.as_ref(),
    );
    if let Some(snapshot) = request_candidate_status_snapshot {
        let latency_ms = prefetched_telemetry
            .as_ref()
            .and_then(|telemetry| telemetry.elapsed_ms);
        record_local_request_candidate_status_snapshot(
            state,
            &snapshot,
            SchedulerRequestCandidateStatusUpdate {
                status: RequestCandidateStatus::Streaming,
                status_code: Some(status_code),
                error_type: None,
                error_message: None,
                latency_ms,
                started_at_unix_ms: Some(candidate_started_unix_secs),
                finished_at_unix_ms: None,
            },
        )
        .await;
    }

    apply_endpoint_response_header_rules(state, &plan, &mut headers, None).await?;

    let request_id = request_id.to_string();
    let candidate_id = candidate_id.map(ToOwned::to_owned);
    let (tx, mut rx) = mpsc::channel::<Result<Bytes, IoError>>(16);
    let state_for_report = state.clone();
    let trace_id_owned = trace_id.to_string();
    let headers_for_report = headers.clone();
    let report_kind_owned = report_kind;
    let report_context_owned = report_context;
    let lifecycle_seed_for_report = lifecycle_seed;
    let provider_prefetched_body_for_report = provider_prefetched_body;
    let prefetched_body_for_report = prefetched_body;
    let prefetched_chunks_for_body = prefetched_chunks;
    let sync_json_stream_bridge_active_for_report = sync_json_stream_bridge_active;
    let initial_telemetry = prefetched_telemetry;
    let initial_reached_eof = reached_eof;
    let direct_stream_finalize_kind_owned = direct_stream_finalize_kind;
    let candidate_started_unix_secs_for_report = candidate_started_unix_secs;
    let request_id_for_report = request_id.clone();
    let request_id_for_report_log = short_request_id(&request_id);
    let candidate_id_for_report = candidate_id.clone();
    let candidate_index_for_report = candidate_index.clone();
    let is_openai_image_stream_for_report = plan_kind == OPENAI_IMAGE_STREAM_PLAN_KIND;
    let response_headers_are_sse = response_headers_indicate_sse(&headers);
    let emit_proxy_generated_sse_control_blocks =
        response_headers_are_sse && client_format_allows_proxy_generated_sse_control_blocks(&plan);
    let native_anthropic_stream_for_report = stream_commit_policy.is_native_anthropic();
    let plan_for_report = plan;
    let emit_passthrough_sse_terminal_error = (skip_direct_finalize_prefetch
        || stream_commit_policy.requires_bounded_frame_wait()
        || normalized_declared_stream_headers)
        && (response_headers_indicate_sse(&upstream_headers) || normalized_declared_stream_headers)
        && !is_openai_image_stream_for_report;
    let plan_kind_for_report = plan_kind.to_string();
    let stream_started_at_for_report = stream_started_at;
    observe_gateway_stage_trace_ms(
        &mut stage_trace,
        "stream_response_ready",
        stream_elapsed_ms_since(stream_started_at),
    );
    let stage_trace_for_report = stage_trace;
    let request_diagnostics_for_report = current_request_diagnostics();
    let provider_pool_in_flight_guard_for_report = in_flight_guard;
    let usage_producer = state_for_report.usage_runtime.track_producer();
    tokio::spawn(async move {
        let _usage_producer = usage_producer;
        let mut stage_trace_for_report = stage_trace_for_report;
        let _stream_total_guard =
            StageElapsedGuard::from_started_at("stream_total", stream_started_at_for_report);
        let _provider_pool_in_flight_guard = provider_pool_in_flight_guard_for_report;
        let mut provider_buffered_body = provider_prefetched_body_for_report;
        let mut buffered_body = StreamBodyCapture::default();
        let mut provider_body_truncated = provider_prefetched_body_truncated;
        let mut client_body_truncated = false;
        append_budgeted_stream_capture_bytes(
            &mut buffered_body,
            &prefetched_body_for_report,
            max_stream_body_buffer_bytes,
            &mut client_body_truncated,
        );
        let mut client_stream_completion_tracker = ClientVisibleStreamCompletionTracker::default();
        let mut client_visible_stream_completed = if native_anthropic_stream_for_report {
            client_stream_completion_tracker
                .observe_anthropic_message_stop(&prefetched_body_for_report)
        } else {
            client_stream_completion_tracker.observe_chunk(&prefetched_body_for_report)
        };
        let mut anthropic_post_stop_drain_started_at = (native_anthropic_stream_for_report
            && client_visible_stream_completed)
            .then(|| prefetched_anthropic_message_stop_observed_at.unwrap_or_else(Instant::now));
        let mut anthropic_post_stop_buffer_over_limit =
            prefetched_anthropic_post_stop_buffer_over_limit;
        if anthropic_post_stop_drain_started_at.is_some()
            && prefetched_anthropic_message_stop_observed_at.is_none()
        {
            anthropic_post_stop_buffer_over_limit |=
                activate_post_stop_frame_read_budget(&mut lines);
        }
        let mut anthropic_post_stop_drain_frames = 0usize;
        let mut anthropic_post_stop_drain_bytes = 0usize;
        let mut usage_stream_telemetry: Option<ExecutionTelemetry> = initial_usage_telemetry;
        let mut telemetry: Option<ExecutionTelemetry> = initial_telemetry;
        let reached_eof = initial_reached_eof;
        let mut downstream_dropped = false;
        let mut terminal_failure: Option<StreamFailureReport> = None;
        let mut provider_error_forwarded_to_client = false;
        let initial_elapsed_ms = stream_started_at_for_report
            .elapsed()
            .as_millis()
            .min(u128::from(u64::MAX)) as u64;
        let last_upstream_frame_elapsed_ms = Arc::new(AtomicU64::new(initial_elapsed_ms));
        let last_client_chunk_elapsed_ms =
            Arc::new(AtomicU64::new(if prefetched_body_for_report.is_empty() {
                0
            } else {
                initial_elapsed_ms
            }));
        let provider_stream_bytes = Arc::new(AtomicU64::new(provider_prefetched_bytes));
        let client_stream_bytes = Arc::new(AtomicU64::new(
            u64::try_from(prefetched_body_for_report.len()).unwrap_or(u64::MAX),
        ));
        let idle_monitor_done = Arc::new(AtomicBool::new(false));
        let idle_monitor_handle = {
            let done = Arc::clone(&idle_monitor_done);
            let last_upstream = Arc::clone(&last_upstream_frame_elapsed_ms);
            let last_client = Arc::clone(&last_client_chunk_elapsed_ms);
            let provider_bytes = Arc::clone(&provider_stream_bytes);
            let client_bytes = Arc::clone(&client_stream_bytes);
            let trace_id_for_idle = trace_id_owned.clone();
            let request_id_for_idle = request_id_for_report_log.clone();
            let candidate_id_for_idle = candidate_id_for_report.clone();
            let candidate_index_for_idle = candidate_index_for_report.clone();
            let plan_kind_for_idle = plan_kind_for_report.clone();
            let provider_name_for_idle = plan_for_report
                .provider_name
                .clone()
                .unwrap_or_else(|| "-".to_string());
            let endpoint_id_for_idle = plan_for_report.endpoint_id.clone();
            let key_id_for_idle = plan_for_report.key_id.clone();
            let model_name_for_idle = plan_for_report
                .model_name
                .clone()
                .unwrap_or_else(|| "-".to_string());
            let has_local_stream_rewriter_for_idle = local_stream_rewriter.is_some();
            tokio::spawn(async move {
                let mut interval = tokio::time::interval(STREAM_IDLE_LOG_INTERVAL);
                interval.set_missed_tick_behavior(MissedTickBehavior::Delay);
                interval.tick().await;
                loop {
                    interval.tick().await;
                    if done.load(Ordering::Relaxed) {
                        break;
                    }
                    let elapsed_ms = stream_started_at_for_report
                        .elapsed()
                        .as_millis()
                        .min(u128::from(u64::MAX)) as u64;
                    let last_upstream_frame_elapsed_ms = last_upstream.load(Ordering::Relaxed);
                    let last_client_chunk_elapsed_ms = last_client.load(Ordering::Relaxed);
                    let upstream_idle_ms =
                        elapsed_ms.saturating_sub(last_upstream_frame_elapsed_ms);
                    let client_idle_ms = if last_client_chunk_elapsed_ms == 0 {
                        elapsed_ms
                    } else {
                        elapsed_ms.saturating_sub(last_client_chunk_elapsed_ms)
                    };
                    if upstream_idle_ms >= STREAM_IDLE_LOG_INTERVAL_MS {
                        warn!(
                            event_name = "stream_execution_upstream_idle",
                            log_type = "ops",
                            trace_id = %trace_id_for_idle,
                            request_id = %request_id_for_idle,
                            candidate_id = ?candidate_id_for_idle.as_deref(),
                            candidate_index = candidate_index_for_idle.as_str(),
                            plan_kind = plan_kind_for_idle.as_str(),
                            provider_name = provider_name_for_idle.as_str(),
                            endpoint_id = %endpoint_id_for_idle,
                            key_id = %key_id_for_idle,
                            model_name = model_name_for_idle.as_str(),
                            elapsed_ms,
                            provider_bytes = provider_bytes.load(Ordering::Relaxed),
                            client_bytes = client_bytes.load(Ordering::Relaxed),
                            last_upstream_frame_elapsed_ms,
                            last_client_chunk_elapsed_ms,
                            "gateway stream has not received an upstream frame within the idle window"
                        );
                    } else if client_idle_ms >= STREAM_IDLE_LOG_INTERVAL_MS
                        && last_upstream_frame_elapsed_ms >= last_client_chunk_elapsed_ms
                    {
                        warn!(
                            event_name = "stream_execution_client_visible_idle",
                            log_type = "ops",
                            trace_id = %trace_id_for_idle,
                            request_id = %request_id_for_idle,
                            candidate_id = ?candidate_id_for_idle.as_deref(),
                            candidate_index = candidate_index_for_idle.as_str(),
                            plan_kind = plan_kind_for_idle.as_str(),
                            provider_name = provider_name_for_idle.as_str(),
                            endpoint_id = %endpoint_id_for_idle,
                            key_id = %key_id_for_idle,
                            model_name = model_name_for_idle.as_str(),
                            elapsed_ms,
                            provider_bytes = provider_bytes.load(Ordering::Relaxed),
                            client_bytes = client_bytes.load(Ordering::Relaxed),
                            last_upstream_frame_elapsed_ms,
                            last_client_chunk_elapsed_ms,
                            local_stream_rewriter = has_local_stream_rewriter_for_idle,
                            "gateway stream received upstream frames but has no recent client-visible chunk"
                        );
                    }
                }
            })
        };
        if let Some(error_body_json) = prefetched_provider_error {
            provider_error_forwarded_to_client = !prefetched_body_for_report.is_empty();
            let error_status_code = resolve_provider_stream_error_status_code(
                plan_for_report.provider_api_format.as_str(),
                status_code,
                &error_body_json,
            );
            terminal_failure = Some(build_stream_failure_from_provider_error_body(
                error_status_code,
                &error_body_json,
            ));
        }
        // Parser state is already current and capture owns its budgeted bytes.
        // This output prefix is needed only to initialize client-side trackers.
        drop(prefetched_body_for_report);

        if terminal_failure.is_none() && !reached_eof {
            loop {
                let draining_after_anthropic_stop = anthropic_post_stop_drain_started_at.is_some();
                let next_frame_result = if let Some(drain_started_at) =
                    anthropic_post_stop_drain_started_at
                {
                    if anthropic_post_stop_drain_frames >= ANTHROPIC_POST_STOP_DRAIN_MAX_FRAMES
                        || anthropic_post_stop_drain_bytes >= ANTHROPIC_POST_STOP_DRAIN_MAX_BYTES
                        || anthropic_post_stop_buffer_over_limit
                    {
                        break;
                    }
                    let remaining = ANTHROPIC_POST_STOP_DRAIN_MAX_WAIT
                        .saturating_sub(drain_started_at.elapsed());
                    if remaining.is_zero() {
                        break;
                    }
                    match tokio::time::timeout(
                        remaining,
                        next_stream_frame(&mut buffered_frames, &mut lines),
                    )
                    .await
                    {
                        Ok(result) => result,
                        Err(_) => break,
                    }
                } else {
                    tokio::select! {
                        biased;
                        _ = tx.closed(), if !downstream_dropped => {
                            downstream_dropped = true;
                            break;
                        }
                        result = next_stream_frame(&mut buffered_frames, &mut lines) => result,
                    }
                };
                let next_frame = match next_frame_result {
                    Ok(frame) => frame,
                    Err(err) => {
                        if native_anthropic_stream_for_report && client_visible_stream_completed {
                            debug!(
                                event_name = "stream_execution_frame_decode_ignored_after_anthropic_stop",
                                log_type = "debug",
                                trace_id = %trace_id_owned,
                                request_id = %request_id_for_report_log,
                                candidate_id = ?candidate_id_for_report.as_deref(),
                                error_category = "stream_frame_decode_failed",
                                "gateway ignored execution runtime teardown error after Anthropic message_stop"
                            );
                            break;
                        }
                        warn!(
                            event_name = "stream_execution_frame_decode_failed",
                            log_type = "ops",
                            trace_id = %trace_id_owned,
                            request_id = %request_id_for_report_log,
                            candidate_id = ?candidate_id_for_report.as_deref(),
                            error_category = "stream_frame_decode_failed",
                            "gateway failed to decode execution runtime stream frame"
                        );
                        terminal_failure = Some(build_stream_failure_report(
                            "execution_runtime_stream_frame_decode_error",
                            format!("failed to decode execution runtime stream frame: {err:?}"),
                            502,
                        ));
                        break;
                    }
                };
                let Some(observed_frame) = next_frame else {
                    if tx.is_closed() {
                        downstream_dropped = true;
                    } else if native_anthropic_stream_for_report && !client_visible_stream_completed
                    {
                        terminal_failure = Some(build_anthropic_premature_eof_failure(
                            "upstream Anthropic stream ended before message_stop",
                        ));
                    }
                    break;
                };
                if draining_after_anthropic_stop {
                    anthropic_post_stop_drain_frames =
                        anthropic_post_stop_drain_frames.saturating_add(1);
                    let frame_bytes = serialized_stream_frame_len(&observed_frame.frame);
                    if frame_bytes
                        > ANTHROPIC_POST_STOP_DRAIN_MAX_BYTES
                            .saturating_sub(anthropic_post_stop_drain_bytes)
                    {
                        break;
                    }
                    anthropic_post_stop_drain_bytes =
                        anthropic_post_stop_drain_bytes.saturating_add(frame_bytes);
                }
                let frame_observed_at = observed_frame.observed_at;
                let frame_elapsed_ms =
                    stream_elapsed_ms_at(stream_started_at_for_report, frame_observed_at);
                last_upstream_frame_elapsed_ms.store(frame_elapsed_ms, Ordering::Relaxed);
                match observed_frame.frame.payload {
                    StreamFramePayload::Data { chunk_b64, text } => {
                        if native_anthropic_stream_for_report && client_visible_stream_completed {
                            continue;
                        }
                        let first_data_before = usage_stream_telemetry
                            .as_ref()
                            .and_then(|telemetry| telemetry.ttfb_ms)
                            .is_some();
                        if maybe_capture_first_stream_event_telemetry(
                            stream_started_at_for_report,
                            frame_observed_at,
                            telemetry.as_ref(),
                            &mut usage_stream_telemetry,
                        ) {
                            state_for_report.usage_runtime.record_stream_started(
                                state_for_report.usage_lifecycle_data_state().as_ref(),
                                &lifecycle_seed_for_report,
                                status_code,
                                usage_stream_telemetry.as_ref(),
                            );
                        }
                        let first_data_after = usage_stream_telemetry
                            .as_ref()
                            .and_then(|telemetry| telemetry.ttfb_ms)
                            .is_some();
                        if !first_data_before && first_data_after {
                            observe_gateway_stage_trace_ms(
                                &mut stage_trace_for_report,
                                "stream_first_data",
                                stream_elapsed_ms_at(
                                    stream_started_at_for_report,
                                    frame_observed_at,
                                ),
                            );
                        }
                        if sync_json_stream_bridge_active_for_report {
                            continue;
                        }
                        let mut chunk =
                            match decode_stream_data_chunk(chunk_b64.as_deref(), text.as_deref()) {
                                Ok(chunk) => chunk,
                                Err(err) => {
                                    warn!(
                                        event_name = "stream_execution_chunk_decode_failed",
                                        log_type = "ops",
                                        trace_id = %trace_id_owned,
                                        request_id = %request_id_for_report_log,
                                        candidate_id = ?candidate_id_for_report.as_deref(),
                                        error_category = "stream_chunk_decode_failed",
                                        "gateway failed to decode execution runtime chunk"
                                    );
                                    terminal_failure = Some(build_stream_failure_report(
                                        "execution_runtime_stream_chunk_decode_error",
                                        format!(
                                        "failed to decode execution runtime stream chunk: {err:?}"
                                    ),
                                        502,
                                    ));
                                    break;
                                }
                            };

                        if chunk.is_empty() {
                            continue;
                        }
                        if native_anthropic_stream_for_report {
                            if let Some(terminal_end) = client_stream_completion_tracker
                                .observe_anthropic_message_stop_terminal_end(&chunk)
                            {
                                chunk.truncate(terminal_end);
                                client_visible_stream_completed = true;
                                if anthropic_post_stop_drain_started_at.is_none() {
                                    anthropic_post_stop_drain_started_at = Some(Instant::now());
                                    anthropic_post_stop_buffer_over_limit |=
                                        activate_post_stop_frame_read_budget(&mut lines);
                                }
                            }
                        }

                        provider_stream_bytes.fetch_add(
                            u64::try_from(chunk.len()).unwrap_or(u64::MAX),
                            Ordering::Relaxed,
                        );
                        append_budgeted_stream_capture_bytes(
                            &mut provider_buffered_body,
                            &chunk,
                            max_stream_body_buffer_bytes,
                            &mut provider_body_truncated,
                        );
                        let normalized_chunk = if let Some(normalizer) =
                            private_stream_normalizer.as_mut()
                        {
                            match normalizer.push_chunk(&chunk) {
                                Ok(normalized_chunk) => normalized_chunk,
                                Err(err) => {
                                    warn!(
                                        event_name = "stream_execution_chunk_normalize_failed",
                                        log_type = "ops",
                                        trace_id = %trace_id_owned,
                                        request_id = %request_id_for_report_log,
                                        candidate_id = ?candidate_id_for_report.as_deref(),
                                        error_category = "stream_chunk_normalize_failed",
                                        "gateway failed to normalize execution runtime stream chunk"
                                    );
                                    terminal_failure = Some(build_stream_failure_report(
                                            "execution_runtime_stream_rewrite_error",
                                            format!("failed to normalize execution runtime stream chunk: {err:?}"),
                                            502,
                                        ));
                                    break;
                                }
                            }
                        } else {
                            chunk
                        };
                        let provider_private_error_body_json = provider_error_inspection
                            .observe(stream_usage_report_context.as_ref(), &normalized_chunk);
                        if let (Some(observer), Some(report_context)) = (
                            stream_usage_observer.as_mut(),
                            stream_usage_report_context.as_ref(),
                        ) {
                            observe_stream_usage_bytes(
                                observer,
                                report_context,
                                &mut stream_usage_observer_buffered,
                                &normalized_chunk,
                            );
                        }
                        let rewritten_chunk = if let Some(rewriter) = local_stream_rewriter.as_mut()
                        {
                            match rewriter.push_chunk(&normalized_chunk) {
                                Ok(rewritten_chunk) => rewritten_chunk,
                                Err(err) => {
                                    warn!(
                                        event_name = "stream_execution_chunk_rewrite_failed",
                                        log_type = "ops",
                                        trace_id = %trace_id_owned,
                                        request_id = %request_id_for_report_log,
                                        candidate_id = ?candidate_id_for_report.as_deref(),
                                        error_category = "stream_chunk_rewrite_failed",
                                        "gateway failed to rewrite execution runtime stream chunk"
                                    );
                                    terminal_failure = Some(build_stream_failure_report(
                                        "execution_runtime_stream_rewrite_error",
                                        format!("failed to rewrite execution runtime stream chunk: {err:?}"),
                                        502,
                                    ));
                                    break;
                                }
                            }
                        } else {
                            normalized_chunk
                        };

                        if provider_private_error_body_json.is_none() {
                            if let Some(record) = local_stream_rewriter
                                .as_mut()
                                .and_then(|rewriter| rewriter.take_response_history_record())
                            {
                                crate::execution::serving::persist_response_history_record(
                                    &state_for_report,
                                    record,
                                )
                                .await;
                            }
                        }

                        if rewritten_chunk.is_empty() {
                            if let Some(error_body_json) = provider_private_error_body_json {
                                let error_status_code = resolve_provider_stream_error_status_code(
                                    plan_for_report.provider_api_format.as_str(),
                                    status_code,
                                    &error_body_json,
                                );
                                terminal_failure =
                                    Some(build_stream_failure_from_provider_error_body(
                                        error_status_code,
                                        &error_body_json,
                                    ));
                                break;
                            }
                            continue;
                        }

                        append_budgeted_stream_capture_bytes(
                            &mut buffered_body,
                            &rewritten_chunk,
                            max_stream_body_buffer_bytes,
                            &mut client_body_truncated,
                        );
                        let rewritten_chunk_len =
                            u64::try_from(rewritten_chunk.len()).unwrap_or(u64::MAX);
                        if downstream_dropped {
                            continue;
                        }
                        let rewritten_chunk = Bytes::from(rewritten_chunk);
                        if tx.send(Ok(rewritten_chunk.clone())).await.is_err() {
                            debug!(
                                event_name = "stream_execution_downstream_disconnected",
                                log_type = "ops",
                                trace_id = %trace_id_owned,
                                request_id = %request_id_for_report_log,
                                candidate_id = ?candidate_id_for_report.as_deref(),
                                "gateway stream downstream dropped; cancelling execution runtime stream"
                            );
                            downstream_dropped = true;
                            break;
                        } else {
                            if !native_anthropic_stream_for_report {
                                client_visible_stream_completed |= client_stream_completion_tracker
                                    .observe_chunk(rewritten_chunk.as_ref());
                            }
                            client_stream_bytes.fetch_add(rewritten_chunk_len, Ordering::Relaxed);
                            last_client_chunk_elapsed_ms.store(
                                stream_started_at_for_report
                                    .elapsed()
                                    .as_millis()
                                    .min(u128::from(u64::MAX))
                                    as u64,
                                Ordering::Relaxed,
                            );
                            provider_error_forwarded_to_client =
                                provider_private_error_body_json.is_some();
                        }
                        if let Some(error_body_json) = provider_private_error_body_json {
                            let error_status_code = resolve_provider_stream_error_status_code(
                                plan_for_report.provider_api_format.as_str(),
                                status_code,
                                &error_body_json,
                            );
                            terminal_failure = Some(build_stream_failure_from_provider_error_body(
                                error_status_code,
                                &error_body_json,
                            ));
                            break;
                        }
                    }
                    StreamFramePayload::Telemetry {
                        telemetry: frame_telemetry,
                    } => {
                        let usage_frame_telemetry = usage_refresh_telemetry(
                            &frame_telemetry,
                            usage_stream_telemetry.as_ref(),
                        );
                        let should_refresh_stream_usage = should_refresh_stream_usage_telemetry(
                            usage_stream_telemetry.as_ref(),
                            &usage_frame_telemetry,
                        );
                        if should_refresh_stream_usage {
                            // The first Data frame records the live streaming transition. Later
                            // telemetry frames only refine the terminal accumulator; persisting
                            // every elapsed-time update would create one usage task per frame.
                            usage_stream_telemetry = Some(usage_frame_telemetry);
                        }
                        telemetry = Some(frame_telemetry);
                    }
                    StreamFramePayload::Eof { summary } => {
                        stream_terminal_summary =
                            merge_stream_terminal_summary(stream_terminal_summary.take(), summary);
                        if native_anthropic_stream_for_report && !client_visible_stream_completed {
                            terminal_failure = Some(build_anthropic_premature_eof_failure(
                                "upstream Anthropic stream ended before message_stop",
                            ));
                        }
                        break;
                    }
                    StreamFramePayload::Error { error } => {
                        if native_anthropic_stream_for_report && client_visible_stream_completed {
                            debug!(
                                event_name = "stream_execution_error_frame_ignored_after_anthropic_stop",
                                log_type = "debug",
                                trace_id = %trace_id_owned,
                                request_id = %request_id_for_report_log,
                                candidate_id = ?candidate_id_for_report.as_deref(),
                                error_kind = ?error.kind,
                                error_phase = ?error.phase,
                                upstream_status = ?error.upstream_status,
                                "gateway ignored execution runtime error frame after Anthropic message_stop"
                            );
                            continue;
                        }
                        warn!(
                            event_name = "stream_execution_error_frame",
                            log_type = "ops",
                            trace_id = %trace_id_owned,
                            request_id = %request_id_for_report_log,
                            candidate_id = ?candidate_id_for_report.as_deref(),
                            error_kind = ?error.kind,
                            error_phase = ?error.phase,
                            upstream_status = ?error.upstream_status,
                            "execution runtime stream emitted error frame"
                        );
                        terminal_failure = Some(build_stream_failure_from_execution_error(&error));
                        break;
                    }
                    StreamFramePayload::Headers { .. } => {}
                }
            }
        }
        drop(lines);
        drop(buffered_frames);
        drop(_provider_pool_in_flight_guard);

        if downstream_dropped {
            debug!(
                event_name = "execution_runtime_stream_client_flush_skipped",
                log_type = "debug",
                debug_context = "redacted",
                stream_status = "downstream_disconnected",
                trace_id = %trace_id_owned,
                "gateway skipped client stream flush after downstream disconnect"
            );
        }
        // Buffered stream state is partial after a terminal failure; normal
        // finish paths may synthesize successful terminal events.
        let should_finish_stream_rewriters = terminal_failure.is_none();
        if let Some(normalizer) = private_stream_normalizer
            .as_mut()
            .filter(|_| should_finish_stream_rewriters)
        {
            match normalizer.finish() {
                Ok(normalized_chunk) if !normalized_chunk.is_empty() => {
                    let provider_private_error_body_json = provider_error_inspection
                        .observe(stream_usage_report_context.as_ref(), &normalized_chunk);
                    if let (Some(observer), Some(report_context)) = (
                        stream_usage_observer.as_mut(),
                        stream_usage_report_context.as_ref(),
                    ) {
                        observe_stream_usage_bytes(
                            observer,
                            report_context,
                            &mut stream_usage_observer_buffered,
                            &normalized_chunk,
                        );
                    }
                    if !downstream_dropped {
                        let rewritten_chunk = if let Some(rewriter) = local_stream_rewriter.as_mut()
                        {
                            match rewriter.push_chunk(&normalized_chunk) {
                                Ok(rewritten_chunk) => rewritten_chunk,
                                Err(err) => {
                                    warn!(
                                        event_name = "stream_execution_normalized_flush_rewrite_failed",
                                        log_type = "ops",
                                        trace_id = %trace_id_owned,
                                        request_id = %request_id_for_report_log,
                                        candidate_id = ?candidate_id_for_report.as_deref(),
                                        error_category = "stream_flush_rewrite_failed",
                                        "gateway failed to rewrite normalized private stream chunk during flush"
                                    );
                                    let failure = build_stream_failure_report(
                                        "execution_runtime_stream_rewrite_flush_error",
                                        format!("failed to rewrite normalized private stream chunk during flush: {err:?}"),
                                        502,
                                    );
                                    terminal_failure.get_or_insert(failure);
                                    Vec::new()
                                }
                            }
                        } else {
                            normalized_chunk
                        };
                        if provider_private_error_body_json.is_none() {
                            if let Some(record) = local_stream_rewriter
                                .as_mut()
                                .and_then(|rewriter| rewriter.take_response_history_record())
                            {
                                crate::execution::serving::persist_response_history_record(
                                    &state_for_report,
                                    record,
                                )
                                .await;
                            }
                        }
                        if !rewritten_chunk.is_empty() {
                            append_budgeted_stream_capture_bytes(
                                &mut buffered_body,
                                &rewritten_chunk,
                                max_stream_body_buffer_bytes,
                                &mut client_body_truncated,
                            );
                            let rewritten_chunk_len =
                                u64::try_from(rewritten_chunk.len()).unwrap_or(u64::MAX);
                            let rewritten_chunk = Bytes::from(rewritten_chunk);
                            if tx.send(Ok(rewritten_chunk.clone())).await.is_err() {
                                warn!(
                                    event_name = "stream_execution_downstream_flush_disconnected",
                                    log_type = "ops",
                                    trace_id = %trace_id_owned,
                                    request_id = %request_id_for_report_log,
                                candidate_id = ?candidate_id_for_report.as_deref(),
                                "gateway stream downstream dropped while flushing private stream normalization"
                                );
                                downstream_dropped = true;
                            } else {
                                client_visible_stream_completed |= client_stream_completion_tracker
                                    .observe_chunk(rewritten_chunk.as_ref());
                                client_stream_bytes
                                    .fetch_add(rewritten_chunk_len, Ordering::Relaxed);
                                last_client_chunk_elapsed_ms.store(
                                    stream_started_at_for_report
                                        .elapsed()
                                        .as_millis()
                                        .min(u128::from(u64::MAX))
                                        as u64,
                                    Ordering::Relaxed,
                                );
                            }
                        }
                        if let Some(error_body_json) = provider_private_error_body_json {
                            let error_status_code = resolve_provider_stream_error_status_code(
                                plan_for_report.provider_api_format.as_str(),
                                status_code,
                                &error_body_json,
                            );
                            terminal_failure.get_or_insert_with(|| {
                                build_stream_failure_from_provider_error_body(
                                    error_status_code,
                                    &error_body_json,
                                )
                            });
                        }
                    }
                }
                Ok(_) => {}
                Err(err) => {
                    warn!(
                        event_name = "stream_execution_normalization_flush_failed",
                        log_type = "ops",
                        trace_id = %trace_id_owned,
                        request_id = %request_id_for_report_log,
                        candidate_id = ?candidate_id_for_report.as_deref(),
                        error_category = "stream_normalization_flush_failed",
                        "gateway failed to flush private stream normalization"
                    );
                    terminal_failure.get_or_insert_with(|| {
                        build_stream_failure_report(
                            "execution_runtime_stream_rewrite_flush_error",
                            format!("failed to flush private stream normalization: {err:?}"),
                            502,
                        )
                    });
                }
            }
        }
        if !downstream_dropped && terminal_failure.is_none() {
            if let Some(rewriter) = local_stream_rewriter.as_mut() {
                let finish_result = rewriter.finish();
                if let Some(record) = rewriter.take_response_history_record() {
                    crate::execution::serving::persist_response_history_record(
                        &state_for_report,
                        record,
                    )
                    .await;
                }
                match finish_result {
                    Ok(flushed_chunk) if !flushed_chunk.is_empty() => {
                        append_budgeted_stream_capture_bytes(
                            &mut buffered_body,
                            &flushed_chunk,
                            max_stream_body_buffer_bytes,
                            &mut client_body_truncated,
                        );
                        let flushed_chunk_len =
                            u64::try_from(flushed_chunk.len()).unwrap_or(u64::MAX);
                        let flushed_chunk = Bytes::from(flushed_chunk);
                        if tx.send(Ok(flushed_chunk.clone())).await.is_err() {
                            warn!(
                                event_name = "stream_execution_downstream_rewrite_flush_disconnected",
                                log_type = "ops",
                                trace_id = %trace_id_owned,
                                request_id = %request_id_for_report_log,
                            candidate_id = ?candidate_id_for_report.as_deref(),
                            "gateway stream downstream dropped while flushing local stream rewrite"
                            );
                            downstream_dropped = true;
                        } else {
                            client_visible_stream_completed |= client_stream_completion_tracker
                                .observe_chunk(flushed_chunk.as_ref());
                            client_stream_bytes.fetch_add(flushed_chunk_len, Ordering::Relaxed);
                            last_client_chunk_elapsed_ms.store(
                                stream_started_at_for_report
                                    .elapsed()
                                    .as_millis()
                                    .min(u128::from(u64::MAX))
                                    as u64,
                                Ordering::Relaxed,
                            );
                        }
                    }
                    Ok(_) => {}
                    Err(err) => {
                        warn!(
                            event_name = "stream_execution_rewrite_flush_failed",
                            log_type = "ops",
                            trace_id = %trace_id_owned,
                            request_id = %request_id_for_report_log,
                            candidate_id = ?candidate_id_for_report.as_deref(),
                            error_category = "stream_rewrite_flush_failed",
                            "gateway failed to flush local stream rewrite"
                        );
                        terminal_failure.get_or_insert_with(|| {
                            build_stream_failure_report(
                                "execution_runtime_stream_rewrite_flush_error",
                                format!("failed to flush local stream rewrite: {err:?}"),
                                502,
                            )
                        });
                    }
                }
            }
        }

        if terminal_failure.is_none() {
            if let Some(record) = local_stream_rewriter
                .as_mut()
                .and_then(|rewriter| rewriter.take_response_history_record())
            {
                crate::execution::serving::persist_response_history_record(
                    &state_for_report,
                    record,
                )
                .await;
            }
        }

        if !downstream_dropped {
            if let Some(failure) = terminal_failure.as_ref() {
                let terminal_event = if is_openai_image_stream_for_report {
                    Some(encode_openai_image_failed_event(
                        report_context_owned.as_ref(),
                        failure,
                    ))
                } else if emit_passthrough_sse_terminal_error && !provider_error_forwarded_to_client
                {
                    Some(encode_terminal_sse_error_event_for_plan(
                        &plan_for_report,
                        failure,
                    ))
                } else {
                    None
                };
                if let Some(terminal_event) = terminal_event {
                    match terminal_event {
                        Ok(error_event) => {
                            let error_event_len =
                                u64::try_from(error_event.len()).unwrap_or(u64::MAX);
                            append_budgeted_stream_capture_bytes(
                                &mut buffered_body,
                                error_event.as_ref(),
                                max_stream_body_buffer_bytes,
                                &mut client_body_truncated,
                            );
                            if tx.send(Ok(error_event)).await.is_err() {
                                warn!(
                                event_name = "stream_execution_downstream_terminal_error_disconnected",
                                log_type = "ops",
                                trace_id = %trace_id_owned,
                                request_id = %request_id_for_report_log,
                                candidate_id = ?candidate_id_for_report.as_deref(),
                                "gateway stream downstream dropped while sending terminal SSE error event"
                                );
                                downstream_dropped = true;
                            } else {
                                client_stream_bytes.fetch_add(error_event_len, Ordering::Relaxed);
                                last_client_chunk_elapsed_ms.store(
                                    stream_started_at_for_report
                                        .elapsed()
                                        .as_millis()
                                        .min(u128::from(u64::MAX))
                                        as u64,
                                    Ordering::Relaxed,
                                );
                            }
                        }
                        Err(_err) => {
                            warn!(
                            event_name = "stream_execution_terminal_error_event_encode_failed",
                            log_type = "ops",
                            trace_id = %trace_id_owned,
                            request_id = %request_id_for_report_log,
                            candidate_id = ?candidate_id_for_report.as_deref(),
                            error_category = "terminal_error_event_encode_failed",
                                "gateway failed to encode terminal SSE error event"
                            );
                        }
                    }
                }
            }
        }

        drop(tx);
        idle_monitor_done.store(true, Ordering::Relaxed);
        idle_monitor_handle.abort();

        let observed_terminal_summary = finalize_stream_usage_observer(
            &mut stream_usage_observer,
            stream_usage_report_context.as_ref(),
            &mut stream_usage_observer_buffered,
            stream_terminal_summary
                .as_ref()
                .is_some_and(|summary| summary.observed_finish),
        );
        stream_terminal_summary = merge_observed_stream_terminal_summary(
            stream_terminal_summary,
            observed_terminal_summary,
            &stream_usage_observer_buffered,
        );

        if downstream_dropped && client_visible_stream_completed && terminal_failure.is_none() {
            debug!(
                event_name = "execution_runtime_stream_downstream_closed_after_done",
                log_type = "debug",
                trace_id = %trace_id_owned,
                request_id = %request_id_for_report_log,
                candidate_id = ?candidate_id_for_report.as_deref(),
                "gateway treats downstream close after client-visible SSE DONE as completed"
            );
            downstream_dropped = false;
        }

        if downstream_dropped {
            debug!(
                event_name = "execution_runtime_stream_report_skipped",
                log_type = "debug",
                debug_context = "redacted",
                stream_status = "downstream_disconnected",
                status_code = 499_u16,
                trace_id = %trace_id_owned,
                "gateway skipped stream report because downstream disconnected before completion"
            );
            let terminal_telemetry = Some(build_terminal_stream_telemetry(
                stream_started_at_for_report,
                telemetry.as_ref(),
                usage_stream_telemetry.as_ref(),
                provider_stream_bytes.load(Ordering::Relaxed),
            ));
            let report_context_for_payload = report_context_with_stage_trace(
                report_context_owned,
                stage_trace_for_report,
                stream_started_at_for_report,
                terminal_telemetry.as_ref(),
            );
            let report_context_for_payload = report_context_with_request_diagnostics(
                report_context_for_payload,
                request_diagnostics_for_report.as_ref(),
                stream_started_at_for_report,
                terminal_telemetry.as_ref(),
            );
            let usage_payload = build_stream_usage_payload(
                trace_id_owned,
                report_kind_owned.unwrap_or_default(),
                report_context_for_payload,
                499,
                headers_for_report,
                &provider_buffered_body,
                provider_body_truncated,
                &buffered_body,
                client_body_truncated,
                stream_terminal_summary,
                terminal_telemetry,
            );
            record_stream_terminal_usage(
                &state_for_report,
                &plan_for_report,
                usage_payload.report_context.as_ref(),
                &usage_payload,
                true,
            )
            .await;
            record_local_request_candidate_status(
                &state_for_report,
                &plan_for_report,
                usage_payload.report_context.as_ref(),
                SchedulerRequestCandidateStatusUpdate {
                    status: RequestCandidateStatus::Cancelled,
                    status_code: Some(499),
                    error_type: Some("downstream_disconnect".to_string()),
                    error_message: Some("client disconnected before stream completion".to_string()),
                    latency_ms: usage_payload
                        .telemetry
                        .as_ref()
                        .and_then(|value| value.elapsed_ms),
                    started_at_unix_ms: Some(candidate_started_unix_secs_for_report),
                    finished_at_unix_ms: Some(current_request_candidate_unix_ms()),
                },
            )
            .await;
            return;
        }

        if let Some(failure) = terminal_failure {
            record_manual_proxy_stream_error(&state_for_report, &plan_for_report).await;
            let terminal_telemetry = Some(build_terminal_stream_telemetry(
                stream_started_at_for_report,
                telemetry.as_ref(),
                usage_stream_telemetry.as_ref(),
                provider_stream_bytes.load(Ordering::Relaxed),
            ));
            let report_context_for_payload = report_context_with_stage_trace(
                report_context_owned,
                stage_trace_for_report,
                stream_started_at_for_report,
                terminal_telemetry.as_ref(),
            );
            let report_context_for_payload = report_context_with_request_diagnostics(
                report_context_for_payload,
                request_diagnostics_for_report.as_ref(),
                stream_started_at_for_report,
                terminal_telemetry.as_ref(),
            );
            submit_midstream_stream_failure(
                &state_for_report,
                &trace_id_owned,
                &plan_for_report,
                direct_stream_finalize_kind_owned.as_deref(),
                report_context_for_payload,
                headers_for_report,
                terminal_telemetry,
                &provider_buffered_body,
                candidate_started_unix_secs_for_report,
                failure,
            )
            .await;
            return;
        }

        maybe_apply_kiro_prompt_cache_usage_to_stream_summary(
            &state_for_report,
            &plan_for_report,
            report_context_owned.as_ref(),
            &mut stream_terminal_summary,
        )
        .await;
        let requires_observed_terminal_event = stream_requires_observed_terminal_event(
            plan_for_report.provider_api_format.as_str(),
            stream_usage_report_context.as_ref(),
        );
        ensure_stream_terminal_summary_for_missing_observed_finish(
            &mut stream_terminal_summary,
            requires_observed_terminal_event,
        );
        let missing_observed_finish =
            stream_terminal_summary_missing_observed_finish_with_requirement(
                stream_terminal_summary.as_ref(),
                requires_observed_terminal_event,
            );

        let should_submit_report = report_kind_owned.is_some();
        let terminal_telemetry = Some(build_terminal_stream_telemetry(
            stream_started_at_for_report,
            telemetry.as_ref(),
            usage_stream_telemetry.as_ref(),
            provider_stream_bytes.load(Ordering::Relaxed),
        ));
        let stream_failed = stream_terminal_summary_represents_failure_with_requirement(
            stream_terminal_summary.as_ref(),
            requires_observed_terminal_event,
        );
        let stream_terminal_error_message = stream_terminal_summary
            .as_ref()
            .and_then(|summary| summary.parser_error.clone())
            .or_else(|| {
                missing_observed_finish.then(|| {
                    "execution runtime stream ended before provider terminal event".to_string()
                })
            });
        let report_context_for_payload = report_context_with_stage_trace(
            report_context_owned,
            stage_trace_for_report,
            stream_started_at_for_report,
            terminal_telemetry.as_ref(),
        );
        let report_context_for_payload = report_context_with_request_diagnostics(
            report_context_for_payload,
            request_diagnostics_for_report.as_ref(),
            stream_started_at_for_report,
            terminal_telemetry.as_ref(),
        );
        let usage_payload = build_stream_usage_payload(
            trace_id_owned.clone(),
            report_kind_owned.unwrap_or_default(),
            report_context_for_payload,
            status_code,
            headers_for_report,
            &provider_buffered_body,
            provider_body_truncated,
            &buffered_body,
            client_body_truncated,
            stream_terminal_summary,
            terminal_telemetry,
        );
        if stream_failed {
            warn!(
                event_name = "execution_runtime_stream_missing_terminal_event",
                log_type = "ops",
                trace_id = %trace_id_owned,
                request_id = %request_id_for_report_log,
                candidate_id = ?candidate_id_for_report.as_deref(),
                status_code,
                error_message = stream_terminal_error_message.as_deref().unwrap_or_default(),
                "gateway stream ended with a failed terminal state"
            );
        } else {
            apply_local_execution_effect(
                &state_for_report,
                LocalExecutionEffectContext {
                    plan: &plan_for_report,
                    report_context: usage_payload.report_context.as_ref(),
                },
                LocalExecutionEffect::HealthSuccess(LocalHealthSuccessEffect),
            )
            .await;
            apply_local_execution_effect(
                &state_for_report,
                LocalExecutionEffectContext {
                    plan: &plan_for_report,
                    report_context: usage_payload.report_context.as_ref(),
                },
                LocalExecutionEffect::AdaptiveSuccess(LocalAdaptiveSuccessEffect),
            )
            .await;
            apply_local_execution_effect(
                &state_for_report,
                LocalExecutionEffectContext {
                    plan: &plan_for_report,
                    report_context: usage_payload.report_context.as_ref(),
                },
                LocalExecutionEffect::PoolSuccessStream {
                    payload: &usage_payload,
                },
            )
            .await;
        }
        record_stream_terminal_usage(
            &state_for_report,
            &plan_for_report,
            usage_payload.report_context.as_ref(),
            &usage_payload,
            false,
        )
        .await;
        record_local_request_candidate_status(
            &state_for_report,
            &plan_for_report,
            usage_payload.report_context.as_ref(),
            SchedulerRequestCandidateStatusUpdate {
                status: if stream_failed {
                    RequestCandidateStatus::Failed
                } else {
                    RequestCandidateStatus::Success
                },
                status_code: Some(status_code),
                error_type: if stream_failed {
                    if missing_observed_finish {
                        Some("stream_missing_terminal_event".to_string())
                    } else {
                        Some("stream_terminal_error".to_string())
                    }
                } else {
                    None
                },
                error_message: stream_failed
                    .then_some(stream_terminal_error_message)
                    .flatten(),
                latency_ms: usage_payload
                    .telemetry
                    .as_ref()
                    .and_then(|value| value.elapsed_ms),
                started_at_unix_ms: Some(candidate_started_unix_secs_for_report),
                finished_at_unix_ms: Some(current_request_candidate_unix_ms()),
            },
        )
        .await;

        if should_submit_report {
            if let Err(_err) = submit_stream_report(&state_for_report, usage_payload).await {
                warn!(
                    event_name = "execution_report_submit_failed",
                    log_type = "ops",
                    trace_id = %trace_id_owned,
                    request_id = %request_id_for_report_log,
                    candidate_id = ?candidate_id_for_report.as_deref(),
                    report_scope = "stream",
                    error_category = "stream_report_submit_failed",
                    "gateway failed to submit stream execution report"
                );
            }
        }
    });

    headers.insert(CONTROL_REQUEST_ID_HEADER.to_string(), request_id.clone());

    if let Some(candidate_id) = candidate_id
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
    {
        headers.insert(
            CONTROL_CANDIDATE_ID_HEADER.to_string(),
            candidate_id.to_string(),
        );
    }

    if response_headers_are_sse {
        headers.remove("content-length");
    }
    let body_stream = build_sse_body_stream(
        prefetched_chunks_for_body,
        rx,
        response_headers_are_sse,
        emit_proxy_generated_sse_control_blocks,
        native_anthropic_stream_for_report,
        SSE_KEEPALIVE_INTERVAL,
    );

    Ok(Some(build_client_response_from_parts(
        status_code,
        &headers,
        Body::from_stream(body_stream),
        trace_id,
        Some(decision),
    )?))
}
