use std::collections::{BTreeMap, VecDeque};
use std::future::Future;
use std::io::Error as IoError;
use std::pin::Pin;
use std::time::Instant;

use axum::body::{to_bytes, Body, Bytes};
use axum::http::header::{CACHE_CONTROL, CONTENT_ENCODING, CONTENT_LENGTH, CONTENT_TYPE};
use axum::http::{HeaderName, HeaderValue, Response, StatusCode};
use serde_json::{json, Value};
use tokio::sync::mpsc;

use crate::api::constants::{
    CONTROL_CANDIDATE_ID_HEADER, EXECUTION_PATH_LOCAL_EXECUTION_RUNTIME_MISS,
};
use crate::api::control::GatewayControlDecision;
use crate::api::response::{
    attach_control_metadata_headers, build_client_response_from_parts_with_mutator,
};
use crate::execution::executor::candidate_loop::{
    execute_stream_attempt_source_with_transfer_tracker, execute_sync_attempt_source,
    execute_sync_attempt_source_with_transfer_tracker,
    execute_sync_plan_and_reports_with_transfer_tracker, ProviderTransferTracker,
};
use crate::execution::executor::{
    record_failed_usage_for_exhausted_request, LocalExecutionExhaustion,
    LocalExecutionRequestOutcome,
};
use crate::execution::runtime::sync::{
    build_openai_image_sync_json_whitespace_heartbeat_stream,
    build_sync_json_whitespace_heartbeat_stream,
};
use crate::execution::serving::api::{
    build_core_error_body_for_client_format,
    build_local_gemini_files_stream_attempt_source_for_kind,
    build_local_gemini_files_sync_attempt_source_for_kind,
    build_local_image_stream_attempt_source_for_kind,
    build_local_image_sync_attempt_source_for_kind,
    build_local_openai_chat_stream_attempt_source_for_kind,
    build_local_openai_chat_stream_plan_and_reports_for_kind,
    build_local_openai_chat_sync_attempt_source_for_kind,
    build_local_openai_chat_sync_plan_and_reports_for_kind,
    build_local_openai_responses_stream_attempt_source_for_kind,
    build_local_openai_responses_stream_plan_and_reports_for_kind,
    build_local_openai_responses_sync_attempt_source_for_kind,
    build_local_openai_responses_sync_plan_and_reports_for_kind,
    build_local_same_format_stream_attempt_source, build_local_same_format_stream_plan_and_reports,
    build_local_same_format_sync_attempt_source, build_local_same_format_sync_plan_and_reports,
    build_local_video_sync_attempt_source_for_kind, build_standard_family_stream_attempt_source,
    build_standard_family_sync_attempt_source, parse_direct_request_body,
    resolve_claude_stream_spec, resolve_claude_sync_spec, resolve_gemini_stream_spec,
    resolve_gemini_sync_spec, resolve_local_same_format_stream_spec,
    resolve_local_same_format_sync_spec, set_local_openai_chat_execution_exhausted_diagnostic,
    set_local_openai_image_execution_exhausted_diagnostic, AiStreamAttempt, AiSyncAttempt,
    LocalCoreSyncErrorKind, LocalStandardSpec, EXECUTION_RUNTIME_STREAM_DECISION_ACTION,
    EXECUTION_RUNTIME_SYNC_DECISION_ACTION,
};
use crate::execution::serving::LocalExecutionAttemptSource;
use crate::observability::request_diagnostics::{
    current_request_diagnostics, scope_request_diagnostics_with,
};
use crate::observability::stage_metrics::observe_gateway_stage_ms;
use crate::{AiExecutionDecision, AppState, GatewayError};

const OPENAI_IMAGE_SYNC_HEARTBEAT_INTERNAL_ERROR_STATUS: u16 = 502;
const OPENAI_IMAGE_SYNC_HEARTBEAT_EXHAUSTED_STATUS: u16 = 503;
const OPENAI_IMAGE_SYNC_HEARTBEAT_ERROR_MESSAGE_LIMIT: usize = 4096;
const STANDARD_TEXT_SYNC_HEARTBEAT_INTERNAL_ERROR_STATUS: u16 = 502;
const STANDARD_TEXT_SYNC_HEARTBEAT_EXHAUSTED_STATUS: u16 = 503;
const STANDARD_TEXT_SYNC_HEARTBEAT_ERROR_MESSAGE_LIMIT: usize = 4096;

pub(crate) async fn maybe_execute_sync_local_path(
    state: &AppState,
    parts: &http::request::Parts,
    body_bytes: &axum::body::Bytes,
    trace_id: &str,
    decision: &GatewayControlDecision,
) -> Result<LocalExecutionRequestOutcome, GatewayError> {
    super::maybe_execute_via_sync_decision_path(state, parts, body_bytes, trace_id, decision).await
}

pub(crate) async fn maybe_execute_stream_local_path(
    state: &AppState,
    parts: &http::request::Parts,
    body_bytes: &axum::body::Bytes,
    trace_id: &str,
    decision: &GatewayControlDecision,
) -> Result<LocalExecutionRequestOutcome, GatewayError> {
    super::maybe_execute_via_stream_decision_path(state, parts, body_bytes, trace_id, decision)
        .await
}

