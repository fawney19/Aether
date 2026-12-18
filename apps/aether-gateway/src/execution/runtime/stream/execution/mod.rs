//! Select a stream transport, preserving the commit boundary and the retry scope of each attempt.

mod capture;
mod finalization;
mod frame_reader;
mod framed;
mod inline_body;
mod inspection;
mod kiro_usage;
mod observation;
mod passthrough;
mod prefetch;
mod response;
mod settlement;
mod sse;
mod telemetry;
mod upstream;

mod failures;

#[cfg(test)]
use crate::execution::runtime::remote_compat::post_stream_plan_to_remote_execution_runtime;
#[cfg(test)]
use futures_util::TryStreamExt;

pub(crate) use sse::ClientVisibleStreamCompletionTracker;

use crate::api::control::GatewayControlDecision;
use crate::api::response::{attach_control_metadata_headers, build_client_response};
use crate::dispatch::candidates::runtime::{
    ensure_execution_request_candidate_slot, record_local_request_candidate_status,
    record_local_request_candidate_status_snapshot, snapshot_local_request_candidate_status,
};
use crate::dispatch::provider_pool_demand::{
    acquire_provider_pool_execution_guard, ProviderPoolInFlightAdmission,
};
use crate::execution::runtime::attempt_cancellation::AttemptCancellationGuard;
use crate::execution::runtime::chatgpt_web_image::maybe_execute_chatgpt_web_image_stream;
use crate::execution::runtime::grok::maybe_execute_grok_stream;
use crate::execution::runtime::kiro_web_search::maybe_execute_kiro_web_search_stream;
use crate::execution::runtime::windsurf::maybe_execute_windsurf_stream;
use crate::execution::runtime::{
    attach_provider_response_headers_to_report_context, build_direct_execution_frame_stream,
    LocalFailoverDecision,
};
use crate::execution::serving::record_local_runtime_candidate_skip_reason;
use crate::infrastructure::clock::current_unix_ms as current_request_candidate_unix_ms;
use crate::observability::log_ids::short_request_id;
use crate::observability::stage_metrics::{observe_gateway_stage_trace_ms, RequestStageTrace};
use crate::{AppState, GatewayError};
use aether_ai_serving::{AiAttemptExecutionOutcome, AiAttemptRetryScope};
use aether_contracts::{ExecutionPlan, ExecutionResponseObservation};
use aether_data_contracts::repository::candidates::RequestCandidateStatus;
use aether_scheduling_selection::{
    parse_request_candidate_report_context, SchedulerRequestCandidateStatusUpdate,
};
use aether_usage_runtime::build_lifecycle_usage_seed;
use async_stream::stream;
use axum::body::Body;
use axum::http::Response;
use finalization::{STREAM_ATTEMPT_CANCELLED_ERROR_MESSAGE, STREAM_ATTEMPT_CANCELLED_ERROR_TYPE};
use framed::execute_stream_from_frame_stream_with_retry_scope;
use futures_util::StreamExt;
use passthrough::{
    execute_stream_from_direct_passthrough, should_defer_stream_pending_for_direct_inline,
    should_use_direct_sse_passthrough,
};
use serde_json::Value;
use settlement::{
    record_stream_admission_timeout_candidate_failure, record_stream_pending_lifecycle,
};
use std::future::Future;
use std::io::Error as IoError;
use std::pin::Pin;
use std::time::Instant;
use telemetry::stream_elapsed_ms_since;
use tracing::{info, warn};
use upstream::{execute_in_process_stream_with_oauth_retry, InProcessStreamExecutionError};

