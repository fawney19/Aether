//! Authenticated WebRTC call creation for Codex Live.

use std::collections::BTreeMap;
use std::net::SocketAddr;

use aether_contracts::{
    ExecutionPlan, ExecutionResponseBodyMode, ExecutionResult, EXECUTION_RESPONSE_BODY_MODE_HEADER,
};
use axum::body::{Body, Bytes};
use axum::http::{HeaderValue, Response, StatusCode};
use base64::Engine as _;
use serde_json::json;
use tracing::{info, warn};

use crate::admission::execution_plan_balance_capacity_rejection;
use crate::api::control::GatewayPublicRequestContext;
use crate::api::handlers::proxy::websocket::responses::ResponsesWebSocketTurnAdmission;
use crate::api::response::{
    build_client_response_from_parts, build_client_response_from_parts_with_mutator,
    build_local_auth_rejection_response, build_local_http_error_response_with_request_path,
};
use crate::execution::runtime::execute_sync_plan_with_report_context;
use crate::execution::runtime::transport::{
    decode_base64_body_with_limit, serialize_json_body_with_limit,
};
use crate::execution::serving::build_standard_sync_plan_from_decision;
use crate::{AppState, GatewayError};

use super::audit::{
    mark_live_call_create_report_context, LiveCallCreateAuditGuard,
    LIVE_CALL_CANDIDATE_UNAVAILABLE_MESSAGE,
};
use super::live_usage_accounting_is_safe;
use super::planner::{live_call_url, plan_live_candidate, LiveAuthMode, LivePoolLeaseGuard};
use super::protocol::{
    build_live_multipart, extract_call_id_from_location, parse_live_multipart, validate_model,
    validate_realtime_call_create_query, LiveRouteDialect,
};
use super::registry::{LiveCallBinding, LiveCallRegistry};

const MAX_LIVE_HTTP_BODY_BYTES: usize = 1024 * 1024;

pub(crate) async fn maybe_handle_live_http(
    state: &AppState,
    request_context: &GatewayPublicRequestContext,
    parts: &http::request::Parts,
    body: Option<&Bytes>,
    remote_addr: &SocketAddr,
) -> Result<Option<Response<Body>>, GatewayError> {
    let Some(dialect) = LiveRouteDialect::from_call_create_path(&request_context.request_path)
    else {
        return Ok(None);
    };
    if parts.method != http::Method::POST {
        return Ok(None);
    }
    // `/v1/realtime/calls` is shared with the ordinary OpenAI Realtime API.
    // The control-plane route classifier is the authority that distinguishes
    // Codex AVAS (`intent=quicksilver`) from a normal Realtime call.  Do not
    // let this path-only specialized hook steal an `openai:realtime` request
    // after classification has deliberately kept it on the generic proxy.
    if dialect == LiveRouteDialect::Realtime
        && !request_context
            .control_decision
            .as_ref()
            .and_then(|decision| decision.auth_endpoint_signature.as_deref())
            .is_some_and(|format| format.eq_ignore_ascii_case("codex:live"))
    {
        return Ok(None);
    }
    Box::pin(handle_live_http(
        state,
        request_context,
        parts,
        body,
        remote_addr,
        dialect,
    ))
    .await
}