pub(crate) async fn maybe_execute_sync_via_local_decision(
    state: &AppState,
    parts: &http::request::Parts,
    trace_id: &str,
    decision: &GatewayControlDecision,
    body_json: &serde_json::Value,
    plan_kind: &str,
    transfer_tracker: &ProviderTransferTracker,
) -> Result<LocalExecutionRequestOutcome, GatewayError> {
    let Some((attempt_source, candidate_count)) =
        build_local_openai_chat_sync_attempt_source_for_kind(
            state, parts, trace_id, decision, body_json, plan_kind,
        )
        .await?
    else {
        return Ok(LocalExecutionRequestOutcome::NoPath);
    };

    if standard_text_sync_heartbeat_should_wrap(
        plan_kind,
        attempt_source.routing_execution_policy(),
    ) {
        let parts_for_task = parts.clone();
        let body_json_for_task = body_json.clone();
        let transfer_tracker_for_task = transfer_tracker.clone();
        return Ok(LocalExecutionRequestOutcome::responded(
            build_standard_text_sync_heartbeat_shell_response(
                state.clone(),
                parts_for_task,
                trace_id.to_string(),
                decision.clone(),
                plan_kind.to_string(),
                move |state, parts, trace_id, decision, plan_kind, started_at| async move {
                    let Some((attempt_source, candidate_count)) =
                        build_local_openai_chat_sync_attempt_source_for_kind(
                            &state,
                            &parts,
                            trace_id.as_str(),
                            &decision,
                            &body_json_for_task,
                            plan_kind.as_str(),
                        )
                        .await?
                    else {
                        return Ok(LocalExecutionRequestOutcome::NoPath);
                    };

                    let outcome =
                        execute_sync_attempt_source_with_transfer_tracker::<AiSyncAttempt, _>(
                            &state,
                            &parts,
                            trace_id.as_str(),
                            &decision,
                            plan_kind.as_str(),
                            attempt_source,
                            &transfer_tracker_for_task,
                        )
                        .await?;
                    match outcome {
                        LocalExecutionRequestOutcome::Exhausted(exhaustion) => {
                            set_local_openai_chat_execution_exhausted_diagnostic(
                                &state,
                                trace_id.as_str(),
                                &decision,
                                plan_kind.as_str(),
                                &body_json_for_task,
                                candidate_count,
                            );
                            record_standard_text_sync_heartbeat_exhaustion(
                                &state,
                                exhaustion,
                                &started_at,
                            )
                            .await;
                            Ok(LocalExecutionRequestOutcome::NoPath)
                        }
                        outcome => Ok(outcome),
                    }
                },
            )?,
        ));
    }

    let outcome = execute_sync_attempt_source_with_transfer_tracker::<AiSyncAttempt, _>(
        state,
        parts,
        trace_id,
        decision,
        plan_kind,
        attempt_source,
        transfer_tracker,
    )
    .await?;

    if let LocalExecutionRequestOutcome::Exhausted(_) = &outcome {
        set_local_openai_chat_execution_exhausted_diagnostic(
            state,
            trace_id,
            decision,
            plan_kind,
            body_json,
            candidate_count,
        );
    }

    Ok(outcome)
}

pub(crate) async fn maybe_execute_stream_via_local_decision(
    state: &AppState,
    parts: &http::request::Parts,
    trace_id: &str,
    decision: &GatewayControlDecision,
    body_json: &serde_json::Value,
    plan_kind: &str,
    transfer_tracker: &ProviderTransferTracker,
) -> Result<LocalExecutionRequestOutcome, GatewayError> {
    let attempt_source_started_at = std::time::Instant::now();
    let attempt_source = build_local_openai_chat_stream_attempt_source_for_kind(
        state, parts, trace_id, decision, body_json, plan_kind,
    )
    .await;
    observe_gateway_stage_ms(
        "stream_openai_chat_attempt_source_init",
        attempt_source_started_at.elapsed().as_millis() as u64,
    );
    let Some((attempt_source, candidate_count)) = attempt_source? else {
        return Ok(LocalExecutionRequestOutcome::NoPath);
    };

    let attempt_source_execute_started_at = std::time::Instant::now();
    let outcome = execute_stream_attempt_source_with_transfer_tracker::<AiStreamAttempt, _>(
        state,
        trace_id,
        decision,
        plan_kind,
        attempt_source,
        transfer_tracker,
    )
    .await;
    observe_gateway_stage_ms(
        "stream_openai_chat_attempt_source_execute",
        attempt_source_execute_started_at.elapsed().as_millis() as u64,
    );
    let outcome = outcome?;

    if let LocalExecutionRequestOutcome::Exhausted(_) = &outcome {
        set_local_openai_chat_execution_exhausted_diagnostic(
            state,
            trace_id,
            decision,
            plan_kind,
            body_json,
            candidate_count,
        );
    }

    Ok(outcome)
}

pub(crate) async fn maybe_execute_sync_via_local_openai_responses_decision(
    state: &AppState,
    parts: &http::request::Parts,
    trace_id: &str,
    decision: &GatewayControlDecision,
    body_json: &serde_json::Value,
    plan_kind: &str,
    transfer_tracker: &ProviderTransferTracker,
) -> Result<LocalExecutionRequestOutcome, GatewayError> {
    let Some((attempt_source, _candidate_count)) =
        build_local_openai_responses_sync_attempt_source_for_kind(
            state, parts, trace_id, decision, body_json, plan_kind,
        )
        .await?
    else {
        return Ok(LocalExecutionRequestOutcome::NoPath);
    };

    if standard_text_sync_heartbeat_should_wrap(
        plan_kind,
        attempt_source.routing_execution_policy(),
    ) {
        let parts_for_task = parts.clone();
        let body_json_for_task = body_json.clone();
        let transfer_tracker_for_task = transfer_tracker.clone();
        return Ok(LocalExecutionRequestOutcome::responded(
            build_standard_text_sync_heartbeat_shell_response(
                state.clone(),
                parts_for_task,
                trace_id.to_string(),
                decision.clone(),
                plan_kind.to_string(),
                move |state, parts, trace_id, decision, plan_kind, started_at| async move {
                    let Some((attempt_source, _candidate_count)) =
                        build_local_openai_responses_sync_attempt_source_for_kind(
                            &state,
                            &parts,
                            trace_id.as_str(),
                            &decision,
                            &body_json_for_task,
                            plan_kind.as_str(),
                        )
                        .await?
                    else {
                        return Ok(LocalExecutionRequestOutcome::NoPath);
                    };

                    let outcome =
                        execute_sync_attempt_source_with_transfer_tracker::<AiSyncAttempt, _>(
                            &state,
                            &parts,
                            trace_id.as_str(),
                            &decision,
                            plan_kind.as_str(),
                            attempt_source,
                            &transfer_tracker_for_task,
                        )
                        .await?;
                    match outcome {
                        LocalExecutionRequestOutcome::Exhausted(exhaustion) => {
                            record_standard_text_sync_heartbeat_exhaustion(
                                &state,
                                exhaustion,
                                &started_at,
                            )
                            .await;
                            Ok(LocalExecutionRequestOutcome::NoPath)
                        }
                        outcome => Ok(outcome),
                    }
                },
            )?,
        ));
    }

    execute_sync_attempt_source_with_transfer_tracker::<AiSyncAttempt, _>(
        state,
        parts,
        trace_id,
        decision,
        plan_kind,
        attempt_source,
        transfer_tracker,
    )
    .await
}

pub(crate) async fn maybe_execute_stream_via_local_openai_responses_decision(
    state: &AppState,
    parts: &http::request::Parts,
    trace_id: &str,
    decision: &GatewayControlDecision,
    body_json: &serde_json::Value,
    plan_kind: &str,
    transfer_tracker: &ProviderTransferTracker,
) -> Result<LocalExecutionRequestOutcome, GatewayError> {
    let Some((attempt_source, _candidate_count)) =
        build_local_openai_responses_stream_attempt_source_for_kind(
            state, parts, trace_id, decision, body_json, plan_kind,
        )
        .await?
    else {
        return Ok(LocalExecutionRequestOutcome::NoPath);
    };

    execute_stream_attempt_source_with_transfer_tracker::<AiStreamAttempt, _>(
        state,
        trace_id,
        decision,
        plan_kind,
        attempt_source,
        transfer_tracker,
    )
    .await
}

