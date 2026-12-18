use crate::execution::serving::GatewayControlDecision;
use crate::execution::serving::{
    is_matching_stream_http_request as is_matching_stream_http_request_impl,
    resolve_execution_runtime_stream_plan_kind_with_client_surface as resolve_execution_runtime_stream_plan_kind_impl,
    resolve_execution_runtime_sync_plan_kind_with_client_surface as resolve_execution_runtime_sync_plan_kind_impl,
    supports_stream_execution_decision_kind as supports_stream_execution_decision_kind_impl,
    supports_sync_execution_decision_kind as supports_sync_execution_decision_kind_impl,
};

pub(crate) fn resolve_execution_runtime_stream_plan_kind(
    parts: &http::request::Parts,
    decision: &GatewayControlDecision,
) -> Option<&'static str> {
    let plan_kind = resolve_execution_runtime_stream_plan_kind_impl(
        decision.route_class.as_deref(),
        decision.route_family.as_deref(),
        decision.route_kind.as_deref(),
        decision.client_surface,
        decision.request_auth_channel.as_deref(),
        &parts.method,
        parts.uri.path(),
    )?;
    crate::execution::serving::plan_kind_matches_api_operation(
        plan_kind,
        true,
        decision.api_operation,
    )
    .then_some(plan_kind)
}

pub(crate) fn resolve_execution_runtime_sync_plan_kind(
    parts: &http::request::Parts,
    decision: &GatewayControlDecision,
) -> Option<&'static str> {
    let plan_kind = resolve_execution_runtime_sync_plan_kind_impl(
        decision.route_class.as_deref(),
        decision.route_family.as_deref(),
        decision.route_kind.as_deref(),
        decision.client_surface,
        decision.request_auth_channel.as_deref(),
        &parts.method,
        parts.uri.path(),
    )?;
    crate::execution::serving::plan_kind_matches_api_operation(
        plan_kind,
        false,
        decision.api_operation,
    )
    .then_some(plan_kind)
}

pub(crate) fn is_matching_stream_request(
    plan_kind: &str,
    parts: &http::request::Parts,
    body_json: &serde_json::Value,
    body_base64: Option<&str>,
) -> bool {
    is_matching_stream_http_request_impl(plan_kind, parts, body_json, body_base64)
}

pub(crate) fn supports_sync_execution_decision_kind(plan_kind: &str) -> bool {
    supports_sync_execution_decision_kind_impl(plan_kind)
}

pub(crate) fn supports_stream_execution_decision_kind(plan_kind: &str) -> bool {
    supports_stream_execution_decision_kind_impl(plan_kind)
}

#[cfg(test)]
mod tests;