#[allow(clippy::too_many_arguments)] // internal function, grouping would add unnecessary indirection
pub(crate) fn execute_stream_attempt<'a>(
    state: &'a AppState,
    plan: ExecutionPlan,
    trace_id: &'a str,
    decision: &'a GatewayControlDecision,
    plan_kind: &'a str,
    report_kind: Option<String>,
    report_context: Option<serde_json::Value>,
) -> Pin<Box<dyn Future<Output = Result<Option<Response<Body>>, GatewayError>> + Send + 'a>> {
    Box::pin(async move {
        let mut cancellation_guard = AttemptCancellationGuard::disarmed(
            state,
            STREAM_ATTEMPT_CANCELLED_ERROR_TYPE,
            STREAM_ATTEMPT_CANCELLED_ERROR_MESSAGE,
        );
        let result = execute_stream_attempt_inner(
            state,
            plan,
            trace_id,
            decision,
            plan_kind,
            report_kind,
            report_context,
            None,
            None,
            &mut cancellation_guard,
        )
        .await;
        // The attempt reached its own terminal path, or handed settlement to the
        // stream finalizer that now lives in the response body.
        cancellation_guard.disarm();
        result
    })
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn execute_stream_attempt_with_retry_scope<'a>(
    state: &'a AppState,
    plan: ExecutionPlan,
    trace_id: &'a str,
    decision: &'a GatewayControlDecision,
    plan_kind: &'a str,
    report_kind: Option<String>,
    report_context: Option<serde_json::Value>,
) -> Pin<
    Box<
        dyn Future<Output = Result<AiAttemptExecutionOutcome<Response<Body>>, GatewayError>>
            + Send
            + 'a,
    >,
> {
    Box::pin(async move {
        let mut retry_scope = AiAttemptRetryScope::Candidate;
        let mut fallback_response = None;
        let mut cancellation_guard = AttemptCancellationGuard::disarmed(
            state,
            STREAM_ATTEMPT_CANCELLED_ERROR_TYPE,
            STREAM_ATTEMPT_CANCELLED_ERROR_MESSAGE,
        );
        let result = execute_stream_attempt_inner(
            state,
            plan,
            trace_id,
            decision,
            plan_kind,
            report_kind,
            report_context,
            Some(&mut retry_scope),
            Some(&mut fallback_response),
            &mut cancellation_guard,
        )
        .await;
        // The attempt reached its own terminal path, or handed settlement to the
        // stream finalizer that now lives in the response body.
        cancellation_guard.disarm();
        let response = result?;
        Ok(match response {
            Some(response) => AiAttemptExecutionOutcome::Responded(response),
            None => AiAttemptExecutionOutcome::Retry {
                scope: retry_scope,
                fallback_response,
            },
        })
    })
}

async fn maybe_build_stream_transport_error_stop_response(
    state: &AppState,
    plan: &ExecutionPlan,
    report_context: Option<&Value>,
    trace_id: &str,
    decision: &GatewayControlDecision,
    error_type: &str,
    error_message: &str,
    elapsed_ms: u64,
) -> Result<Option<Response<Body>>, GatewayError> {
    let analysis =
        crate::execution::orchestration::resolve_local_transport_failover_analysis_for_attempt(
            state,
            plan,
            report_context,
        )
        .await;
    if !matches!(analysis.decision, LocalFailoverDecision::StopLocalFailover) {
        return Ok(None);
    }

    crate::execution::runtime::build_transport_error_stop_response(
        state,
        plan,
        report_context,
        trace_id,
        decision,
        http::StatusCode::BAD_GATEWAY.as_u16(),
        error_type,
        error_message,
        elapsed_ms,
    )
    .await
    .map(Some)
}