pub(crate) async fn maybe_execute_sync_via_standard_family_decision(
    state: &AppState,
    parts: &http::request::Parts,
    trace_id: &str,
    decision: &GatewayControlDecision,
    body_json: &serde_json::Value,
    plan_kind: &str,
    resolve_sync_spec: fn(&str) -> Option<LocalStandardSpec>,
    transfer_tracker: &ProviderTransferTracker,
) -> Result<LocalExecutionRequestOutcome, GatewayError> {
    let Some(spec) = resolve_sync_spec(plan_kind) else {
        return Ok(LocalExecutionRequestOutcome::NoPath);
    };

    let Some((attempt_source, _candidate_count)) = build_standard_family_sync_attempt_source(
        state, parts, trace_id, decision, body_json, spec,
    )
    .await?
    else {
        return Ok(LocalExecutionRequestOutcome::NoPath);
    };

    if standard_text_sync_heartbeat_should_wrap(
        plan_kind,
        attempt_source.routing_execution_policy(),
    ) {
        let parts_for_task = parts.clone();
        let body_json_for_task = body_json.clone();
        let transfer_tracker_for_task = transfer_tracker.clone();
        return Ok(LocalExecutionRequestOutcome::responded(
            build_standard_text_sync_heartbeat_shell_response(
                state.clone(),
                parts_for_task,
                trace_id.to_string(),
                decision.clone(),
                plan_kind.to_string(),
                move |state, parts, trace_id, decision, plan_kind, started_at| async move {
                    let Some((attempt_source, _candidate_count)) =
                        build_standard_family_sync_attempt_source(
                            &state,
                            &parts,
                            trace_id.as_str(),
                            &decision,
                            &body_json_for_task,
                            spec,
                        )
                        .await?
                    else {
                        return Ok(LocalExecutionRequestOutcome::NoPath);
                    };

                    let outcome =
                        execute_sync_attempt_source_with_transfer_tracker::<AiSyncAttempt, _>(
                            &state,
                            &parts,
                            trace_id.as_str(),
                            &decision,
                            plan_kind.as_str(),
                            attempt_source,
                            &transfer_tracker_for_task,
                        )
                        .await?;
                    match outcome {
                        LocalExecutionRequestOutcome::Exhausted(exhaustion) => {
                            record_standard_text_sync_heartbeat_exhaustion(
                                &state,
                                exhaustion,
                                &started_at,
                            )
                            .await;
                            Ok(LocalExecutionRequestOutcome::NoPath)
                        }
                        outcome => Ok(outcome),
                    }
                },
            )?,
        ));
    }

    execute_sync_attempt_source_with_transfer_tracker::<AiSyncAttempt, _>(
        state,
        parts,
        trace_id,
        decision,
        plan_kind,
        attempt_source,
        transfer_tracker,
    )
    .await
}

pub(crate) async fn maybe_execute_stream_via_standard_family_decision(
    state: &AppState,
    parts: &http::request::Parts,
    trace_id: &str,
    decision: &GatewayControlDecision,
    body_json: &serde_json::Value,
    plan_kind: &str,
    resolve_stream_spec: fn(&str) -> Option<LocalStandardSpec>,
    transfer_tracker: &ProviderTransferTracker,
) -> Result<LocalExecutionRequestOutcome, GatewayError> {
    let Some(spec) = resolve_stream_spec(plan_kind) else {
        return Ok(LocalExecutionRequestOutcome::NoPath);
    };

    let Some((attempt_source, _candidate_count)) = build_standard_family_stream_attempt_source(
        state, parts, trace_id, decision, body_json, spec,
    )
    .await?
    else {
        return Ok(LocalExecutionRequestOutcome::NoPath);
    };

    execute_stream_attempt_source_with_transfer_tracker::<AiStreamAttempt, _>(
        state,
        trace_id,
        decision,
        plan_kind,
        attempt_source,
        transfer_tracker,
    )
    .await
}

pub(crate) async fn maybe_execute_sync_via_local_standard_decision(
    state: &AppState,
    parts: &http::request::Parts,
    trace_id: &str,
    decision: &GatewayControlDecision,
    body_json: &serde_json::Value,
    plan_kind: &str,
    transfer_tracker: &ProviderTransferTracker,
) -> Result<LocalExecutionRequestOutcome, GatewayError> {
    let mut exhausted = None;

    match maybe_execute_sync_via_standard_family_decision(
        state,
        parts,
        trace_id,
        decision,
        body_json,
        plan_kind,
        resolve_claude_sync_spec,
        transfer_tracker,
    )
    .await?
    {
        LocalExecutionRequestOutcome::Responded(response) => {
            return Ok(LocalExecutionRequestOutcome::Responded(response));
        }
        LocalExecutionRequestOutcome::Exhausted(outcome) => exhausted = Some(outcome),
        LocalExecutionRequestOutcome::NoPath => {}
    }

    match maybe_execute_sync_via_standard_family_decision(
        state,
        parts,
        trace_id,
        decision,
        body_json,
        plan_kind,
        resolve_gemini_sync_spec,
        transfer_tracker,
    )
    .await?
    {
        LocalExecutionRequestOutcome::Responded(response) => {
            Ok(LocalExecutionRequestOutcome::Responded(response))
        }
        LocalExecutionRequestOutcome::Exhausted(outcome) => {
            Ok(LocalExecutionRequestOutcome::Exhausted(outcome))
        }
        LocalExecutionRequestOutcome::NoPath => Ok(exhausted
            .map(LocalExecutionRequestOutcome::Exhausted)
            .unwrap_or(LocalExecutionRequestOutcome::NoPath)),
    }
}

