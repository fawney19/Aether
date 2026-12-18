//! Build request metadata, body references and capture states.

use super::capture::{non_empty_str, plan_json_body_capture_for_usage};
use super::context::{
    context_body_value, context_bool, context_has_inline_body, context_string, context_value_ref,
    plan_has_inline_json_body_for_usage,
};
use super::sizes::build_runtime_body_size_metadata;
use super::{
    RequestBodyCapture, RuntimeRequestCaptureSeed, UsageBodyRefsSeed, UsageBodyStatesSeed,
};
use crate::body_capture::{
    append_runtime_body_capture_metadata, build_runtime_body_capture_states,
    decoded_base64_len_hint, RuntimeBodyCaptureMetadataInput,
};
use crate::request_metadata::{
    attach_client_request_body_metadata, attach_provider_request_body_metadata,
    sanitize_usage_request_metadata,
};
use aether_ai_formats::UPSTREAM_IS_STREAM_KEY;
use aether_contracts::ExecutionPlan;
use aether_data_contracts::repository::usage::{
    UsageBodyCaptureState, BILLING_MULTIPLIER_SNAPSHOT_METADATA_KEY, LIVE_SESSION_METADATA_KEY,
    ROUTING_GROUP_BILLING_MULTIPLIER_METADATA_KEY, ROUTING_GROUP_ID_METADATA_KEY,
    ROUTING_GROUP_NAME_METADATA_KEY, USAGE_AVAILABLE_METADATA_KEY,
    USAGE_PRICING_AVAILABLE_METADATA_KEY, WEBSOCKET_MODE_METADATA_KEY,
    WEBSOCKET_TRANSPORT_METADATA_KEY,
};
use serde_json::{Map, Value};

pub(super) fn build_runtime_request_capture_seed(
    plan: &ExecutionPlan,
    context: Option<&Map<String, Value>>,
    capture: RequestBodyCapture,
) -> RuntimeRequestCaptureSeed {
    // Presence, not the value, is what every capture state and derived fact is
    // built from, so both capture modes agree on all of them.
    let request_has_inline_body = context_has_inline_body(context, "original_request_body");
    let provider_request_has_inline_body =
        context_has_inline_body(context, "provider_request_body")
            || plan_has_inline_json_body_for_usage(plan);
    let (request_body, provider_request) = match capture {
        RequestBodyCapture::Keep => (
            context_body_value(context, "original_request_body"),
            context_body_value(context, "provider_request_body")
                .or_else(|| plan_json_body_capture_for_usage(plan)),
        ),
        RequestBodyCapture::Describe => (None, None),
    };
    let request_body_ref = context_string(context, "request_body_ref");
    let provider_request_body_ref = context_string(context, "provider_request_body_ref")
        .or_else(|| non_empty_str(plan.body.body_ref.as_deref()));
    let body_states = build_runtime_body_states_seed_from_parts(
        request_has_inline_body,
        request_body_ref.as_deref(),
        provider_request_has_inline_body,
        provider_request_body_ref.as_deref(),
        plan.body.body_bytes_b64.is_some(),
    );

    RuntimeRequestCaptureSeed {
        request_body,
        request_body_ref,
        provider_request,
        provider_request_body_ref,
        body_states,
        request_has_inline_body,
        provider_request_has_inline_body,
    }
}

/// Borrows the provider request body that request-type inference reads, without
/// cloning it.
pub(super) fn provider_request_body_ref_for_inference<'a>(
    plan: &'a ExecutionPlan,
    context: Option<&'a Map<String, Value>>,
) -> Option<&'a Value> {
    context_value_ref(context, "provider_request_body")
        .filter(|value| !value.is_null())
        .or_else(|| {
            plan_has_inline_json_body_for_usage(plan)
                .then_some(plan.body.json_body.as_ref())
                .flatten()
        })
}

