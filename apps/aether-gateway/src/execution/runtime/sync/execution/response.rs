use std::collections::BTreeMap;

use aether_contracts::ExecutionPlan;
use axum::body::Body;
use axum::http::Response;
use serde_json::json;

use crate::api::control::GatewayControlDecision;
use crate::api::response::build_client_response_from_parts;
use crate::background::async_task::VideoTaskService;
use crate::background::video_tasks::{
    build_local_sync_finalize_read_response, LocalVideoTaskSnapshot, VideoTaskSyncReportMode,
};
pub(crate) use crate::background::video_tasks::{
    resolve_local_sync_error_background_report_kind,
    resolve_local_sync_success_background_report_kind,
};
use crate::{usage::GatewaySyncReportRequest, GatewayError};

pub(crate) enum LocalVideoSyncSuccessBuild {
    Handled(LocalVideoSyncSuccessOutcome),
    NotHandled(GatewaySyncReportRequest),
}

pub(crate) struct LocalVideoSyncSuccessOutcome {
    pub(crate) response: Response<Body>,
    pub(crate) report_payload: GatewaySyncReportRequest,
    pub(crate) original_report_context: Option<serde_json::Value>,
    pub(crate) report_mode: VideoTaskSyncReportMode,
    pub(crate) local_task_snapshot: Option<LocalVideoTaskSnapshot>,
}

fn cloned_report_context_object(
    payload: &GatewaySyncReportRequest,
) -> serde_json::Map<String, serde_json::Value> {
    payload
        .report_context
        .as_ref()
        .and_then(serde_json::Value::as_object)
        .cloned()
        .unwrap_or_default()
}

fn build_local_video_success_response(
    trace_id: &str,
    decision: &GatewayControlDecision,
    body_json: &serde_json::Value,
) -> Result<Response<Body>, GatewayError> {
    let body_bytes =
        serde_json::to_vec(body_json).map_err(|err| GatewayError::Internal(err.to_string()))?;
    let mut headers = BTreeMap::new();
    headers.insert("content-type".to_string(), "application/json".to_string());
    headers.insert("content-length".to_string(), body_bytes.len().to_string());
    build_client_response_from_parts(
        http::StatusCode::OK.as_u16(),
        &headers,
        Body::from(body_bytes),
        trace_id,
        Some(decision),
    )
}

pub(crate) fn maybe_build_local_video_success_outcome(
    trace_id: &str,
    decision: &GatewayControlDecision,
    mut payload: GatewaySyncReportRequest,
    video_tasks: &VideoTaskService,
    plan: &ExecutionPlan,
) -> Result<LocalVideoSyncSuccessBuild, GatewayError> {
    if payload.status_code >= 400 {
        return Ok(LocalVideoSyncSuccessBuild::NotHandled(payload));
    }

    let mut report_context = cloned_report_context_object(&payload);
    let prepared_plan = {
        let provider_body = match payload
            .body_json
            .as_ref()
            .and_then(serde_json::Value::as_object)
        {
            Some(value) => value,
            None => return Ok(LocalVideoSyncSuccessBuild::NotHandled(payload)),
        };
        video_tasks.prepare_sync_success(
            payload.report_kind.as_str(),
            provider_body,
            &report_context,
            plan,
        )
    };
    let Some(plan) = prepared_plan else {
        return Ok(LocalVideoSyncSuccessBuild::NotHandled(payload));
    };
    plan.apply_to_report_context(&mut report_context);
    let client_body_json = plan.client_body_json();

    let response = build_local_video_success_response(trace_id, decision, &client_body_json)?;
    let original_report_context = payload.report_context.take();
    payload.report_kind = plan.success_report_kind().to_string();
    payload.report_context = Some(serde_json::Value::Object(report_context));
    payload.client_body_json = Some(client_body_json);

    Ok(LocalVideoSyncSuccessBuild::Handled(
        LocalVideoSyncSuccessOutcome {
            response,
            report_payload: payload,
            original_report_context,
            report_mode: plan.report_mode(),
            local_task_snapshot: matches!(plan.report_mode(), VideoTaskSyncReportMode::Background)
                .then(|| plan.to_snapshot()),
        },
    ))
}

pub(crate) fn maybe_build_local_sync_finalize_response(
    trace_id: &str,
    decision: &GatewayControlDecision,
    payload: &GatewaySyncReportRequest,
) -> Result<Option<Response<Body>>, GatewayError> {
    let Some(read_response) = build_local_sync_finalize_read_response(
        payload.report_kind.as_str(),
        payload.status_code,
        payload.report_context.as_ref(),
    ) else {
        return Ok(None);
    };

    let body_bytes = serde_json::to_vec(&read_response.body_json)
        .map_err(|err| GatewayError::Internal(err.to_string()))?;
    let mut headers = BTreeMap::new();
    headers.insert("content-type".to_string(), "application/json".to_string());
    headers.insert("content-length".to_string(), body_bytes.len().to_string());

    Ok(Some(build_client_response_from_parts(
        read_response.status_code,
        &headers,
        Body::from(body_bytes),
        trace_id,
        Some(decision),
    )?))
}

pub(crate) fn maybe_build_local_video_error_response(
    trace_id: &str,
    decision: &GatewayControlDecision,
    payload: &GatewaySyncReportRequest,
) -> Result<Option<Response<Body>>, GatewayError> {
    if resolve_local_sync_error_background_report_kind(payload.report_kind.as_str()).is_none() {
        return Ok(None);
    }

    if payload.status_code < 400 {
        return Ok(None);
    }

    let response_body =
        local_video_error_response_body(payload.report_kind.as_str(), payload.status_code);
    let body_bytes = serde_json::to_vec(&response_body)
        .map_err(|err| GatewayError::Internal(err.to_string()))?;
    let headers = BTreeMap::from([
        ("content-type".to_string(), "application/json".to_string()),
        ("content-length".to_string(), body_bytes.len().to_string()),
    ]);

    Ok(Some(build_client_response_from_parts(
        payload.status_code,
        &headers,
        Body::from(body_bytes),
        trace_id,
        Some(decision),
    )?))
}

fn local_video_error_response_body(report_kind: &str, status_code: u16) -> serde_json::Value {
    let (code, gemini_status) = match status_code {
        400 => ("invalid_request", "INVALID_ARGUMENT"),
        401 => ("authentication_error", "UNAUTHENTICATED"),
        403 => ("permission_denied", "PERMISSION_DENIED"),
        404 => ("not_found", "NOT_FOUND"),
        429 => ("rate_limit_exceeded", "RESOURCE_EXHAUSTED"),
        503 => ("server_error", "UNAVAILABLE"),
        500..=599 => ("server_error", "INTERNAL"),
        _ => ("provider_error", "UNKNOWN"),
    };

    if report_kind.starts_with("gemini_video_") {
        json!({
            "error": {
                "code": status_code,
                "message": "Video generation failed",
                "status": gemini_status,
            }
        })
    } else {
        json!({
            "error": {
                "message": "Video generation failed",
                "type": code,
                "code": code,
            }
        })
    }
}

#[cfg(test)]
mod tests;