pub(crate) async fn maybe_execute_stream_via_local_standard_decision(
    state: &AppState,
    parts: &http::request::Parts,
    trace_id: &str,
    decision: &GatewayControlDecision,
    body_json: &serde_json::Value,
    plan_kind: &str,
    transfer_tracker: &ProviderTransferTracker,
) -> Result<LocalExecutionRequestOutcome, GatewayError> {
    let mut exhausted = None;

    match maybe_execute_stream_via_standard_family_decision(
        state,
        parts,
        trace_id,
        decision,
        body_json,
        plan_kind,
        resolve_claude_stream_spec,
        transfer_tracker,
    )
    .await?
    {
        LocalExecutionRequestOutcome::Responded(response) => {
            return Ok(LocalExecutionRequestOutcome::Responded(response));
        }
        LocalExecutionRequestOutcome::Exhausted(outcome) => exhausted = Some(outcome),
        LocalExecutionRequestOutcome::NoPath => {}
    }

    match maybe_execute_stream_via_standard_family_decision(
        state,
        parts,
        trace_id,
        decision,
        body_json,
        plan_kind,
        resolve_gemini_stream_spec,
        transfer_tracker,
    )
    .await?
    {
        LocalExecutionRequestOutcome::Responded(response) => {
            Ok(LocalExecutionRequestOutcome::Responded(response))
        }
        LocalExecutionRequestOutcome::Exhausted(outcome) => {
            Ok(LocalExecutionRequestOutcome::Exhausted(outcome))
        }
        LocalExecutionRequestOutcome::NoPath => Ok(exhausted
            .map(LocalExecutionRequestOutcome::Exhausted)
            .unwrap_or(LocalExecutionRequestOutcome::NoPath)),
    }
}

pub(crate) async fn maybe_execute_sync_via_local_same_format_provider_decision(
    state: &AppState,
    parts: &http::request::Parts,
    trace_id: &str,
    decision: &GatewayControlDecision,
    body_json: &serde_json::Value,
    plan_kind: &str,
    transfer_tracker: &ProviderTransferTracker,
) -> Result<LocalExecutionRequestOutcome, GatewayError> {
    let Some(spec) = resolve_local_same_format_sync_spec(plan_kind) else {
        return Ok(LocalExecutionRequestOutcome::NoPath);
    };

    let Some((attempt_source, _candidate_count)) = build_local_same_format_sync_attempt_source(
        state, parts, trace_id, decision, body_json, spec,
    )
    .await?
    else {
        return Ok(LocalExecutionRequestOutcome::NoPath);
    };

    if standard_text_sync_heartbeat_should_wrap(
        plan_kind,
        attempt_source.routing_execution_policy(),
    ) {
        let parts_for_task = parts.clone();
        let body_json_for_task = body_json.clone();
        let transfer_tracker_for_task = transfer_tracker.clone();
        return Ok(LocalExecutionRequestOutcome::responded(
            build_standard_text_sync_heartbeat_shell_response(
                state.clone(),
                parts_for_task,
                trace_id.to_string(),
                decision.clone(),
                plan_kind.to_string(),
                move |state, parts, trace_id, decision, plan_kind, started_at| async move {
                    let Some((attempt_source, _candidate_count)) =
                        build_local_same_format_sync_attempt_source(
                            &state,
                            &parts,
                            trace_id.as_str(),
                            &decision,
                            &body_json_for_task,
                            spec,
                        )
                        .await?
                    else {
                        return Ok(LocalExecutionRequestOutcome::NoPath);
                    };

                    let outcome =
                        execute_sync_attempt_source_with_transfer_tracker::<AiSyncAttempt, _>(
                            &state,
                            &parts,
                            trace_id.as_str(),
                            &decision,
                            plan_kind.as_str(),
                            attempt_source,
                            &transfer_tracker_for_task,
                        )
                        .await?;
                    match outcome {
                        LocalExecutionRequestOutcome::Exhausted(exhaustion) => {
                            record_standard_text_sync_heartbeat_exhaustion(
                                &state,
                                exhaustion,
                                &started_at,
                            )
                            .await;
                            Ok(LocalExecutionRequestOutcome::NoPath)
                        }
                        outcome => Ok(outcome),
                    }
                },
            )?,
        ));
    }

    execute_sync_attempt_source_with_transfer_tracker::<AiSyncAttempt, _>(
        state,
        parts,
        trace_id,
        decision,
        plan_kind,
        attempt_source,
        transfer_tracker,
    )
    .await
}

pub(crate) async fn maybe_execute_stream_via_local_same_format_provider_decision(
    state: &AppState,
    parts: &http::request::Parts,
    trace_id: &str,
    decision: &GatewayControlDecision,
    body_json: &serde_json::Value,
    plan_kind: &str,
    transfer_tracker: &ProviderTransferTracker,
) -> Result<LocalExecutionRequestOutcome, GatewayError> {
    let Some(spec) = resolve_local_same_format_stream_spec(plan_kind) else {
        return Ok(LocalExecutionRequestOutcome::NoPath);
    };

    let Some((attempt_source, _candidate_count)) = build_local_same_format_stream_attempt_source(
        state, parts, trace_id, decision, body_json, spec,
    )
    .await?
    else {
        return Ok(LocalExecutionRequestOutcome::NoPath);
    };

    execute_stream_attempt_source_with_transfer_tracker::<AiStreamAttempt, _>(
        state,
        trace_id,
        decision,
        plan_kind,
        attempt_source,
        transfer_tracker,
    )
    .await
}

pub(crate) async fn maybe_execute_sync_via_local_gemini_files_decision(
    state: &AppState,
    parts: &http::request::Parts,
    body_json: &serde_json::Value,
    body_base64: Option<&str>,
    body_is_empty: bool,
    trace_id: &str,
    decision: &GatewayControlDecision,
    plan_kind: &str,
    transfer_tracker: &ProviderTransferTracker,
) -> Result<LocalExecutionRequestOutcome, GatewayError> {
    let Some((attempt_source, _candidate_count)) =
        build_local_gemini_files_sync_attempt_source_for_kind(
            state,
            parts,
            body_json,
            body_base64,
            body_is_empty,
            trace_id,
            decision,
            plan_kind,
        )
        .await?
    else {
        return Ok(LocalExecutionRequestOutcome::NoPath);
    };

    execute_sync_attempt_source_with_transfer_tracker::<AiSyncAttempt, _>(
        state,
        parts,
        trace_id,
        decision,
        plan_kind,
        attempt_source,
        transfer_tracker,
    )
    .await
}

fn standard_text_sync_heartbeat_applies_to_plan_kind(plan_kind: &str) -> bool {
    matches!(
        plan_kind,
        "openai_chat_sync"
            | "openai_responses_sync"
            | "openai_responses_compact_sync"
            | "claude_chat_sync"
            | "claude_cli_sync"
            | "gemini_chat_sync"
            | "gemini_cli_sync"
    )
}

fn standard_text_sync_heartbeat_should_wrap(
    plan_kind: &str,
    execution_policy: Option<aether_scheduling_routing::RoutingExecutionPolicy>,
) -> bool {
    standard_text_sync_heartbeat_applies_to_plan_kind(plan_kind)
        && execution_policy.is_some_and(|policy| policy.enable_cf_heartbeat)
}

fn standard_text_sync_heartbeat_client_api_format_for_plan_kind(plan_kind: &str) -> &'static str {
    match plan_kind {
        "openai_responses_sync" => "openai:responses",
        "openai_responses_compact_sync" => "openai:responses:compact",
        "claude_chat_sync" | "claude_cli_sync" => "claude:messages",
        "gemini_chat_sync" | "gemini_cli_sync" => "gemini:generate_content",
        _ => "openai:chat",
    }
}