pub(super) fn build_runtime_request_metadata_seed(
    plan: &ExecutionPlan,
    context: Option<&Map<String, Value>>,
) -> Option<Value> {
    let request_body_ref = context_string(context, "request_body_ref");
    let provider_request_body_ref = context_string(context, "provider_request_body_ref")
        .or_else(|| non_empty_str(plan.body.body_ref.as_deref()));
    let request_has_inline_body = context_has_inline_body(context, "original_request_body");
    let provider_request_has_inline_body =
        context_has_inline_body(context, "provider_request_body")
            || plan_has_inline_json_body_for_usage(plan);
    let mut metadata = build_runtime_request_metadata_seed_from_parts(
        plan,
        context,
        request_has_inline_body,
        request_body_ref.as_deref(),
        provider_request_has_inline_body,
        provider_request_body_ref.as_deref(),
        plan.body.body_bytes_b64.as_deref(),
    );
    let provider_request_body = plan.body.json_body.as_ref().or_else(|| {
        context_value_ref(context, "provider_request_body").filter(|value| !value.is_null())
    });
    let provider_api_format = context_string(context, "provider_api_format")
        .or_else(|| non_empty_str(Some(plan.provider_api_format.as_str())));
    let provider_model = context_string(context, "mapped_model")
        .or_else(|| non_empty_str(plan.model_name.as_deref()));
    let source_model =
        context_string(context, "model").or_else(|| non_empty_str(plan.model_name.as_deref()));
    metadata = attach_provider_request_body_metadata(
        metadata,
        provider_api_format.as_deref(),
        provider_model.as_deref(),
        source_model.as_deref(),
        provider_request_body,
    );
    if let Some(proxy) = plan.proxy.as_ref() {
        if let Some(node_id) = proxy
            .node_id
            .as_deref()
            .map(str::trim)
            .filter(|v| !v.is_empty())
        {
            let mode = proxy.mode.as_deref().unwrap_or("").trim();
            let mut proxy_obj = serde_json::Map::new();
            proxy_obj.insert("node_id".to_string(), Value::String(node_id.to_string()));
            if !mode.is_empty() {
                proxy_obj.insert("mode".to_string(), Value::String(mode.to_string()));
            }
            let obj = metadata.get_or_insert_with(|| Value::Object(serde_json::Map::new()));
            if let Value::Object(map) = obj {
                map.insert("proxy".to_string(), Value::Object(proxy_obj));
            }
        }
    }
    metadata
}

pub(super) fn build_runtime_request_metadata_seed_from_parts(
    plan: &ExecutionPlan,
    context: Option<&Map<String, Value>>,
    request_has_inline_body: bool,
    request_body_ref: Option<&str>,
    provider_request_has_inline_body: bool,
    provider_request_body_ref: Option<&str>,
    provider_request_body_base64: Option<&str>,
) -> Option<Value> {
    let mut metadata = Map::new();
    // Lifecycle writes need the same immutable routing and billing identity as terminal
    // writes, without retaining the larger report-context payloads.
    let routing_snapshot = Map::from_iter(
        [
            ROUTING_GROUP_ID_METADATA_KEY,
            ROUTING_GROUP_NAME_METADATA_KEY,
            ROUTING_GROUP_BILLING_MULTIPLIER_METADATA_KEY,
            BILLING_MULTIPLIER_SNAPSHOT_METADATA_KEY,
        ]
        .into_iter()
        .filter_map(|key| context_value_ref(context, key).map(|value| (key.into(), value.clone()))),
    );
    if let Some(Value::Object(snapshot)) =
        sanitize_usage_request_metadata(Some(Value::Object(routing_snapshot)))
    {
        metadata.extend(snapshot);
    }
    for key in ["analytics_attribution", "analytics_failure"] {
        if let Some(value) = context_value_ref(context, key) {
            metadata.insert(key.into(), value.clone());
        }
    }
    if let Some(trace_id) = context_string(context, "trace_id") {
        metadata.insert("trace_id".to_string(), Value::String(trace_id));
    }
    if let Some(client_ip) = context_string(context, "client_ip") {
        metadata.insert("client_ip".to_string(), Value::String(client_ip));
    }
    if let Some(user_agent) = context_string(context, "user_agent") {
        metadata.insert("user_agent".to_string(), Value::String(user_agent));
    }
    if let Some(client_requested_stream) = context_bool(context, "client_requested_stream") {
        metadata.insert(
            "client_requested_stream".to_string(),
            Value::Bool(client_requested_stream),
        );
    }
    if let Some(upstream_is_stream) = context_bool(context, UPSTREAM_IS_STREAM_KEY) {
        metadata.insert(
            UPSTREAM_IS_STREAM_KEY.to_string(),
            Value::Bool(upstream_is_stream),
        );
    }
    if let Some(api_key_is_standalone) = context_bool(context, "api_key_is_standalone") {
        metadata.insert(
            "api_key_is_standalone".to_string(),
            Value::Bool(api_key_is_standalone),
        );
    }
    if let Some(wallet_fallback) = context_bool(context, "plan_wallet_fallback") {
        metadata.insert(
            "plan_wallet_fallback".to_string(),
            Value::Bool(wallet_fallback),
        );
    }
    if let Some(websocket_mode) = context_bool(context, WEBSOCKET_MODE_METADATA_KEY) {
        metadata.insert(
            WEBSOCKET_MODE_METADATA_KEY.to_string(),
            Value::Bool(websocket_mode),
        );
    }
    if let Some(websocket_transport) = context_string(context, WEBSOCKET_TRANSPORT_METADATA_KEY) {
        metadata.insert(
            WEBSOCKET_TRANSPORT_METADATA_KEY.to_string(),
            Value::String(websocket_transport),
        );
    }
    if let Some(reservation_token) = context_string(context, "plan_usage_reservation_token") {
        metadata.insert(
            "plan_usage_reservation_token".to_string(),
            Value::String(reservation_token),
        );
    }
    if let Some(usage_available) = context_bool(context, USAGE_AVAILABLE_METADATA_KEY) {
        metadata.insert(
            USAGE_AVAILABLE_METADATA_KEY.to_string(),
            Value::Bool(usage_available),
        );
    }
    if let Some(pricing_available) = context_bool(context, USAGE_PRICING_AVAILABLE_METADATA_KEY) {
        metadata.insert(
            USAGE_PRICING_AVAILABLE_METADATA_KEY.to_string(),
            Value::Bool(pricing_available),
        );
    }
    if let Some(live_session) = context_value_ref(context, LIVE_SESSION_METADATA_KEY) {
        metadata.insert(LIVE_SESSION_METADATA_KEY.to_string(), live_session.clone());
    }
    let provider_source_bytes = provider_request_body_base64.and_then(decoded_base64_len_hint);
    append_runtime_body_capture_metadata(
        &mut metadata,
        RuntimeBodyCaptureMetadataInput {
            request_has_inline_body,
            request_body_ref,
            provider_request_has_inline_body,
            provider_request_body_ref,
            provider_request_source_bytes: provider_source_bytes,
            provider_request_unavailable: provider_request_body_base64.is_some(),
            provider_request_unavailable_reason: provider_request_body_base64
                .as_ref()
                .map(|_| "body_bytes_base64_only"),
        },
    );
    crate::body_capture::append_plan_body_capture_metadata(
        &mut metadata,
        provider_request_body_base64,
    );
    if let Some(body_size) = build_runtime_body_size_metadata(plan, context) {
        metadata.insert("body_size".to_string(), body_size);
    }

    attach_client_request_body_metadata(
        (!metadata.is_empty()).then_some(Value::Object(metadata)),
        context_value_ref(context, "original_request_body"),
    )
}