#[allow(clippy::too_many_arguments)] // internal function, grouping would add unnecessary indirection
async fn execute_stream_attempt_inner(
    state: &AppState,
    mut plan: ExecutionPlan,
    trace_id: &str,
    decision: &GatewayControlDecision,
    plan_kind: &str,
    report_kind: Option<String>,
    mut report_context: Option<serde_json::Value>,
    mut retry_scope_out: Option<&mut AiAttemptRetryScope>,
    mut retry_fallback_out: Option<&mut Option<Response<Body>>>,
    cancellation_guard: &mut AttemptCancellationGuard,
) -> Result<Option<Response<Body>>, GatewayError> {
    let stream_started_at = Instant::now();
    let mut stage_trace = RequestStageTrace::from_env();
    let candidate_slot_started_at = Instant::now();
    ensure_execution_request_candidate_slot(state, &mut plan, &mut report_context).await;
    observe_gateway_stage_trace_ms(
        &mut stage_trace,
        "stream_candidate_slot",
        candidate_slot_started_at.elapsed().as_millis() as u64,
    );
    let request_candidate_status_snapshot =
        snapshot_local_request_candidate_status(&plan, report_context.as_ref());
    let defer_stream_pending_for_direct_inline = should_defer_stream_pending_for_direct_inline(
        state,
        &plan,
        plan_kind,
        report_context.as_ref(),
    );
    let candidate_started_unix_secs = current_request_candidate_unix_ms();
    let provider_in_flight_started_at = Instant::now();
    let mut provider_pool_in_flight_guard =
        match acquire_provider_pool_execution_guard(state, &plan, report_context.as_ref()).await? {
            ProviderPoolInFlightAdmission::Acquired(guard) => guard,
            ProviderPoolInFlightAdmission::Saturated { limit } => {
                record_local_runtime_candidate_skip_reason(
                    state,
                    trace_id,
                    "provider_key_concurrency_limit_reached",
                );
                if let Some(retry_scope) = retry_scope_out.as_deref_mut() {
                    *retry_scope = AiAttemptRetryScope::Candidate;
                }
                if let Some(snapshot) = request_candidate_status_snapshot.as_ref() {
                    record_local_request_candidate_status_snapshot(
                        state,
                        snapshot,
                        SchedulerRequestCandidateStatusUpdate {
                            status: RequestCandidateStatus::Skipped,
                            status_code: Some(http::StatusCode::TOO_MANY_REQUESTS.as_u16()),
                            error_type: Some("provider_key_concurrency_limit_reached".to_string()),
                            error_message: Some(format!(
                                "provider key concurrency limit reached: {limit}"
                            )),
                            latency_ms: Some(0),
                            started_at_unix_ms: Some(candidate_started_unix_secs),
                            finished_at_unix_ms: Some(candidate_started_unix_secs),
                        },
                    )
                    .await;
                }
                return Ok(None);
            }
        };
    observe_gateway_stage_trace_ms(
        &mut stage_trace,
        "stream_provider_in_flight",
        provider_in_flight_started_at.elapsed().as_millis() as u64,
    );
    // Inline passthrough records its lifecycle seed after upstream headers are
    // available. Avoid constructing a throwaway seed on the common path.
    let mut lifecycle_seed = (!defer_stream_pending_for_direct_inline)
        .then(|| build_lifecycle_usage_seed(&plan, report_context.as_ref()));
    let mut lifecycle_pending_recorded = false;
    if let Some(seed) = lifecycle_seed.as_ref() {
        record_stream_pending_lifecycle(state, seed, &mut stage_trace).await;
        lifecycle_pending_recorded = true;
    }
    if let Some(snapshot) = request_candidate_status_snapshot.clone() {
        record_local_request_candidate_status_snapshot(
            state,
            &snapshot,
            SchedulerRequestCandidateStatusUpdate {
                status: RequestCandidateStatus::Pending,
                status_code: None,
                error_type: None,
                error_message: None,
                latency_ms: None,
                started_at_unix_ms: Some(candidate_started_unix_secs),
                finished_at_unix_ms: None,
            },
        )
        .await;
    }
    // From here the attempt owns non-terminal rows, and everything that could
    // settle them runs inside the downstream request future. Arm the guard so a
    // client disconnect before the stream finalizer exists still settles them.
    cancellation_guard.arm(
        &plan,
        report_context.as_ref(),
        request_candidate_status_snapshot.as_ref(),
        candidate_started_unix_secs,
        stream_started_at,
    );
    let plan_request_id_for_log = short_request_id(plan.request_id.as_str());
    let provider_name = plan
        .provider_name
        .clone()
        .unwrap_or_else(|| "-".to_string());
    let endpoint_id = plan.endpoint_id.clone();
    let key_id = plan.key_id.clone();
    let model_name = plan.model_name.clone().unwrap_or_else(|| "-".to_string());
    let candidate_index = parse_request_candidate_report_context(report_context.as_ref())
        .and_then(|context| context.candidate_index)
        .map(|value| value.to_string())
        .unwrap_or_else(|| "-".to_string());
    match maybe_execute_grok_stream(&plan, report_context.as_ref()).await {
        Ok(Some(grok_stream)) => {
            return execute_stream_from_frame_stream_with_retry_scope(
                state,
                plan,
                trace_id,
                decision,
                plan_kind,
                report_kind,
                grok_stream.report_context.or(report_context),
                candidate_started_unix_secs,
                stream_started_at,
                stage_trace,
                lifecycle_pending_recorded,
                grok_stream.frame_stream,
                false,
                provider_pool_in_flight_guard.take(),
                retry_scope_out.as_deref_mut(),
                retry_fallback_out.as_deref_mut(),
                None,
            )
            .await;
        }
        Ok(None) => {}
        Err(_err) => {
            let transport_error_message = "Grok stream execution unavailable".to_string();
            info!(
                event_name = "grok_execution_unavailable",
                log_type = "ops",
                trace_id = %trace_id,
                request_id = %plan_request_id_for_log,
                candidate_id = ?plan.candidate_id,
                provider_name = provider_name.as_str(),
                endpoint_id = %endpoint_id,
                key_id = %key_id,
                model_name = model_name.as_str(),
                candidate_index = candidate_index.as_str(),
                error_category = "grok_execution_unavailable",
                "gateway Grok stream execution unavailable"
            );
            let terminal_unix_secs = current_request_candidate_unix_ms();
            record_local_request_candidate_status(
                state,
                &plan,
                report_context.as_ref(),
                SchedulerRequestCandidateStatusUpdate {
                    status: RequestCandidateStatus::Failed,
                    status_code: None,
                    error_type: Some("grok_execution_unavailable".to_string()),
                    error_message: Some(transport_error_message.clone()),
                    latency_ms: Some(stream_elapsed_ms_since(stream_started_at)),
                    started_at_unix_ms: Some(candidate_started_unix_secs),
                    finished_at_unix_ms: Some(terminal_unix_secs),
                },
            )
            .await;
            if let Some(response) = maybe_build_stream_transport_error_stop_response(
                state,
                &plan,
                report_context.as_ref(),
                trace_id,
                decision,
                "grok_execution_unavailable",
                transport_error_message.as_str(),
                stream_elapsed_ms_since(stream_started_at),
            )
            .await?
            {
                return Ok(Some(response));
            }
            return Ok(None);
        }
    }
    match maybe_execute_windsurf_stream(state, &plan, report_context.as_ref()).await {
        Ok(Some(windsurf_stream)) => {
            return execute_stream_from_frame_stream_with_retry_scope(
                state,
                plan,
                trace_id,
                decision,
                plan_kind,
                report_kind,
                windsurf_stream.report_context.or(report_context),
                candidate_started_unix_secs,
                stream_started_at,
                stage_trace,
                lifecycle_pending_recorded,
                windsurf_stream.frame_stream,
                false,
                provider_pool_in_flight_guard.take(),
                retry_scope_out.as_deref_mut(),
                retry_fallback_out.as_deref_mut(),
                None,
            )
            .await;
        }
        Ok(None) => {}
        Err(_err) => {
            let transport_error_message = "Windsurf stream execution unavailable".to_string();
            info!(
                event_name = "windsurf_native_execution_unavailable",
                log_type = "ops",
                trace_id = %trace_id,
                request_id = %plan_request_id_for_log,
                candidate_id = ?plan.candidate_id,
                provider_name = provider_name.as_str(),
                endpoint_id = %endpoint_id,
                key_id = %key_id,
                model_name = model_name.as_str(),
                candidate_index = candidate_index.as_str(),
                error_category = "windsurf_execution_unavailable",
                "gateway native Windsurf stream execution unavailable"
            );
            let terminal_unix_secs = current_request_candidate_unix_ms();
            record_local_request_candidate_status(
                state,
                &plan,
                report_context.as_ref(),
                SchedulerRequestCandidateStatusUpdate {
                    status: RequestCandidateStatus::Failed,
                    status_code: None,
                    error_type: Some("windsurf_native_execution_unavailable".to_string()),
                    error_message: Some(transport_error_message.clone()),
                    latency_ms: Some(stream_elapsed_ms_since(stream_started_at)),
                    started_at_unix_ms: Some(candidate_started_unix_secs),
                    finished_at_unix_ms: Some(terminal_unix_secs),
                },
            )
            .await;
            if let Some(response) = maybe_build_stream_transport_error_stop_response(
                state,
                &plan,
                report_context.as_ref(),
                trace_id,
                decision,
                "windsurf_native_execution_unavailable",
                transport_error_message.as_str(),
                stream_elapsed_ms_since(stream_started_at),
            )
            .await?
            {
                return Ok(Some(response));
            }
            return Ok(None);
        }
    }
    match maybe_execute_kiro_web_search_stream(state, &plan, report_context.as_ref()).await {
        Ok(Some(kiro_web_search)) => {
            return execute_stream_from_frame_stream_with_retry_scope(
                state,
                plan,
                trace_id,
                decision,
                plan_kind,
                report_kind,
                kiro_web_search.report_context.or(report_context),
                candidate_started_unix_secs,
                stream_started_at,
                stage_trace,
                lifecycle_pending_recorded,
                kiro_web_search.frame_stream,
                false,
                provider_pool_in_flight_guard.take(),
                retry_scope_out.as_deref_mut(),
                retry_fallback_out.as_deref_mut(),
                None,
            )
            .await;
        }
        Ok(None) => {}
        Err(_err) => {
            let transport_error_message = "Kiro web search execution unavailable".to_string();
            info!(
                event_name = "kiro_web_search_mcp_unavailable",
                log_type = "ops",
                trace_id = %trace_id,
                request_id = %plan_request_id_for_log,
                candidate_id = ?plan.candidate_id,
                provider_name = provider_name.as_str(),
                endpoint_id = %endpoint_id,
                key_id = %key_id,
                model_name = model_name.as_str(),
                candidate_index = candidate_index.as_str(),
                error_category = "kiro_web_search_unavailable",
                "gateway Kiro web_search MCP execution unavailable"
            );
            let terminal_unix_secs = current_request_candidate_unix_ms();
            record_local_request_candidate_status(
                state,
                &plan,
                report_context.as_ref(),
                SchedulerRequestCandidateStatusUpdate {
                    status: RequestCandidateStatus::Failed,
                    status_code: None,
                    error_type: Some("kiro_web_search_mcp_unavailable".to_string()),
                    error_message: Some(transport_error_message.clone()),
                    latency_ms: Some(stream_elapsed_ms_since(stream_started_at)),
                    started_at_unix_ms: Some(candidate_started_unix_secs),
                    finished_at_unix_ms: Some(terminal_unix_secs),
                },
            )
            .await;
            if let Some(response) = maybe_build_stream_transport_error_stop_response(
                state,
                &plan,
                report_context.as_ref(),
                trace_id,
                decision,
                "kiro_web_search_mcp_unavailable",
                transport_error_message.as_str(),
                stream_elapsed_ms_since(stream_started_at),
            )
            .await?
            {
                return Ok(Some(response));
            }
            return Ok(None);
        }
    }
    match maybe_execute_chatgpt_web_image_stream(state, &plan, report_context.as_ref()).await {
        Ok(Some(chatgpt_web_image)) => {
            return execute_stream_from_frame_stream_with_retry_scope(
                state,
                plan,
                trace_id,
                decision,
                plan_kind,
                report_kind,
                chatgpt_web_image.report_context.or(report_context),
                candidate_started_unix_secs,
                stream_started_at,
                stage_trace,
                lifecycle_pending_recorded,
                chatgpt_web_image.frame_stream,
                false,
                provider_pool_in_flight_guard.take(),
                retry_scope_out.as_deref_mut(),
                retry_fallback_out.as_deref_mut(),
                None,
            )
            .await;
        }
        Ok(None) => {}
        Err(_err) => {
            let transport_error_message = "ChatGPT-Web image execution unavailable".to_string();
            info!(
                event_name = "chatgpt_web_image_execution_unavailable",
                log_type = "ops",
                trace_id = %trace_id,
                request_id = %plan_request_id_for_log,
                candidate_id = ?plan.candidate_id,
                provider_name = provider_name.as_str(),
                endpoint_id = %endpoint_id,
                key_id = %key_id,
                model_name = model_name.as_str(),
                candidate_index = candidate_index.as_str(),
                error_category = "chatgpt_web_image_execution_unavailable",
                "gateway ChatGPT-Web image stream execution unavailable"
            );
            let terminal_unix_secs = current_request_candidate_unix_ms();
            record_local_request_candidate_status(
                state,
                &plan,
                report_context.as_ref(),
                SchedulerRequestCandidateStatusUpdate {
                    status: RequestCandidateStatus::Failed,
                    status_code: None,
                    error_type: Some("chatgpt_web_image_execution_unavailable".to_string()),
                    error_message: Some(transport_error_message.clone()),
                    latency_ms: Some(stream_elapsed_ms_since(stream_started_at)),
                    started_at_unix_ms: Some(candidate_started_unix_secs),
                    finished_at_unix_ms: Some(terminal_unix_secs),
                },
            )
            .await;
            if let Some(response) = maybe_build_stream_transport_error_stop_response(
                state,
                &plan,
                report_context.as_ref(),
                trace_id,
                decision,
                "chatgpt_web_image_execution_unavailable",
                transport_error_message.as_str(),
                stream_elapsed_ms_since(stream_started_at),
            )
            .await?
            {
                return Ok(Some(response));
            }
            return Ok(None);
        }
    }
    #[cfg(not(test))]
    {
        let upstream_headers_started_at = Instant::now();
        let execution = match execute_in_process_stream_with_oauth_retry(
            state,
            &mut plan,
            trace_id,
            report_context.as_ref(),
        )
        .await
        {
            Ok(execution) => execution,
            Err(InProcessStreamExecutionError::Gateway(err)) => {
                if matches!(err, GatewayError::AdmissionTimeout { .. }) {
                    record_stream_admission_timeout_candidate_failure(
                        state,
                        &plan,
                        report_context.as_ref(),
                        candidate_started_unix_secs,
                        &err,
                    )
                    .await;
                }
                return Err(err);
            }
            Err(InProcessStreamExecutionError::Transport(_err)) => {
                let transport_error_message = "Execution runtime unavailable".to_string();
                info!(
                    event_name = "stream_execution_runtime_unavailable",
                    log_type = "ops",
                    trace_id = %trace_id,
                    request_id = %plan_request_id_for_log,
                    candidate_id = ?plan.candidate_id,
                    provider_name,
                    endpoint_id,
                    key_id,
                    model_name,
                    candidate_index = candidate_index.as_str(),
                    error_category = "execution_runtime_unavailable",
                    "gateway in-process stream execution unavailable"
                );
                let terminal_unix_secs = current_request_candidate_unix_ms();
                record_local_request_candidate_status(
                    state,
                    &plan,
                    report_context.as_ref(),
                    SchedulerRequestCandidateStatusUpdate {
                        status: RequestCandidateStatus::Failed,
                        status_code: None,
                        error_type: Some("execution_runtime_unavailable".to_string()),
                        error_message: Some(transport_error_message.clone()),
                        latency_ms: Some(stream_elapsed_ms_since(stream_started_at)),
                        started_at_unix_ms: Some(candidate_started_unix_secs),
                        finished_at_unix_ms: Some(terminal_unix_secs),
                    },
                )
                .await;
                if let Some(response) = maybe_build_stream_transport_error_stop_response(
                    state,
                    &plan,
                    report_context.as_ref(),
                    trace_id,
                    decision,
                    "execution_runtime_unavailable",
                    transport_error_message.as_str(),
                    stream_elapsed_ms_since(stream_started_at),
                )
                .await?
                {
                    return Ok(Some(response));
                }
                return Ok(None);
            }
        };
        observe_gateway_stage_trace_ms(
            &mut stage_trace,
            "stream_upstream_headers",
            upstream_headers_started_at.elapsed().as_millis() as u64,
        );
        if should_use_direct_sse_passthrough(&plan, plan_kind, report_context.as_ref(), &execution)
        {
            return Box::pin(execute_stream_from_direct_passthrough(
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
                execution,
                provider_pool_in_flight_guard.take(),
                lifecycle_pending_recorded,
            ))
            .await;
        }
        if !lifecycle_pending_recorded {
            let seed = lifecycle_seed
                .get_or_insert_with(|| build_lifecycle_usage_seed(&plan, report_context.as_ref()));
            record_stream_pending_lifecycle(state, seed, &mut stage_trace).await;
            lifecycle_pending_recorded = true;
        }
        let report_context = attach_provider_response_headers_to_report_context(
            report_context,
            &execution.headers,
            execution.response_observation.request_started_at_unix_ms,
            execution
                .response_observation
                .response_headers_observed_at_unix_ms,
            &execution.response_observation.request_order_id,
        );
        let stream_precommit_committed = execution.stream_precommit_committed;
        let frame_stream = build_direct_execution_frame_stream(execution).boxed();
        return execute_stream_from_frame_stream_with_retry_scope(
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
            stream_precommit_committed,
            provider_pool_in_flight_guard.take(),
            retry_scope_out,
            retry_fallback_out,
            None,
        )
        .await;
    }
    #[cfg(test)]
    {
        let remote_execution_runtime_base_url = state
            .execution_runtime_override_base_url()
            .unwrap_or_default();
        if remote_execution_runtime_base_url.trim().is_empty() {
            let upstream_headers_started_at = Instant::now();
            let execution = match execute_in_process_stream_with_oauth_retry(
                state,
                &mut plan,
                trace_id,
                report_context.as_ref(),
            )
            .await
            {
                Ok(execution) => execution,
                Err(InProcessStreamExecutionError::Gateway(err)) => {
                    if matches!(err, GatewayError::AdmissionTimeout { .. }) {
                        record_stream_admission_timeout_candidate_failure(
                            state,
                            &plan,
                            report_context.as_ref(),
                            candidate_started_unix_secs,
                            &err,
                        )
                        .await;
                    }
                    return Err(err);
                }
                Err(InProcessStreamExecutionError::Transport(_err)) => {
                    let transport_error_message = "Execution runtime unavailable".to_string();
                    info!(
                        event_name = "stream_execution_runtime_unavailable",
                        log_type = "ops",
                        trace_id = %trace_id,
                        request_id = %plan_request_id_for_log,
                        candidate_id = ?plan.candidate_id,
                        provider_name,
                        endpoint_id,
                        key_id,
                        model_name,
                        candidate_index = candidate_index.as_str(),
                        error_category = "execution_runtime_unavailable",
                        "gateway in-process stream execution unavailable"
                    );
                    let terminal_unix_secs = current_request_candidate_unix_ms();
                    record_local_request_candidate_status(
                        state,
                        &plan,
                        report_context.as_ref(),
                        SchedulerRequestCandidateStatusUpdate {
                            status: RequestCandidateStatus::Failed,
                            status_code: None,
                            error_type: Some("execution_runtime_unavailable".to_string()),
                            error_message: Some(transport_error_message.clone()),
                            latency_ms: Some(stream_elapsed_ms_since(stream_started_at)),
                            started_at_unix_ms: Some(candidate_started_unix_secs),
                            finished_at_unix_ms: Some(terminal_unix_secs),
                        },
                    )
                    .await;
                    if let Some(response) = maybe_build_stream_transport_error_stop_response(
                        state,
                        &plan,
                        report_context.as_ref(),
                        trace_id,
                        decision,
                        "execution_runtime_unavailable",
                        transport_error_message.as_str(),
                        stream_elapsed_ms_since(stream_started_at),
                    )
                    .await?
                    {
                        return Ok(Some(response));
                    }
                    return Ok(None);
                }
            };
            observe_gateway_stage_trace_ms(
                &mut stage_trace,
                "stream_upstream_headers",
                upstream_headers_started_at.elapsed().as_millis() as u64,
            );
            if should_use_direct_sse_passthrough(
                &plan,
                plan_kind,
                report_context.as_ref(),
                &execution,
            ) {
                return Box::pin(execute_stream_from_direct_passthrough(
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
                    execution,
                    provider_pool_in_flight_guard.take(),
                    lifecycle_pending_recorded,
                ))
                .await;
            }
            if !lifecycle_pending_recorded {
                let seed = lifecycle_seed.get_or_insert_with(|| {
                    build_lifecycle_usage_seed(&plan, report_context.as_ref())
                });
                record_stream_pending_lifecycle(state, seed, &mut stage_trace).await;
                lifecycle_pending_recorded = true;
            }
            let report_context = attach_provider_response_headers_to_report_context(
                report_context,
                &execution.headers,
                execution.response_observation.request_started_at_unix_ms,
                execution
                    .response_observation
                    .response_headers_observed_at_unix_ms,
                &execution.response_observation.request_order_id,
            );
            let stream_precommit_committed = execution.stream_precommit_committed;
            let frame_stream = build_direct_execution_frame_stream(execution).boxed();
            return execute_stream_from_frame_stream_with_retry_scope(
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
                stream_precommit_committed,
                provider_pool_in_flight_guard.take(),
                retry_scope_out.as_deref_mut(),
                retry_fallback_out.as_deref_mut(),
                None,
            )
            .await;
        }

        let remote_request_started_at_unix_ms = current_request_candidate_unix_ms();
        let remote_request_order_id = uuid::Uuid::now_v7().to_string();
        let response = match post_stream_plan_to_remote_execution_runtime(
            state,
            remote_execution_runtime_base_url,
            Some(trace_id),
            &plan,
        )
        .await
        {
            Ok(response) => response,
            Err(_err) => {
                let transport_error_message = "Remote execution runtime unavailable".to_string();
                warn!(
                    event_name = "stream_execution_runtime_remote_unavailable",
                    log_type = "ops",
                    trace_id = %trace_id,
                    request_id = %plan_request_id_for_log,
                    candidate_id = ?plan.candidate_id,
                    error_category = "execution_runtime_unavailable",
                    "gateway remote execution runtime stream unavailable"
                );
                let terminal_unix_secs = current_request_candidate_unix_ms();
                record_local_request_candidate_status(
                    state,
                    &plan,
                    report_context.as_ref(),
                    SchedulerRequestCandidateStatusUpdate {
                        status: RequestCandidateStatus::Failed,
                        status_code: None,
                        error_type: Some("execution_runtime_unavailable".to_string()),
                        error_message: Some(transport_error_message.clone()),
                        latency_ms: Some(stream_elapsed_ms_since(stream_started_at)),
                        started_at_unix_ms: Some(candidate_started_unix_secs),
                        finished_at_unix_ms: Some(terminal_unix_secs),
                    },
                )
                .await;
                if let Some(response) = maybe_build_stream_transport_error_stop_response(
                    state,
                    &plan,
                    report_context.as_ref(),
                    trace_id,
                    decision,
                    "execution_runtime_unavailable",
                    transport_error_message.as_str(),
                    stream_elapsed_ms_since(stream_started_at),
                )
                .await?
                {
                    return Ok(Some(response));
                }
                return Ok(None);
            }
        };

        if response.status() != http::StatusCode::OK {
            let terminal_unix_secs = current_request_candidate_unix_ms();
            record_local_request_candidate_status(
                state,
                &plan,
                report_context.as_ref(),
                SchedulerRequestCandidateStatusUpdate {
                    status: RequestCandidateStatus::Failed,
                    status_code: Some(response.status().as_u16()),
                    error_type: Some("execution_runtime_http_error".to_string()),
                    error_message: Some(format!(
                        "execution runtime returned HTTP {}",
                        response.status()
                    )),
                    latency_ms: None,
                    started_at_unix_ms: Some(candidate_started_unix_secs),
                    finished_at_unix_ms: Some(terminal_unix_secs),
                },
            )
            .await;
            return Ok(Some(attach_control_metadata_headers(
                build_client_response(response, trace_id, Some(decision))?,
                Some(plan.request_id.as_str()),
                plan.candidate_id.as_deref(),
            )?));
        }

        let remote_response_observed_at_unix_ms = current_request_candidate_unix_ms();
        let remote_fallback_observation = ExecutionResponseObservation {
            request_started_at_unix_ms: remote_request_started_at_unix_ms,
            response_headers_observed_at_unix_ms: remote_response_observed_at_unix_ms,
            request_order_id: remote_request_order_id,
        };
        let frame_stream = response
            .bytes_stream()
            .map_err(|err| IoError::other(err.to_string()))
            .boxed();
        return execute_stream_from_frame_stream_with_retry_scope(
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
            provider_pool_in_flight_guard.take(),
            retry_scope_out,
            retry_fallback_out,
            Some(remote_fallback_observation),
        )
        .await;
    }
}

#[cfg(test)]
mod tests;