fn build_standard_text_sync_heartbeat_shell_response<F, Fut>(
    state: AppState,
    parts: http::request::Parts,
    trace_id: String,
    decision: GatewayControlDecision,
    plan_kind: String,
    execute: F,
) -> Result<Response<Body>, GatewayError>
where
    F: FnOnce(
            AppState,
            http::request::Parts,
            String,
            GatewayControlDecision,
            String,
            Instant,
        ) -> Fut
        + Send
        + 'static,
    Fut: std::future::Future<Output = Result<LocalExecutionRequestOutcome, GatewayError>>
        + Send
        + 'static,
{
    let request_id = (!trace_id.trim().is_empty()).then(|| trace_id.clone());
    let client_api_format =
        standard_text_sync_heartbeat_client_api_format_for_plan_kind(plan_kind.as_str())
            .to_string();
    let redaction_slot = parts
        .extensions
        .get::<crate::privacy::RedactionSessionSlot>()
        .cloned();
    let trace_id_for_response = trace_id.clone();
    let decision_for_response = decision.clone();
    let started_at = Instant::now();
    let (tx, rx) = mpsc::channel::<Result<Bytes, IoError>>(1);
    let request_diagnostics = current_request_diagnostics();
    let cancel_on_disconnect = crate::execution::lifecycle::cancel_on_client_disconnect();

    tokio::spawn(async move {
        scope_request_diagnostics_with(request_diagnostics, async move {
            let completion = standard_text_sync_heartbeat_final_bytes(
                client_api_format.as_str(),
                redaction_slot.as_ref(),
                tokio::select! {
                    biased;
                    _ = tx.closed(), if cancel_on_disconnect => return,
                    result = execute(state, parts, trace_id, decision, plan_kind, started_at) => result,
                },
            );
            let bytes = completion.await;
            let _ = tx.send(Ok(Bytes::from(bytes))).await;
        })
        .await;
    });

    let headers = BTreeMap::from([(
        CONTENT_TYPE.as_str().to_string(),
        "application/json".to_string(),
    )]);
    let response = build_client_response_from_parts_with_mutator(
        StatusCode::OK.as_u16(),
        &headers,
        Body::from_stream(build_sync_json_whitespace_heartbeat_stream(rx)),
        trace_id_for_response.as_str(),
        Some(&decision_for_response),
        |headers| {
            headers.remove(CONTENT_LENGTH);
            headers.remove(CONTENT_ENCODING);
            headers.insert(
                CACHE_CONTROL,
                HeaderValue::from_static("no-cache, no-transform"),
            );
            headers.insert(
                HeaderName::from_static("x-accel-buffering"),
                HeaderValue::from_static("no"),
            );
            Ok(())
        },
    )?;
    attach_control_metadata_headers(response, request_id.as_deref(), None)
}

async fn record_standard_text_sync_heartbeat_exhaustion(
    state: &AppState,
    exhaustion: LocalExecutionExhaustion,
    started_at: &Instant,
) {
    record_failed_usage_for_exhausted_request(
        state,
        exhaustion,
        started_at,
        "Standard text sync heartbeat exhausted all local candidates",
        EXECUTION_PATH_LOCAL_EXECUTION_RUNTIME_MISS,
        None,
    )
    .await;
}

async fn standard_text_sync_heartbeat_final_bytes(
    client_api_format: &str,
    redaction_slot: Option<&crate::privacy::RedactionSessionSlot>,
    result: Result<LocalExecutionRequestOutcome, GatewayError>,
) -> Vec<u8> {
    match result {
        Ok(LocalExecutionRequestOutcome::Responded(response)) => {
            standard_text_sync_heartbeat_response_body_bytes(
                client_api_format,
                redaction_slot,
                response,
            )
            .await
        }
        Ok(LocalExecutionRequestOutcome::Exhausted(_))
        | Ok(LocalExecutionRequestOutcome::NoPath) => standard_text_sync_heartbeat_error_body(
            client_api_format,
            STANDARD_TEXT_SYNC_HEARTBEAT_EXHAUSTED_STATUS,
            "standard text sync exhausted all local candidates",
        ),
        Err(_err) => standard_text_sync_heartbeat_error_body(
            client_api_format,
            STANDARD_TEXT_SYNC_HEARTBEAT_INTERNAL_ERROR_STATUS,
            "internal gateway error while executing request",
        ),
    }
}

async fn standard_text_sync_heartbeat_response_body_bytes(
    client_api_format: &str,
    redaction_slot: Option<&crate::privacy::RedactionSessionSlot>,
    response: Response<Body>,
) -> Vec<u8> {
    let status_code = response.status().as_u16();
    let (parts, body) = response.into_parts();
    match to_bytes(
        body,
        crate::api::headers::max_internal_buffered_body_bytes(),
    )
    .await
    {
        Ok(bytes) => {
            let body = match standard_text_sync_heartbeat_restore_response_body(
                redaction_slot,
                &parts.headers,
                bytes.as_ref(),
            ) {
                Ok(body) => body,
                Err(_err) => {
                    return standard_text_sync_heartbeat_error_body(
                        client_api_format,
                        STANDARD_TEXT_SYNC_HEARTBEAT_INTERNAL_ERROR_STATUS,
                        "internal gateway error while restoring response",
                    );
                }
            };
            if (200..300).contains(&status_code) && !body.is_empty() {
                return body;
            }
            if !(200..300).contains(&status_code) {
                return standard_text_sync_heartbeat_error_body_from_response(
                    client_api_format,
                    status_code,
                    body.as_ref(),
                );
            }
            standard_text_sync_heartbeat_error_body(
                client_api_format,
                STANDARD_TEXT_SYNC_HEARTBEAT_INTERNAL_ERROR_STATUS,
                "empty standard text sync response",
            )
        }
        Err(_err) => standard_text_sync_heartbeat_error_body(
            client_api_format,
            STANDARD_TEXT_SYNC_HEARTBEAT_INTERNAL_ERROR_STATUS,
            "internal gateway error while reading response",
        ),
    }
}