async fn handle_live_http(
    state: &AppState,
    request_context: &GatewayPublicRequestContext,
    parts: &http::request::Parts,
    body: Option<&Bytes>,
    remote_addr: &SocketAddr,
    dialect: LiveRouteDialect,
) -> Result<Option<Response<Body>>, GatewayError> {
    let mut call_audit = LiveCallCreateAuditGuard::new(
        state,
        request_context.control_decision.as_ref(),
        request_context.trace_id.as_str(),
        request_context.request_path.as_str(),
    );
    if dialect == LiveRouteDialect::Realtime {
        if let Err(error) = validate_realtime_call_create_query(parts.uri.query()) {
            return audited_local_live_error(
                &mut call_audit,
                request_context,
                error.status_code(),
                error.client_message(),
                error.code(),
            );
        }
    }
    let Some(control_decision) = request_context.control_decision.as_ref() else {
        return audited_local_live_error(
            &mut call_audit,
            request_context,
            StatusCode::NOT_FOUND,
            "Codex Live route is unavailable",
            "route_unavailable",
        );
    };
    if !live_usage_accounting_is_safe(control_decision) {
        return audited_local_live_error(
            &mut call_audit,
            request_context,
            StatusCode::NOT_IMPLEMENTED,
            "Codex Live is unavailable for finite-balance keys until Frameless usage settlement is supported",
            "finite_balance_unsupported",
        );
    }
    let Some(body) = body else {
        return audited_local_live_error(
            &mut call_audit,
            request_context,
            StatusCode::BAD_REQUEST,
            "Codex Live requires a multipart WebRTC offer",
            "request_body_missing",
        );
    };
    if body.len() > MAX_LIVE_HTTP_BODY_BYTES {
        return audited_local_live_error(
            &mut call_audit,
            request_context,
            StatusCode::PAYLOAD_TOO_LARGE,
            "Codex Live WebRTC offer exceeds the 1 MiB limit",
            "request_body_too_large",
        );
    }
    let content_type = parts
        .headers
        .get(http::header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .unwrap_or_default();
    let offer = match parse_live_multipart(content_type, body.as_ref()) {
        Ok(offer) => offer,
        Err(error) => {
            return audited_local_live_error(
                &mut call_audit,
                request_context,
                error.status_code(),
                error.client_message(),
                "multipart_parse_failed",
            )
        }
    };
    let Some(client_model) = offer
        .session
        .get("model")
        .and_then(serde_json::Value::as_str)
    else {
        return audited_local_live_error(
            &mut call_audit,
            request_context,
            StatusCode::BAD_REQUEST,
            "Codex Live session.model must be a non-empty model identifier",
            "model_missing",
        );
    };
    if validate_model(client_model).is_err() {
        return audited_local_live_error(
            &mut call_audit,
            request_context,
            StatusCode::BAD_REQUEST,
            "Codex Live session.model must be a valid model identifier",
            "model_invalid",
        );
    }
    call_audit.set_validated_client_model(client_model);

    let planning = match plan_live_candidate(
        state,
        request_context.trace_id.as_str(),
        control_decision,
        &parts.headers,
        remote_addr,
        client_model,
        dialect,
        None,
        None,
    )
    .await
    {
        Ok(planning) => planning,
        Err(error) => {
            call_audit.fail(gateway_error_status(&error), "planning_failed");
            return Err(error);
        }
    };
    call_audit.set_runtime_miss(planning.runtime_miss.clone());
    let runtime_miss = planning.runtime_miss;
    let Some(mut candidate) = planning.candidate else {
        let auth_context = control_decision.auth_context.as_ref();
        warn!(
            event_name = "codex_live_call_candidate_unavailable",
            log_type = "ops",
            trace_id = %request_context.trace_id,
            transport = "webrtc",
            mode = "call_create",
            status_code = StatusCode::SERVICE_UNAVAILABLE.as_u16(),
            client_model,
            user_id = auth_context
                .map(|auth| auth.user_id.as_str())
                .unwrap_or("-"),
            api_key_id = auth_context
                .map(|auth| auth.api_key_id.as_str())
                .unwrap_or("-"),
            runtime_miss_reason = runtime_miss
                .as_ref()
                .map(|diagnostic| diagnostic.reason.as_str())
                .unwrap_or("unknown"),
            candidate_count = runtime_miss
                .as_ref()
                .and_then(|diagnostic| diagnostic.candidate_count)
                .unwrap_or(0),
            skipped_candidate_count = runtime_miss
                .as_ref()
                .and_then(|diagnostic| diagnostic.skipped_candidate_count)
                .unwrap_or(0),
            skip_reasons = runtime_miss
                .as_ref()
                .and_then(|diagnostic| diagnostic.skip_reasons_summary())
                .unwrap_or_default(),
            "Codex Live call creation has no eligible provider mapping"
        );
        return audited_local_live_error(
            &mut call_audit,
            request_context,
            StatusCode::SERVICE_UNAVAILABLE,
            LIVE_CALL_CANDIDATE_UNAVAILABLE_MESSAGE,
            "candidate_unavailable",
        );
    };
    let lease = LivePoolLeaseGuard::new(state, &candidate);
    let provider_outbound_context = candidate
        .execution
        .provider_type
        .as_deref()
        .is_some_and(|provider_type| provider_type.trim().eq_ignore_ascii_case("codex"))
        .then(|| candidate.provider_outbound_context.clone());
    let binding = LiveCallBinding::from_candidate(&candidate);
    let mut provider_session = offer.session.clone();
    provider_session
        .as_object_mut()
        .expect("validated Live session is a JSON object")
        .insert(
            "model".to_string(),
            serde_json::Value::String(candidate.provider_model.clone()),
        );
    let upstream_url = match live_call_url(&candidate, dialect) {
        Ok(url) => url,
        Err(error) => {
            lease.release().await;
            return audited_local_live_error(
                &mut call_audit,
                request_context,
                error.status_code(),
                error.client_message(),
                "upstream_url_invalid",
            );
        }
    };

    let (provider_content_type, provider_body_base64) = match build_live_call_provider_body(
        candidate.auth_mode,
        offer.sdp.as_str(),
        &provider_session,
    ) {
        Ok(body) => body,
        Err(error) => {
            lease.release().await;
            call_audit.fail(gateway_error_status(&error), "provider_body_build_failed");
            return Err(error);
        }
    };
    // The standard plan builder requires a JSON body marker even when the exact wire body is
    // carried as bytes. Keep only the mapped model here: retaining the SDP/session projection in
    // the decision would unnecessarily widen the surface for future logging or report changes.
    let provider_body_marker = json!({"model": candidate.provider_model.clone()});
    candidate.execution.upstream_url = Some(upstream_url);
    candidate.execution.provider_request_method = Some("POST".to_string());
    candidate.execution.provider_request_body = Some(provider_body_marker.clone());
    candidate.execution.provider_request_body_base64 = Some(provider_body_base64);
    candidate.execution.content_type = Some(provider_content_type.clone());
    candidate.execution.content_encoding = None;
    candidate.execution.request_gzip = None;
    candidate.execution.upstream_is_stream = false;
    prepare_live_call_request_headers(
        &mut candidate.execution.provider_request_headers,
        provider_content_type.as_str(),
    );
    candidate.execution.provider_request_headers.insert(
        EXECUTION_RESPONSE_BODY_MODE_HEADER.to_string(),
        ExecutionResponseBodyMode::PreserveBytes
            .as_str()
            .to_string(),
    );

    let mut attempt = match build_standard_sync_plan_from_decision(
        parts,
        &provider_body_marker,
        candidate.execution,
    ) {
        Ok(Some(attempt)) => attempt,
        Ok(None) => {
            lease.release().await;
            return audited_local_live_error(
                &mut call_audit,
                request_context,
                StatusCode::BAD_GATEWAY,
                "Codex Live provider request could not be built",
                "provider_plan_unavailable",
            );
        }
        Err(error) => {
            lease.release().await;
            call_audit.fail(gateway_error_status(&error), "provider_plan_build_failed");
            return Err(error);
        }
    };
    // The synchronous SDP exchange has an ordinary request lifecycle, but it
    // does not contain the media leg's token/cost usage. Keep the existing row
    // while making that boundary explicit and non-billable.
    mark_live_call_create_report_context(&mut attempt.report_context);
    call_audit.bind_attempt(&attempt);
    let balance_rejection = match execution_plan_balance_capacity_rejection(
        state,
        control_decision,
        &attempt.plan,
        attempt.report_context.as_ref(),
    )
    .await
    {
        Ok(rejection) => rejection,
        Err(error) => {
            lease.release().await;
            call_audit.fail(
                gateway_error_status(&error),
                "balance_capacity_check_failed",
            );
            return Err(error);
        }
    };
    if let Some(rejection) = balance_rejection {
        lease.release().await;
        let response = match build_local_auth_rejection_response(
            request_context.trace_id.as_str(),
            Some(control_decision),
            &rejection,
        ) {
            Ok(response) => response,
            Err(error) => {
                call_audit.fail(
                    gateway_error_status(&error),
                    "downstream_response_build_failed",
                );
                return Err(error);
            }
        };
        call_audit.fail(response.status(), "balance_capacity_rejected");
        return Ok(Some(response));
    }
    let admission = match ResponsesWebSocketTurnAdmission::acquire(
        state,
        &attempt.plan,
        request_context.trace_id.as_str(),
        Some(
            attempt
                .report_context
                .as_ref()
                .unwrap_or(&serde_json::Value::Null),
        ),
    )
    .await
    {
        Ok(admission) => admission,
        Err(error) => {
            lease.release().await;
            call_audit.fail(gateway_error_status(&error), "admission_failed");
            return Err(error);
        }
    };
    let result = execute_sync_plan_with_report_context(
        state,
        Some(request_context.trace_id.as_str()),
        &attempt.plan,
        attempt.report_context.as_ref(),
    )
    .await;
    // These guards intentionally cover only the synchronous call-creation exchange. The
    // WebRTC media leg bypasses Aether, and neither the two-hour routing binding nor a sideband
    // attachment proves that media is still alive. Holding either guard for a guessed lifetime
    // would leak capacity or release it early without an authoritative upstream close signal.
    admission.release().await;
    let pool_lease_healthy = lease.is_healthy();
    lease.release().await;
    let result = match result {
        Ok(result) => result,
        Err(error) => {
            call_audit.fail(gateway_error_status(&error), "upstream_execute_failed");
            return Err(error);
        }
    };
    if !(200..300).contains(&result.status_code) {
        let response_body = match execution_result_body(&result) {
            Ok(body) => body,
            Err(error) => {
                call_audit.fail(StatusCode::BAD_GATEWAY, "upstream_error_body_unavailable");
                return Err(error);
            }
        };
        let downstream_headers =
            sanitized_live_response_headers(&result.headers, response_body.preserves_wire_encoding);
        warn!(
            event_name = "codex_live_call_upstream_failed",
            log_type = "ops",
            trace_id = %request_context.trace_id,
            provider_id = %attempt.plan.provider_id,
            endpoint_id = %attempt.plan.endpoint_id,
            key_id = %attempt.plan.key_id,
            status_code = result.status_code,
            elapsed_ms = result.telemetry.as_ref().and_then(|value| value.elapsed_ms),
            "Codex Live call creation failed upstream"
        );
        let response = match build_client_response_from_parts(
            result.status_code,
            &downstream_headers,
            Body::from(response_body.bytes),
            request_context.trace_id.as_str(),
            Some(control_decision),
        ) {
            Ok(response) => response,
            Err(error) => {
                call_audit.fail(
                    gateway_error_status(&error),
                    "downstream_response_build_failed",
                );
                return Err(error);
            }
        };
        call_audit.fail(response.status(), "upstream_rejected");
        return Ok(Some(response));
    }
    if !pool_lease_healthy {
        warn_live_call_orphaned(
            request_context,
            &attempt.plan,
            &result,
            "pool_lease_lost",
            None,
        );
        return audited_local_live_error(
            &mut call_audit,
            request_context,
            StatusCode::SERVICE_UNAVAILABLE,
            "Codex Live provider lease expired during call creation",
            "pool_lease_lost",
        );
    }
    let response_body = match execution_result_body(&result) {
        Ok(body) => body,
        Err(error) => {
            warn_live_call_orphaned(
                request_context,
                &attempt.plan,
                &result,
                "response_body_unavailable",
                None,
            );
            call_audit.fail(StatusCode::BAD_GATEWAY, "response_body_unavailable");
            return Err(error);
        }
    };
    let Some(location) = header_value(&result.headers, "location") else {
        warn_live_call_orphaned(
            request_context,
            &attempt.plan,
            &result,
            "location_missing",
            None,
        );
        return audited_local_live_error(
            &mut call_audit,
            request_context,
            StatusCode::BAD_GATEWAY,
            "Codex Live upstream response did not include a call location",
            "location_missing",
        );
    };
    let call_id = match extract_call_id_from_location(location) {
        Ok(call_id) => call_id,
        Err(error) => {
            warn_live_call_orphaned(
                request_context,
                &attempt.plan,
                &result,
                "location_invalid",
                Some(error.code()),
            );
            return audited_local_live_error(
                &mut call_audit,
                request_context,
                StatusCode::BAD_GATEWAY,
                error.client_message(),
                "location_invalid",
            );
        }
    };
    let Some(auth_context) = control_decision.auth_context.as_ref() else {
        warn_live_call_orphaned(
            request_context,
            &attempt.plan,
            &result,
            "auth_context_missing",
            None,
        );
        return audited_local_live_error(
            &mut call_audit,
            request_context,
            StatusCode::UNAUTHORIZED,
            "Codex Live requires an authenticated gateway API key",
            "auth_context_missing",
        );
    };
    let registry = LiveCallRegistry::new(std::sync::Arc::clone(&state.runtime_state));
    if let Err(error) = registry
        .register(
            auth_context.user_id.as_str(),
            auth_context.api_key_id.as_str(),
            call_id.as_str(),
            &binding,
            provider_outbound_context.as_ref(),
        )
        .await
    {
        warn_live_call_orphaned(
            request_context,
            &attempt.plan,
            &result,
            "binding_failed",
            Some(error.kind()),
        );
        return audited_local_live_error(
            &mut call_audit,
            request_context,
            StatusCode::SERVICE_UNAVAILABLE,
            "Codex Live sideband binding is temporarily unavailable",
            "binding_failed",
        );
    }
    info!(
        event_name = "codex_live_call_created",
        log_type = "event",
        trace_id = %request_context.trace_id,
        provider_id = %attempt.plan.provider_id,
        endpoint_id = %attempt.plan.endpoint_id,
        key_id = %attempt.plan.key_id,
        client_model = %binding.client_model(),
        status_code = result.status_code,
        elapsed_ms = result.telemetry.as_ref().and_then(|value| value.elapsed_ms),
        usage_unavailable = true,
        "Codex Live created a bound WebRTC call"
    );
    let downstream_location = dialect.downstream_location(call_id.as_str());
    let downstream_headers =
        sanitized_live_response_headers(&result.headers, response_body.preserves_wire_encoding);
    let response = match build_client_response_from_parts_with_mutator(
        result.status_code,
        &downstream_headers,
        Body::from(response_body.bytes),
        request_context.trace_id.as_str(),
        Some(control_decision),
        |headers| {
            headers.insert(
                http::header::LOCATION,
                HeaderValue::from_str(downstream_location.as_str())
                    .map_err(|error| GatewayError::Internal(error.to_string()))?,
            );
            Ok(())
        },
    ) {
        Ok(response) => response,
        Err(error) => {
            warn_live_call_orphaned(
                request_context,
                &attempt.plan,
                &result,
                "downstream_response_build_failed",
                None,
            );
            call_audit.fail(
                gateway_error_status(&error),
                "downstream_response_build_failed",
            );
            return Err(error);
        }
    };
    call_audit.complete(response.status().as_u16(), "call_created");
    Ok(Some(response))
}

fn gateway_error_status(error: &GatewayError) -> StatusCode {
    match error {
        GatewayError::UpstreamUnavailable { .. } | GatewayError::ControlUnavailable { .. } => {
            StatusCode::BAD_GATEWAY
        }
        GatewayError::LocalExecutionPlanningTimeout { .. } => StatusCode::GATEWAY_TIMEOUT,
        GatewayError::AdmissionTimeout { .. } => StatusCode::TOO_MANY_REQUESTS,
        GatewayError::PlanUsageLimited(_) => StatusCode::TOO_MANY_REQUESTS,
        GatewayError::LastActiveAdminUpdateDenied | GatewayError::LastActiveAdminDeleteDenied => {
            StatusCode::BAD_REQUEST
        }
        GatewayError::Client { status, .. } => *status,
        GatewayError::Internal(_) => StatusCode::INTERNAL_SERVER_ERROR,
    }
}

fn audited_local_live_error(
    audit: &mut LiveCallCreateAuditGuard,
    request_context: &GatewayPublicRequestContext,
    status: StatusCode,
    message: &str,
    termination: &'static str,
) -> Result<Option<Response<Body>>, GatewayError> {
    let response = match local_live_error(request_context, status, message) {
        Ok(response) => response,
        Err(error) => {
            audit.fail(
                gateway_error_status(&error),
                "downstream_response_build_failed",
            );
            return Err(error);
        }
    };
    audit.fail(response.status(), termination);
    Ok(Some(response))
}

fn local_live_error(
    request_context: &GatewayPublicRequestContext,
    status: StatusCode,
    message: &str,
) -> Result<Response<Body>, GatewayError> {
    build_local_http_error_response_with_request_path(
        request_context.trace_id.as_str(),
        request_context.control_decision.as_ref(),
        Some(request_context.request_path.as_str()),
        status,
        message,
    )
}

fn remove_headers(headers: &mut BTreeMap<String, String>, names: &[&str]) {
    headers.retain(|candidate, _| {
        !names
            .iter()
            .any(|name| candidate.eq_ignore_ascii_case(name))
    });
}

fn header_value<'a>(headers: &'a BTreeMap<String, String>, name: &str) -> Option<&'a str> {
    headers
        .iter()
        .find(|(candidate, _)| candidate.eq_ignore_ascii_case(name))
        .map(|(_, value)| value.as_str())
}

