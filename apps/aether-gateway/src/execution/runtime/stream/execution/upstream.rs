use super::prefetch::{
    analyze_prefetched_stream_failure, prefetch_direct_anthropic_stream_failure,
    prefetch_direct_stream_error_body,
};
use crate::execution::orchestration::FailureTokenAction;
use crate::execution::runtime::oauth_retry::refresh_oauth_plan_auth_for_retry;
use crate::execution::runtime::transport::{
    execute_stream_plan_via_local_tunnel, format_hyper_error_chain, format_upstream_request_error,
    format_wreq_upstream_request_error, record_manual_proxy_request_failure,
    record_manual_proxy_request_success, DirectSyncExecutionRuntime, DirectUpstreamResponse,
    DirectUpstreamStreamExecution, ExecutionRuntimeTransportError,
};
use crate::{AppState, GatewayError};
use aether_contracts::ExecutionPlan;
use axum::body::Bytes;
use http_body_util::BodyExt;
use serde_json::Value;

#[derive(Debug)]
pub(super) enum InProcessStreamExecutionError {
    Transport(ExecutionRuntimeTransportError),
    Gateway(GatewayError),
}

impl From<ExecutionRuntimeTransportError> for InProcessStreamExecutionError {
    fn from(error: ExecutionRuntimeTransportError) -> Self {
        Self::Transport(error)
    }
}

impl From<GatewayError> for InProcessStreamExecutionError {
    fn from(error: GatewayError) -> Self {
        Self::Gateway(error)
    }
}

async fn execute_in_process_stream(
    state: &AppState,
    plan: &ExecutionPlan,
    trace_id: &str,
) -> Result<DirectUpstreamStreamExecution, InProcessStreamExecutionError> {
    if let Some(execution) = execute_stream_plan_via_local_tunnel(state, plan).await? {
        return Ok(execution);
    }

    let upstream_target_permit = state
        .upstream_target_admission
        .acquire(plan, trace_id)
        .await?;
    match DirectSyncExecutionRuntime::new().execute_stream(plan).await {
        Ok(mut execution) => {
            execution.upstream_target_permit = upstream_target_permit;
            record_manual_proxy_request_success(state, plan).await;
            Ok(execution)
        }
        Err(error) => {
            record_manual_proxy_request_failure(state, plan).await;
            Err(error.into())
        }
    }
}

pub(super) async fn execute_in_process_stream_with_oauth_retry(
    state: &AppState,
    plan: &mut ExecutionPlan,
    trace_id: &str,
    report_context: Option<&Value>,
) -> Result<DirectUpstreamStreamExecution, InProcessStreamExecutionError> {
    let mut execution = execute_in_process_stream(state, plan, trace_id).await?;
    apply_stream_summary_report_context(&mut execution, report_context);
    let uses_oauth_credential = stream_plan_uses_oauth_credential(state, plan).await;
    let embedded_oauth_credential = execution.status_code == 200
        && plan
            .provider_api_format
            .eq_ignore_ascii_case("claude:messages")
        && uses_oauth_credential;
    let prefetched_failure = if embedded_oauth_credential {
        prefetch_direct_anthropic_stream_failure(&mut execution, plan, report_context).await
    } else {
        None
    };
    let analyzed_prefetched_failure = match prefetched_failure {
        Some(failure) => {
            Some(analyze_prefetched_stream_failure(state, plan, report_context, failure).await)
        }
        None => None,
    };
    let response_text = if let Some(failure) = analyzed_prefetched_failure.as_ref() {
        Some(failure.response_text.clone())
    } else if execution.status_code == 403 && uses_oauth_credential {
        prefetch_direct_stream_error_body(&mut execution).await
    } else if execution.status_code == 401
        && stream_plan_uses_codex_agent_identity(state, plan).await
    {
        prefetch_direct_stream_error_body(&mut execution).await
    } else {
        None
    };
    let retry_status_code = analyzed_prefetched_failure
        .as_ref()
        .map(|failure| failure.status_code)
        .unwrap_or(execution.status_code);
    let retry_requested =
        analyzed_prefetched_failure
            .as_ref()
            .map_or(execution.status_code >= 400, |failure| {
                matches!(
                    failure.disposition.token_action,
                    FailureTokenAction::ForceRefresh
                )
            });
    if retry_requested
        && uses_oauth_credential
        && refresh_oauth_plan_auth_for_retry(
            state,
            plan,
            retry_status_code,
            response_text.as_deref(),
            trace_id,
            report_context,
            Some(execution.response_observation.request_started_at_unix_ms),
            Some(&execution.response_observation.request_order_id),
        )
        .await
    {
        drop(execution);
        execution = execute_in_process_stream(state, plan, trace_id).await?;
        apply_stream_summary_report_context(&mut execution, report_context);
    }
    Ok(execution)
}

async fn stream_plan_uses_oauth_credential(state: &AppState, plan: &ExecutionPlan) -> bool {
    state
        .read_provider_transport_snapshot(&plan.provider_id, &plan.endpoint_id, &plan.key_id)
        .await
        .ok()
        .flatten()
        .as_ref()
        .is_some_and(|transport| {
            aether_provider_transport::auth::resolve_local_auth_type_for_transport_format(transport)
                .eq_ignore_ascii_case("oauth")
        })
}

async fn stream_plan_uses_codex_agent_identity(state: &AppState, plan: &ExecutionPlan) -> bool {
    state
        .read_provider_transport_snapshot(&plan.provider_id, &plan.endpoint_id, &plan.key_id)
        .await
        .ok()
        .flatten()
        .as_ref()
        .is_some_and(aether_provider_transport::is_codex_agent_identity_transport)
}

pub(super) async fn next_direct_upstream_response_chunk(
    response: &mut DirectUpstreamResponse,
) -> Result<Option<Bytes>, String> {
    match response {
        DirectUpstreamResponse::Reqwest(response) => response
            .chunk()
            .await
            .map_err(|err| format_upstream_request_error(&err)),
        DirectUpstreamResponse::HyperH2c(response) => loop {
            let Some(frame) = response.body_mut().frame().await else {
                return Ok(None);
            };
            let frame = frame.map_err(|err| format_hyper_error_chain(&err))?;
            if let Ok(chunk) = frame.into_data() {
                return Ok(Some(chunk));
            }
        },
        DirectUpstreamResponse::BrowserWreq(response) => response
            .chunk()
            .await
            .map_err(|err| format_wreq_upstream_request_error(&err)),
        DirectUpstreamResponse::LocalTunnel(response) => response.next_chunk().await,
    }
}

fn apply_stream_summary_report_context(
    execution: &mut DirectUpstreamStreamExecution,
    report_context: Option<&Value>,
) {
    if let Some(report_context) = report_context.cloned() {
        execution.stream_summary_report_context = report_context;
    }
}