fn standard_text_sync_heartbeat_restore_response_body(
    redaction_slot: Option<&crate::privacy::RedactionSessionSlot>,
    headers: &http::HeaderMap,
    body: &[u8],
) -> Result<Vec<u8>, GatewayError> {
    let Some(redaction_slot) = redaction_slot else {
        return Ok(body.to_vec());
    };
    let candidate_id = headers
        .get(CONTROL_CANDIDATE_ID_HEADER)
        .and_then(|value| value.to_str().ok())
        .map(str::trim)
        .filter(|value| !value.is_empty());
    let Some(session) = redaction_slot.take_for_candidate(candidate_id) else {
        return Ok(body.to_vec());
    };
    let mut header_values = headers
        .iter()
        .map(|(name, value)| {
            (
                name.as_str().to_string(),
                value.to_str().unwrap_or_default().to_string(),
            )
        })
        .collect::<BTreeMap<_, _>>();
    crate::privacy::restore_sync_response_body(&mut header_values, body, &session)
        .map(|restored| restored.body)
}

fn standard_text_sync_heartbeat_error_body_from_response(
    client_api_format: &str,
    status_code: u16,
    body: &[u8],
) -> Vec<u8> {
    if let Ok(mut value) = serde_json::from_slice::<Value>(body) {
        if standard_text_sync_heartbeat_insert_upstream_status(&mut value, status_code) {
            return serde_json::to_vec(&value).unwrap_or_else(|_| {
                standard_text_sync_heartbeat_error_body(
                    client_api_format,
                    status_code,
                    &format!("upstream returned status {status_code}"),
                )
            });
        }
    }

    let message = standard_text_sync_heartbeat_error_message_from_body(status_code, body);
    standard_text_sync_heartbeat_error_body(client_api_format, status_code, message.as_str())
}

fn standard_text_sync_heartbeat_insert_upstream_status(
    value: &mut Value,
    status_code: u16,
) -> bool {
    let Some(error) = value.get_mut("error").and_then(Value::as_object_mut) else {
        return false;
    };
    error.insert("upstream_status".to_string(), Value::from(status_code));
    error
        .entry("message".to_string())
        .or_insert_with(|| Value::String(format!("upstream returned status {status_code}")));
    true
}

fn standard_text_sync_heartbeat_error_message_from_body(status_code: u16, body: &[u8]) -> String {
    let text = String::from_utf8_lossy(body).trim().to_string();
    if text.is_empty() {
        return format!("upstream returned status {status_code}");
    }
    text.chars()
        .take(STANDARD_TEXT_SYNC_HEARTBEAT_ERROR_MESSAGE_LIMIT)
        .collect()
}

fn standard_text_sync_heartbeat_error_body(
    client_api_format: &str,
    status_code: u16,
    message: &str,
) -> Vec<u8> {
    let mut body = build_core_error_body_for_client_format(
        client_api_format,
        message,
        Some("upstream_error"),
        standard_text_sync_heartbeat_error_kind(status_code),
    )
    .unwrap_or_else(|| {
        json!({
            "error": {
                "type": "upstream_error",
                "message": message,
                "code": status_code,
            }
        })
    });
    if !standard_text_sync_heartbeat_insert_upstream_status(&mut body, status_code) {
        body = json!({
            "error": {
                "type": "upstream_error",
                "message": message,
                "code": status_code,
                "upstream_status": status_code,
            }
        });
    }
    serde_json::to_vec(&body).unwrap_or_else(|_| {
        format!(
            "{{\"error\":{{\"type\":\"upstream_error\",\"code\":{status_code},\"upstream_status\":{status_code}}}}}"
        )
        .into_bytes()
    })
}

fn standard_text_sync_heartbeat_error_kind(status_code: u16) -> LocalCoreSyncErrorKind {
    match status_code {
        400 => LocalCoreSyncErrorKind::InvalidRequest,
        401 => LocalCoreSyncErrorKind::Authentication,
        403 => LocalCoreSyncErrorKind::PermissionDenied,
        404 => LocalCoreSyncErrorKind::NotFound,
        413 => LocalCoreSyncErrorKind::RequestTooLarge,
        429 => LocalCoreSyncErrorKind::RateLimit,
        503 => LocalCoreSyncErrorKind::Overloaded,
        _ => LocalCoreSyncErrorKind::ServerError,
    }
}

fn build_openai_image_sync_heartbeat_shell_response(
    state: AppState,
    request_path: String,
    trace_id: String,
    decision: GatewayControlDecision,
    plan_kind: String,
    attempts: Vec<AiSyncAttempt>,
    transfer_tracker: ProviderTransferTracker,
) -> Result<Response<Body>, GatewayError> {
    let request_id = attempts
        .first()
        .map(|attempt| attempt.plan.request_id.clone())
        .filter(|value| !value.trim().is_empty());
    let trace_id_for_response = trace_id.clone();
    let decision_for_response = decision.clone();
    let started_at = Instant::now();
    let (tx, rx) = mpsc::channel::<Result<Bytes, IoError>>(1);
    let request_diagnostics = current_request_diagnostics();
    let cancel_on_disconnect = crate::execution::lifecycle::cancel_on_client_disconnect();

    tokio::spawn(async move {
        scope_request_diagnostics_with(request_diagnostics, async move {
            let execution = execute_openai_image_sync_heartbeat_attempts(
                state,
                request_path,
                trace_id,
                decision,
                plan_kind,
                attempts,
                transfer_tracker,
                started_at,
            );
            let outcome = tokio::select! {
                biased;
                _ = tx.closed(), if cancel_on_disconnect => return,
                result = execution => result,
            };
            let bytes = openai_image_sync_heartbeat_final_bytes(outcome).await;
            let _ = tx.send(Ok(Bytes::from(bytes))).await;
        })
        .await;
    });

    let headers = BTreeMap::from([(
        CONTENT_TYPE.as_str().to_string(),
        "application/json".to_string(),
    )]);
    let response = build_client_response_from_parts_with_mutator(
        StatusCode::OK.as_u16(),
        &headers,
        Body::from_stream(build_openai_image_sync_json_whitespace_heartbeat_stream(rx)),
        trace_id_for_response.as_str(),
        Some(&decision_for_response),
        |headers| {
            headers.remove(CONTENT_LENGTH);
            headers.remove(CONTENT_ENCODING);
            headers.insert(
                CACHE_CONTROL,
                HeaderValue::from_static("no-cache, no-transform"),
            );
            headers.insert(
                HeaderName::from_static("x-accel-buffering"),
                HeaderValue::from_static("no"),
            );
            Ok(())
        },
    )?;
    attach_control_metadata_headers(response, request_id.as_deref(), None)
}