pub(super) fn build_runtime_body_states_seed(
    plan: &ExecutionPlan,
    context: Option<&Map<String, Value>>,
) -> UsageBodyStatesSeed {
    let request_body_ref = context_string(context, "request_body_ref");
    let provider_request_body_ref = context_string(context, "provider_request_body_ref")
        .or_else(|| non_empty_str(plan.body.body_ref.as_deref()));
    build_runtime_body_states_seed_from_parts(
        context_has_inline_body(context, "original_request_body"),
        request_body_ref.as_deref(),
        context_has_inline_body(context, "provider_request_body")
            || plan_has_inline_json_body_for_usage(plan),
        provider_request_body_ref.as_deref(),
        plan.body.body_bytes_b64.is_some(),
    )
}

fn build_runtime_body_states_seed_from_parts(
    request_has_inline_body: bool,
    request_body_ref: Option<&str>,
    provider_request_has_inline_body: bool,
    provider_request_body_ref: Option<&str>,
    provider_request_unavailable: bool,
) -> UsageBodyStatesSeed {
    let states = build_runtime_body_capture_states(
        request_has_inline_body,
        request_body_ref,
        provider_request_has_inline_body,
        provider_request_body_ref,
        provider_request_unavailable,
    );

    UsageBodyStatesSeed {
        request_body_state: Some(states.request),
        provider_request_body_state: Some(states.provider_request),
        response_body_state: Some(UsageBodyCaptureState::None),
        client_response_body_state: Some(UsageBodyCaptureState::None),
    }
}

pub(super) fn merge_body_refs_seed_with_metadata(
    seed: &UsageBodyRefsSeed,
    metadata: Option<&Value>,
) -> UsageBodyRefsSeed {
    let object = metadata.and_then(Value::as_object);
    UsageBodyRefsSeed {
        request_body_ref: seed
            .request_body_ref
            .clone()
            .or_else(|| context_string(object, "request_body_ref")),
        provider_request_body_ref: seed
            .provider_request_body_ref
            .clone()
            .or_else(|| context_string(object, "provider_request_body_ref")),
        response_body_ref: seed
            .response_body_ref
            .clone()
            .or_else(|| context_string(object, "response_body_ref")),
        client_response_body_ref: seed
            .client_response_body_ref
            .clone()
            .or_else(|| context_string(object, "client_response_body_ref")),
    }
}

pub(super) fn merge_body_refs_seed_with_metadata_owned(
    seed: UsageBodyRefsSeed,
    metadata: Option<&Value>,
) -> UsageBodyRefsSeed {
    let object = metadata.and_then(Value::as_object);
    UsageBodyRefsSeed {
        request_body_ref: seed
            .request_body_ref
            .or_else(|| context_string(object, "request_body_ref")),
        provider_request_body_ref: seed
            .provider_request_body_ref
            .or_else(|| context_string(object, "provider_request_body_ref")),
        response_body_ref: seed
            .response_body_ref
            .or_else(|| context_string(object, "response_body_ref")),
        client_response_body_ref: seed
            .client_response_body_ref
            .or_else(|| context_string(object, "client_response_body_ref")),
    }
}