fn prepare_live_call_request_headers(headers: &mut BTreeMap<String, String>, content_type: &str) {
    remove_headers(
        headers,
        &[
            "content-type",
            "content-length",
            "content-encoding",
            "accept",
            "accept-encoding",
        ],
    );
    headers.insert("content-type".to_string(), content_type.to_string());
    headers.insert("accept".to_string(), "application/sdp".to_string());
    headers.insert("accept-encoding".to_string(), "identity".to_string());
}

fn build_live_call_provider_body(
    auth_mode: LiveAuthMode,
    sdp: &str,
    session: &serde_json::Value,
) -> Result<(String, String), GatewayError> {
    let (content_type, bytes) = match auth_mode {
        LiveAuthMode::ApiKey => {
            let (content_type, bytes) = build_live_multipart(sdp, session);
            (content_type, bytes)
        }
        LiveAuthMode::ChatGptOauth => {
            let bytes = serde_json::to_vec(&json!({"sdp": sdp, "session": session}))
                .map_err(|error| GatewayError::Internal(error.to_string()))?;
            ("application/json".to_string(), bytes)
        }
    };
    Ok((
        content_type,
        base64::engine::general_purpose::STANDARD.encode(bytes),
    ))
}

fn sanitized_live_response_headers(
    headers: &BTreeMap<String, String>,
    preserves_wire_encoding: bool,
) -> BTreeMap<String, String> {
    let mut sanitized = headers.clone();
    remove_headers(&mut sanitized, &["location", "set-cookie", "set-cookie2"]);
    if !preserves_wire_encoding {
        remove_headers(&mut sanitized, &["content-length", "content-encoding"]);
    }
    sanitized
}