async fn execute_openai_image_sync_heartbeat_attempts(
    state: AppState,
    request_path: String,
    trace_id: String,
    decision: GatewayControlDecision,
    plan_kind: String,
    attempts: Vec<AiSyncAttempt>,
    transfer_tracker: ProviderTransferTracker,
    started_at: Instant,
) -> Result<LocalExecutionRequestOutcome, GatewayError> {
    let (parts, _) = http::Request::builder()
        .uri(request_path.as_str())
        .body(())
        .map_err(|err| GatewayError::Internal(err.to_string()))?
        .into_parts();
    match execute_sync_plan_and_reports_with_transfer_tracker(
        &state,
        &parts,
        trace_id.as_str(),
        &decision,
        plan_kind.as_str(),
        attempts,
        &transfer_tracker,
    )
    .await?
    {
        LocalExecutionRequestOutcome::Exhausted(exhaustion) => {
            record_failed_usage_for_exhausted_request(
                &state,
                exhaustion,
                &started_at,
                "OpenAI image sync heartbeat exhausted all local candidates",
                EXECUTION_PATH_LOCAL_EXECUTION_RUNTIME_MISS,
                None,
            )
            .await;
            Ok(LocalExecutionRequestOutcome::NoPath)
        }
        outcome => Ok(outcome),
    }
}

async fn openai_image_sync_heartbeat_final_bytes(
    result: Result<LocalExecutionRequestOutcome, GatewayError>,
) -> Vec<u8> {
    match result {
        Ok(LocalExecutionRequestOutcome::Responded(response)) => {
            openai_image_sync_heartbeat_response_body_bytes(response).await
        }
        Ok(LocalExecutionRequestOutcome::Exhausted(_))
        | Ok(LocalExecutionRequestOutcome::NoPath) => openai_image_sync_heartbeat_error_body(
            OPENAI_IMAGE_SYNC_HEARTBEAT_EXHAUSTED_STATUS,
            "OpenAI image sync exhausted all local candidates",
        ),
        Err(_err) => openai_image_sync_heartbeat_error_body(
            OPENAI_IMAGE_SYNC_HEARTBEAT_INTERNAL_ERROR_STATUS,
            "internal gateway error while executing image request",
        ),
    }
}

async fn openai_image_sync_heartbeat_response_body_bytes(response: Response<Body>) -> Vec<u8> {
    let status_code = response.status().as_u16();
    match to_bytes(
        response.into_body(),
        crate::api::headers::max_internal_buffered_body_bytes(),
    )
    .await
    {
        Ok(bytes) if status_code < 400 && !bytes.is_empty() => bytes.to_vec(),
        Ok(bytes) if status_code >= 400 => {
            openai_image_sync_heartbeat_error_body_from_response(status_code, bytes.as_ref())
        }
        Ok(_) => openai_image_sync_heartbeat_error_body(
            OPENAI_IMAGE_SYNC_HEARTBEAT_INTERNAL_ERROR_STATUS,
            "empty sync image response",
        ),
        Err(_err) => openai_image_sync_heartbeat_error_body(
            OPENAI_IMAGE_SYNC_HEARTBEAT_INTERNAL_ERROR_STATUS,
            "internal gateway error while reading image response",
        ),
    }
}

fn openai_image_sync_heartbeat_error_body_from_response(status_code: u16, body: &[u8]) -> Vec<u8> {
    if let Ok(mut value) = serde_json::from_slice::<Value>(body) {
        if let Some(error) = value.get_mut("error").and_then(Value::as_object_mut) {
            error.insert("upstream_status".to_string(), Value::from(status_code));
            error
                .entry("type".to_string())
                .or_insert_with(|| Value::String("upstream_error".to_string()));
            error.entry("message".to_string()).or_insert_with(|| {
                Value::String(format!("upstream returned status {status_code}"))
            });
            return serde_json::to_vec(&value).unwrap_or_else(|_| {
                openai_image_sync_heartbeat_error_body(
                    status_code,
                    &format!("upstream returned status {status_code}"),
                )
            });
        }
    }

    let message = openai_image_sync_heartbeat_error_message_from_body(status_code, body);
    openai_image_sync_heartbeat_error_body(status_code, message.as_str())
}

fn openai_image_sync_heartbeat_error_message_from_body(status_code: u16, body: &[u8]) -> String {
    let text = String::from_utf8_lossy(body).trim().to_string();
    if text.is_empty() {
        return format!("upstream returned status {status_code}");
    }
    text.chars()
        .take(OPENAI_IMAGE_SYNC_HEARTBEAT_ERROR_MESSAGE_LIMIT)
        .collect()
}

fn openai_image_sync_heartbeat_error_body(status_code: u16, message: &str) -> Vec<u8> {
    serde_json::to_vec(&json!({
        "error": {
            "type": "upstream_error",
            "message": message,
            "code": status_code,
            "upstream_status": status_code,
        }
    }))
    .unwrap_or_else(|_| {
        format!(
            "{{\"error\":{{\"type\":\"upstream_error\",\"code\":{status_code},\"upstream_status\":{status_code}}}}}"
        )
        .into_bytes()
    })
}

pub(crate) async fn maybe_execute_sync_via_local_image_decision(
    state: &AppState,
    parts: &http::request::Parts,
    body_json: &serde_json::Value,
    body_base64: Option<&str>,
    trace_id: &str,
    decision: &GatewayControlDecision,
    plan_kind: &str,
    transfer_tracker: &ProviderTransferTracker,
) -> Result<LocalExecutionRequestOutcome, GatewayError> {
    let Some((mut attempt_source, candidate_count)) =
        build_local_image_sync_attempt_source_for_kind(
            state,
            parts,
            body_json,
            body_base64,
            trace_id,
            decision,
            plan_kind,
        )
        .await?
    else {
        return Ok(LocalExecutionRequestOutcome::NoPath);
    };

    if attempt_source
        .routing_execution_policy()
        .is_some_and(|policy| policy.enable_cf_heartbeat)
    {
        let mut attempts = Vec::new();
        while let Some(attempt) = attempt_source.next_execution_attempt().await? {
            attempts.push(attempt);
        }
        return Ok(LocalExecutionRequestOutcome::responded(
            build_openai_image_sync_heartbeat_shell_response(
                state.clone(),
                parts.uri.path().to_string(),
                trace_id.to_string(),
                decision.clone(),
                plan_kind.to_string(),
                attempts,
                transfer_tracker.clone(),
            )?,
        ));
    }

    let outcome = execute_sync_attempt_source_with_transfer_tracker::<AiSyncAttempt, _>(
        state,
        parts,
        trace_id,
        decision,
        plan_kind,
        attempt_source,
        transfer_tracker,
    )
    .await?;

    if let LocalExecutionRequestOutcome::Exhausted(_) = &outcome {
        set_local_openai_image_execution_exhausted_diagnostic(
            state,
            trace_id,
            decision,
            plan_kind,
            body_json,
            candidate_count,
        );
    }

    Ok(outcome)
}