fn warn_live_call_orphaned(
    request_context: &GatewayPublicRequestContext,
    plan: &ExecutionPlan,
    result: &ExecutionResult,
    reason: &'static str,
    error_kind: Option<&'static str>,
) {
    warn!(
        event_name = "codex_live_call_orphaned",
        log_type = "ops",
        trace_id = %request_context.trace_id,
        provider_id = %plan.provider_id,
        endpoint_id = %plan.endpoint_id,
        key_id = %plan.key_id,
        status_code = result.status_code,
        elapsed_ms = result.telemetry.as_ref().and_then(|value| value.elapsed_ms),
        reason,
        error_kind = error_kind.unwrap_or("none"),
        "Codex Live upstream call succeeded but could not be safely exposed downstream"
    );
}

struct LiveResponseBody {
    bytes: Vec<u8>,
    preserves_wire_encoding: bool,
}

fn execution_result_body(result: &ExecutionResult) -> Result<LiveResponseBody, GatewayError> {
    let Some(body) = result.body.as_ref() else {
        return Ok(LiveResponseBody {
            bytes: Vec::new(),
            preserves_wire_encoding: false,
        });
    };
    // A Codex Live call-create response is an SDP/control envelope, not an
    // arbitrary model payload.  Bound both representations before decoding or
    // serializing so a forged execution-runtime result cannot force an
    // attacker-sized allocation at this public boundary.
    let body_limit =
        crate::api::headers::max_internal_buffered_body_bytes().min(MAX_LIVE_HTTP_BODY_BYTES);
    if let Some(encoded) = body.body_bytes_b64.as_deref() {
        let bytes = decode_base64_body_with_limit(encoded, body_limit).map_err(|_| {
            GatewayError::Internal(
                "Codex Live upstream response body is invalid or too large".to_string(),
            )
        })?;
        return Ok(LiveResponseBody {
            bytes,
            preserves_wire_encoding: true,
        });
    }
    let bytes = body
        .json_body
        .as_ref()
        .map(|body| serialize_json_body_with_limit(body, body_limit))
        .transpose()
        .map(|body| body.unwrap_or_default())
        .map_err(|_| {
            GatewayError::Internal(
                "Codex Live upstream response body is invalid or too large".to_string(),
            )
        })?;
    Ok(LiveResponseBody {
        bytes,
        preserves_wire_encoding: false,
    })
}

#[cfg(test)]
mod tests;