pub(crate) async fn maybe_execute_stream_via_local_gemini_files_decision(
    state: &AppState,
    parts: &http::request::Parts,
    trace_id: &str,
    decision: &GatewayControlDecision,
    plan_kind: &str,
    transfer_tracker: &ProviderTransferTracker,
) -> Result<LocalExecutionRequestOutcome, GatewayError> {
    let Some((attempt_source, _candidate_count)) =
        build_local_gemini_files_stream_attempt_source_for_kind(
            state, parts, trace_id, decision, plan_kind,
        )
        .await?
    else {
        return Ok(LocalExecutionRequestOutcome::NoPath);
    };

    execute_stream_attempt_source_with_transfer_tracker::<AiStreamAttempt, _>(
        state,
        trace_id,
        decision,
        plan_kind,
        attempt_source,
        transfer_tracker,
    )
    .await
}

pub(crate) async fn maybe_execute_stream_via_local_image_decision(
    state: &AppState,
    parts: &http::request::Parts,
    body_json: &serde_json::Value,
    body_base64: Option<&str>,
    trace_id: &str,
    decision: &GatewayControlDecision,
    plan_kind: &str,
    transfer_tracker: &ProviderTransferTracker,
) -> Result<LocalExecutionRequestOutcome, GatewayError> {
    let Some((attempt_source, candidate_count)) = build_local_image_stream_attempt_source_for_kind(
        state,
        parts,
        body_json,
        body_base64,
        trace_id,
        decision,
        plan_kind,
    )
    .await?
    else {
        return Ok(LocalExecutionRequestOutcome::NoPath);
    };

    let outcome = execute_stream_attempt_source_with_transfer_tracker::<AiStreamAttempt, _>(
        state,
        trace_id,
        decision,
        plan_kind,
        attempt_source,
        transfer_tracker,
    )
    .await?;

    if let LocalExecutionRequestOutcome::Exhausted(_) = &outcome {
        set_local_openai_image_execution_exhausted_diagnostic(
            state,
            trace_id,
            decision,
            plan_kind,
            body_json,
            candidate_count,
        );
    }

    Ok(outcome)
}

pub(crate) async fn maybe_execute_sync_via_local_video_decision(
    state: &AppState,
    parts: &http::request::Parts,
    body_json: &serde_json::Value,
    trace_id: &str,
    decision: &GatewayControlDecision,
    plan_kind: &str,
    transfer_tracker: &ProviderTransferTracker,
) -> Result<LocalExecutionRequestOutcome, GatewayError> {
    let Some((attempt_source, _candidate_count)) = build_local_video_sync_attempt_source_for_kind(
        state, parts, body_json, trace_id, decision, plan_kind,
    )
    .await?
    else {
        return Ok(LocalExecutionRequestOutcome::NoPath);
    };

    execute_sync_attempt_source_with_transfer_tracker::<AiSyncAttempt, _>(
        state,
        parts,
        trace_id,
        decision,
        plan_kind,
        attempt_source,
        transfer_tracker,
    )
    .await
}

fn supports_local_video_get(
    parts: &http::request::Parts,
    decision: &GatewayControlDecision,
) -> bool {
    parts.method == http::Method::GET
        && decision.route_kind.as_deref() == Some("video")
        && (crate::background::video_tasks::resolve_video_task_read_lookup_key(
            decision.route_family.as_deref(),
            parts.uri.path(),
        )
        .is_some()
            || (decision.route_family.as_deref() == Some("openai")
                && crate::background::video_tasks::extract_openai_task_id_from_content_path(
                    parts.uri.path(),
                )
                .is_some()))
}

pub(crate) fn maybe_execute_sync_request<'a>(
    state: &'a AppState,
    parts: &'a http::request::Parts,
    body_bytes: &'a axum::body::Bytes,
    trace_id: &'a str,
    decision: Option<&'a GatewayControlDecision>,
) -> Pin<Box<dyn Future<Output = Result<LocalExecutionRequestOutcome, GatewayError>> + Send + 'a>> {
    Box::pin(async move {
        let Some(decision) = decision else {
            return Ok(LocalExecutionRequestOutcome::NoPath);
        };
        #[cfg(not(test))]
        {
            if parts.method != http::Method::POST && !supports_local_video_get(parts, decision) {
                return Ok(LocalExecutionRequestOutcome::NoPath);
            }
            return maybe_execute_sync_local_path(state, parts, body_bytes, trace_id, decision)
                .await;
        }
        #[cfg(test)]
        {
            if state
                .execution_runtime_override_base_url()
                .unwrap_or_default()
                .is_empty()
                && parts.method != http::Method::POST
                && !supports_local_video_get(parts, decision)
            {
                return Ok(LocalExecutionRequestOutcome::NoPath);
            }
            maybe_execute_sync_local_path(state, parts, body_bytes, trace_id, decision).await
        }
    })
}

pub(crate) fn maybe_execute_stream_request<'a>(
    state: &'a AppState,
    parts: &'a http::request::Parts,
    body_bytes: &'a axum::body::Bytes,
    trace_id: &'a str,
    decision: Option<&'a GatewayControlDecision>,
) -> Pin<Box<dyn Future<Output = Result<LocalExecutionRequestOutcome, GatewayError>> + Send + 'a>> {
    Box::pin(async move {
        let Some(decision) = decision else {
            return Ok(LocalExecutionRequestOutcome::NoPath);
        };
        #[cfg(not(test))]
        {
            if parts.method != http::Method::POST && !supports_local_video_get(parts, decision) {
                return Ok(LocalExecutionRequestOutcome::NoPath);
            }
            return maybe_execute_stream_local_path(state, parts, body_bytes, trace_id, decision)
                .await;
        }
        #[cfg(test)]
        {
            if state
                .execution_runtime_override_base_url()
                .unwrap_or_default()
                .is_empty()
                && parts.method != http::Method::POST
                && !supports_local_video_get(parts, decision)
            {
                return Ok(LocalExecutionRequestOutcome::NoPath);
            }
            maybe_execute_stream_local_path(state, parts, body_bytes, trace_id, decision).await
        }
    })
}

pub(crate) fn planner_decision_action(action: &str) -> bool {
    matches!(
        action,
        EXECUTION_RUNTIME_SYNC_DECISION_ACTION | EXECUTION_RUNTIME_STREAM_DECISION_ACTION
    )
}

pub(crate) fn parse_local_request_body(
    parts: &http::request::Parts,
    body_bytes: &axum::body::Bytes,
) -> Option<(serde_json::Value, Option<String>)> {
    parse_direct_request_body(parts, body_bytes)
}

pub(crate) fn decision_payload_is_direct_execution(payload: &AiExecutionDecision) -> bool {
    planner_decision_action(payload.action.as_str())
}

#[cfg(test)]
mod tests;
