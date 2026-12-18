//! Collect common, synchronous and streaming inputs before terminal processing.

use super::capture::{
    headers_to_json, non_empty_str, sanitize_usage_event_data, validate_usage_headers_in_json_value,
};
use super::context::{
    context_bool, context_string, context_usage_value, context_value, context_value_ref,
    infer_api_family, infer_endpoint_kind, infer_request_type_from_contracts,
    kiro_simulated_cache_standardized_usage_from_context,
};
use super::errors::{
    build_stream_terminal_error_client_response, extract_explicit_error_message_from_json,
};
use super::metadata::{
    build_runtime_request_capture_seed, build_runtime_request_metadata_seed_from_parts,
    provider_request_body_ref_for_inference,
};
use super::response::decode_body_for_storage;
use super::routing::build_runtime_routing_seed;
use super::sizes::build_runtime_body_size_request_metadata;
use super::stream_status::{
    captured_stream_terminal_state, infer_stream_terminal_state, infer_sync_terminal_state,
    resolve_has_format_conversion, stream_empty_required_captures_missing_terminal,
    stream_usage_requires_observed_terminal_event,
};
use super::{
    RequestBodyCapture, StreamTerminalUsagePayloadSeed, SyncTerminalUsagePayloadSeed,
    TerminalUsageContextSeed, TerminalUsageSeed, UsageBodyRefsSeed, UsageBodyStatesSeed,
};
use crate::body_capture::{build_payload_body_capture_metadata, build_plan_body_capture_metadata};
use crate::request_metadata::{
    attach_provider_actual_service_tier_metadata, build_usage_request_metadata_seed,
    merge_usage_request_metadata_owned, refresh_provider_response_body_metadata,
    refresh_provider_response_model_metadata,
};
use crate::{
    map_usage_from_response, GatewayStreamReportRequest, GatewaySyncReportRequest,
    StandardizedUsage, StreamCapturedTerminalState, UsageEventData,
    STREAM_MISSING_TERMINAL_EVENT_CATEGORY, STREAM_MISSING_TERMINAL_EVENT_MESSAGE,
    STREAM_TERMINAL_ERROR_CATEGORY, STREAM_TERMINAL_ERROR_MESSAGE,
};
use aether_ai_formats::UPSTREAM_IS_STREAM_KEY;
use aether_contracts::ExecutionPlan;
use aether_data_contracts::repository::usage::UsageBodyCaptureState;
use serde_json::Value;

pub fn build_terminal_usage_context_seed(
    plan: &ExecutionPlan,
    report_context: Option<&Value>,
) -> TerminalUsageContextSeed {
    let context = report_context.and_then(Value::as_object);
    let request_capture =
        build_runtime_request_capture_seed(plan, context, RequestBodyCapture::Keep);
    let client_contract = context_string(context, "client_contract")
        .or_else(|| context_string(context, "client_api_format"))
        .or_else(|| non_empty_str(Some(plan.client_api_format.as_str())))
        .unwrap_or_default();
    let provider_contract = context_string(context, "provider_contract")
        .or_else(|| context_string(context, "provider_api_format"))
        .or_else(|| non_empty_str(Some(plan.provider_api_format.as_str())))
        .unwrap_or_default();
    let request_type = infer_request_type_from_contracts(
        Some(client_contract.as_str()),
        Some(provider_contract.as_str()),
        request_capture.provider_request.as_ref(),
    );
    let has_format_conversion = resolve_has_format_conversion(
        context,
        client_contract.as_str(),
        provider_contract.as_str(),
    );

    TerminalUsageContextSeed {
        token_measurement_source: match context_value_ref(context, "usage_token_source")
            .and_then(Value::as_str)
        {
            Some("estimated") => "estimated",
            Some("mixed") => "mixed",
            _ => "reported",
        },
        client_contract,
        provider_contract,
        has_format_conversion,
        request_id: plan.request_id.clone(),
        user_id: context_string(context, "user_id"),
        api_key_id: context_string(context, "api_key_id"),
        username: context_string(context, "username"),
        api_key_name: context_string(context, "api_key_name"),
        provider_name: context_string(context, "provider_name")
            .or_else(|| non_empty_str(plan.provider_name.as_deref()))
            .unwrap_or_else(|| "unknown".to_string()),
        model: context_string(context, "model")
            .or_else(|| non_empty_str(plan.model_name.as_deref()))
            .unwrap_or_else(|| "unknown".to_string()),
        target_model: context_string(context, "mapped_model"),
        model_id: context_string(context, "model_id"),
        global_model_id: context_string(context, "global_model_id"),
        provider_id: context_string(context, "provider_id")
            .or_else(|| non_empty_str(Some(plan.provider_id.as_str()))),
        provider_endpoint_id: context_string(context, "endpoint_id")
            .or_else(|| non_empty_str(Some(plan.endpoint_id.as_str()))),
        provider_api_key_id: context_string(context, "key_id")
            .or_else(|| non_empty_str(Some(plan.key_id.as_str()))),
        request_type,
        is_stream: plan.stream,
        routing: build_runtime_routing_seed(plan, context),
        request_headers: validate_usage_headers_in_json_value(context_value(
            context,
            "original_headers",
        )),
        request_body: request_capture.request_body,
        provider_request_headers: validate_usage_headers_in_json_value(
            context_usage_value(context, "provider_request_headers")
                .or_else(|| headers_to_json(&plan.headers)),
        ),
        provider_request: request_capture.provider_request,
        body_refs: UsageBodyRefsSeed {
            request_body_ref: request_capture.request_body_ref,
            provider_request_body_ref: request_capture.provider_request_body_ref,
            response_body_ref: context_string(context, "response_body_ref"),
            client_response_body_ref: context_string(context, "client_response_body_ref"),
        },
        body_states: request_capture.body_states,
        request_metadata: merge_usage_request_metadata_owned(
            merge_usage_request_metadata_owned(
                build_usage_request_metadata_seed(plan, context),
                build_plan_body_capture_metadata(plan.body.body_bytes_b64.as_deref()),
            ),
            build_runtime_body_size_request_metadata(plan, context),
        ),
    }
}

pub fn build_sync_terminal_usage_payload_seed(
    payload: &GatewaySyncReportRequest,
) -> SyncTerminalUsagePayloadSeed {
    let upstream_is_stream = payload
        .report_context
        .as_ref()
        .and_then(Value::as_object)
        .and_then(|context| context.get(UPSTREAM_IS_STREAM_KEY))
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let provider_response_full = if upstream_is_stream
        && payload.body_base64.is_some()
        && !body_json_has_terminal_error(payload.body_json.as_ref())
    {
        decode_body_for_storage(payload.body_base64.as_deref())
            .or_else(|| payload.body_json.as_ref().cloned())
    } else {
        payload
            .body_json
            .as_ref()
            .cloned()
            .or_else(|| decode_body_for_storage(payload.body_base64.as_deref()))
    };
    let has_provider_response = provider_response_full.is_some();
    let client_response = payload.client_body_json.as_ref().cloned();
    let has_client_response = client_response.is_some();
    let provider_response_body_state = Some(UsageBodyCaptureState::from_capture_parts(
        has_provider_response,
        false,
        false,
    ));
    let client_response_body_state = Some(UsageBodyCaptureState::from_capture_parts(
        has_client_response,
        false,
        false,
    ));
    let context = payload.report_context.as_ref().and_then(Value::as_object);
    let provider_response_headers = context_usage_value(context, "provider_response_headers")
        .or_else(|| headers_to_json(&payload.headers));
    let client_response_headers = context_usage_value(context, "client_response_headers")
        .or_else(|| headers_to_json(&payload.headers));
    let standardized_usage = kiro_simulated_cache_standardized_usage_from_context(context);
    SyncTerminalUsagePayloadSeed {
        report_kind: payload.report_kind.clone(),
        status_code: payload.status_code,
        response_time_ms: payload
            .telemetry
            .as_ref()
            .and_then(|value| value.elapsed_ms),
        first_byte_time_ms: payload.telemetry.as_ref().and_then(|value| value.ttfb_ms),
        provider_response_headers,
        client_response_headers,
        provider_response_full,
        provider_response_body_state,
        client_response,
        client_response_body_state,
        standardized_usage,
        capture_metadata: build_payload_body_capture_metadata(
            payload.body_base64.as_deref(),
            None,
            provider_response_body_state,
            client_response_body_state,
        ),
    }
}

fn body_json_has_terminal_error(body_json: Option<&Value>) -> bool {
    body_json
        .and_then(|value| value.get("error"))
        .is_some_and(|error| !error.is_null())
}

pub fn build_stream_terminal_usage_payload_seed(
    payload: &GatewayStreamReportRequest,
) -> StreamTerminalUsagePayloadSeed {
    let context = payload.report_context.as_ref().and_then(Value::as_object);
    let provider_response_headers = context_usage_value(context, "provider_response_headers")
        .or_else(|| headers_to_json(&payload.headers));
    let client_response_headers = headers_to_json(&payload.headers);
    let observed_stream_finish = payload
        .terminal_summary
        .as_ref()
        .map(|summary| summary.observed_finish);
    let terminal_error_message = payload
        .terminal_summary
        .as_ref()
        .and_then(|summary| summary.parser_error.clone())
        .map(|message| message.trim().to_string())
        .filter(|message| !message.is_empty());
    StreamTerminalUsagePayloadSeed {
        report_kind: payload.report_kind.clone(),
        status_code: payload.status_code,
        response_time_ms: payload
            .telemetry
            .as_ref()
            .and_then(|value| value.elapsed_ms),
        first_byte_time_ms: payload.telemetry.as_ref().and_then(|value| value.ttfb_ms),
        provider_response_headers,
        client_response_headers,
        provider_response_full: decode_body_for_storage(payload.provider_body_base64.as_deref()),
        provider_response_body_state: payload.provider_body_state,
        client_response: decode_body_for_storage(payload.client_body_base64.as_deref()),
        client_response_body_state: payload.client_body_state,
        standardized_usage: payload
            .terminal_summary
            .as_ref()
            .and_then(|summary| summary.standardized_usage.clone()),
        provider_actual_service_tier: payload
            .terminal_summary
            .as_ref()
            .and_then(|summary| summary.provider_actual_service_tier.clone()),
        observed_stream_finish,
        terminal_error_message,
        capture_metadata: build_payload_body_capture_metadata(
            payload.provider_body_base64.as_deref(),
            payload.client_body_base64.as_deref(),
            payload.provider_body_state,
            payload.client_body_state,
        ),
    }
}

pub fn build_sync_terminal_usage_seed(
    context_seed: TerminalUsageContextSeed,
    payload_seed: SyncTerminalUsagePayloadSeed,
) -> TerminalUsageSeed {
    let SyncTerminalUsagePayloadSeed {
        report_kind,
        status_code,
        response_time_ms,
        first_byte_time_ms,
        provider_response_headers,
        client_response_headers,
        provider_response_full,
        provider_response_body_state,
        client_response,
        client_response_body_state,
        standardized_usage,
        capture_metadata,
    } = payload_seed;
    let derived_standardized_usage = provider_response_full
        .as_ref()
        .map(|response| map_usage_from_response(response, context_seed.provider_contract.as_str()));
    // Context usage here is Kiro's locally simulated input/cache usage. A
    // standard response may still contribute independently reported output.
    let token_measurement_source =
        if standardized_usage.is_some() && context_seed.token_measurement_source != "estimated" {
            if derived_standardized_usage
                .as_ref()
                .is_some_and(|usage| usage.output_tokens > 0 || usage.reasoning_tokens > 0)
            {
                "mixed"
            } else {
                "estimated"
            }
        } else {
            context_seed.token_measurement_source
        };
    let standardized_usage =
        merge_standardized_usage_with_context_cache(standardized_usage, derived_standardized_usage);
    let terminal_state = infer_sync_terminal_state(
        report_kind.as_str(),
        status_code,
        provider_response_full.as_ref(),
    );
    let request_metadata = refresh_provider_response_body_metadata(
        context_seed.request_metadata,
        provider_response_full.as_ref(),
    );
    let request_metadata = refresh_provider_response_model_metadata(
        request_metadata,
        context_seed.request_body.as_ref(),
        context_seed.body_states.request_body_state,
        Some(context_seed.client_contract.as_str()),
        provider_response_full.as_ref(),
        provider_response_body_state,
        Some(context_seed.provider_contract.as_str()),
    );

    TerminalUsageSeed {
        token_measurement_source,
        terminal_state,
        client_contract: context_seed.client_contract,
        provider_contract: context_seed.provider_contract,
        request_id: context_seed.request_id,
        user_id: context_seed.user_id,
        api_key_id: context_seed.api_key_id,
        username: context_seed.username,
        api_key_name: context_seed.api_key_name,
        provider_name: context_seed.provider_name,
        model: context_seed.model,
        target_model: context_seed.target_model,
        model_id: context_seed.model_id,
        global_model_id: context_seed.global_model_id,
        provider_id: context_seed.provider_id,
        provider_endpoint_id: context_seed.provider_endpoint_id,
        provider_api_key_id: context_seed.provider_api_key_id,
        request_type: context_seed.request_type,
        has_format_conversion: context_seed.has_format_conversion,
        is_stream: context_seed.is_stream,
        status_code,
        terminal_error_message: None,
        terminal_failure_category: None,
        response_time_ms,
        first_byte_time_ms,
        request_headers: context_seed.request_headers,
        request_body: context_seed.request_body,
        provider_request_headers: context_seed.provider_request_headers,
        provider_request: context_seed.provider_request,
        body_refs: context_seed.body_refs,
        body_states: UsageBodyStatesSeed {
            request_body_state: context_seed.body_states.request_body_state,
            provider_request_body_state: context_seed.body_states.provider_request_body_state,
            response_body_state: provider_response_body_state,
            client_response_body_state,
        },
        routing: context_seed.routing,
        provider_response_headers,
        provider_response: provider_response_full,
        client_response_headers,
        client_response,
        request_metadata,
        audit_payload: capture_metadata,
        standardized_usage,
    }
}

fn merge_standardized_usage_with_context_cache(
    context_usage: Option<StandardizedUsage>,
    derived_usage: Option<StandardizedUsage>,
) -> Option<StandardizedUsage> {
    let Some(context_usage) = context_usage else {
        return derived_usage;
    };

    let mut usage = derived_usage.unwrap_or_default();
    usage.input_tokens = context_usage.input_tokens;
    if context_usage.cache_creation_tokens > 0 {
        usage.cache_creation_tokens = context_usage.cache_creation_tokens;
    }
    if context_usage.cache_read_tokens > 0 {
        usage.cache_read_tokens = context_usage.cache_read_tokens;
    }
    Some(usage)
}

pub fn build_stream_terminal_usage_seed(
    context_seed: TerminalUsageContextSeed,
    payload_seed: StreamTerminalUsagePayloadSeed,
    cancelled: bool,
) -> TerminalUsageSeed {
    let StreamTerminalUsagePayloadSeed {
        report_kind,
        status_code,
        response_time_ms,
        first_byte_time_ms,
        provider_response_headers,
        client_response_headers,
        provider_response_full,
        provider_response_body_state,
        mut client_response,
        mut client_response_body_state,
        standardized_usage,
        provider_actual_service_tier,
        observed_stream_finish,
        terminal_error_message,
        capture_metadata,
    } = payload_seed;
    let standardized_usage = standardized_usage.or_else(|| {
        provider_response_full.as_ref().map(|response| {
            map_usage_from_response(response, context_seed.provider_contract.as_str())
        })
    });
    let captured_terminal_state = captured_stream_terminal_state(
        report_kind.as_str(),
        context_seed.client_contract.as_str(),
        context_seed.provider_contract.as_str(),
        provider_response_full.as_ref(),
        provider_response_body_state,
        client_response.as_ref(),
        client_response_body_state,
    );
    let requires_observed_terminal_event = stream_usage_requires_observed_terminal_event(
        report_kind.as_str(),
        context_seed.client_contract.as_str(),
        context_seed.provider_contract.as_str(),
    );
    let empty_required_capture_missing_terminal = stream_empty_required_captures_missing_terminal(
        report_kind.as_str(),
        context_seed.client_contract.as_str(),
        context_seed.provider_contract.as_str(),
        provider_response_full.as_ref(),
        provider_response_body_state,
        client_response.as_ref(),
        client_response_body_state,
    );
    let observed_stream_finish = observed_stream_finish
        .or_else(|| {
            captured_terminal_state.map(|state| state != StreamCapturedTerminalState::Missing)
        })
        .or_else(|| empty_required_capture_missing_terminal.then_some(false));
    let missing_observed_finish = matches!(observed_stream_finish, Some(false))
        && (requires_observed_terminal_event
            || !standardized_usage
                .as_ref()
                .is_some_and(StandardizedUsage::has_token_signal));
    let captured_terminal_failure = matches!(
        captured_terminal_state,
        Some(StreamCapturedTerminalState::Failed)
    );
    let terminal_error_message = terminal_error_message
        .or_else(|| {
            provider_response_full
                .as_ref()
                .and_then(extract_explicit_error_message_from_json)
        })
        .or_else(|| {
            client_response
                .as_ref()
                .and_then(extract_explicit_error_message_from_json)
        })
        .or_else(|| captured_terminal_failure.then(|| STREAM_TERMINAL_ERROR_MESSAGE.to_string()));
    let terminal_failure_category = if terminal_error_message.is_some() {
        Some(STREAM_TERMINAL_ERROR_CATEGORY.to_string())
    } else if missing_observed_finish {
        Some(STREAM_MISSING_TERMINAL_EVENT_CATEGORY.to_string())
    } else {
        None
    };
    let terminal_error_message = terminal_error_message.or_else(|| {
        missing_observed_finish.then(|| STREAM_MISSING_TERMINAL_EVENT_MESSAGE.to_string())
    });
    if client_response.is_none() {
        if let (Some(message), Some(category)) = (
            terminal_error_message.as_deref(),
            terminal_failure_category.as_deref(),
        ) {
            client_response = Some(build_stream_terminal_error_client_response(
                category,
                message,
                status_code,
                provider_response_full.as_ref(),
            ));
            client_response_body_state = Some(UsageBodyCaptureState::Inline);
        }
    }
    let terminal_state = infer_stream_terminal_state(
        report_kind.as_str(),
        status_code,
        cancelled,
        missing_observed_finish,
        terminal_error_message.is_some(),
    );
    let request_metadata = refresh_provider_response_body_metadata(
        context_seed.request_metadata,
        provider_response_full.as_ref(),
    );
    let request_metadata = refresh_provider_response_model_metadata(
        request_metadata,
        context_seed.request_body.as_ref(),
        context_seed.body_states.request_body_state,
        Some(context_seed.client_contract.as_str()),
        provider_response_full.as_ref(),
        provider_response_body_state,
        Some(context_seed.provider_contract.as_str()),
    );
    // The parser's terminal summary is authoritative when a response body is truncated or the
    // body and summary disagree; attach it after the body refresh so it wins.
    let request_metadata = attach_provider_actual_service_tier_metadata(
        request_metadata,
        provider_actual_service_tier.as_deref(),
    );

    TerminalUsageSeed {
        token_measurement_source: context_seed.token_measurement_source,
        terminal_state,
        client_contract: context_seed.client_contract,
        provider_contract: context_seed.provider_contract,
        request_id: context_seed.request_id,
        user_id: context_seed.user_id,
        api_key_id: context_seed.api_key_id,
        username: context_seed.username,
        api_key_name: context_seed.api_key_name,
        provider_name: context_seed.provider_name,
        model: context_seed.model,
        target_model: context_seed.target_model,
        model_id: context_seed.model_id,
        global_model_id: context_seed.global_model_id,
        provider_id: context_seed.provider_id,
        provider_endpoint_id: context_seed.provider_endpoint_id,
        provider_api_key_id: context_seed.provider_api_key_id,
        request_type: context_seed.request_type,
        has_format_conversion: context_seed.has_format_conversion,
        is_stream: context_seed.is_stream,
        status_code,
        terminal_error_message,
        terminal_failure_category,
        response_time_ms,
        first_byte_time_ms,
        request_headers: context_seed.request_headers,
        request_body: context_seed.request_body,
        provider_request_headers: context_seed.provider_request_headers,
        provider_request: context_seed.provider_request,
        body_refs: context_seed.body_refs,
        body_states: UsageBodyStatesSeed {
            request_body_state: context_seed.body_states.request_body_state,
            provider_request_body_state: context_seed.body_states.provider_request_body_state,
            response_body_state: provider_response_body_state,
            client_response_body_state,
        },
        routing: context_seed.routing,
        provider_response_headers,
        provider_response: provider_response_full,
        client_response_headers,
        client_response,
        request_metadata,
        audit_payload: capture_metadata,
        standardized_usage,
    }
}

pub fn build_usage_event_data_seed(
    plan: &ExecutionPlan,
    report_context: Option<&Value>,
) -> UsageEventData {
    build_usage_event_data_seed_with_detail(plan, report_context, RequestBodyCapture::Keep)
}

/// Builds the same seed as [`build_usage_event_data_seed`] without keeping the
/// request bodies.
///
/// This is for a caller that has to hold a seed for the whole life of an attempt
/// so it can still write a terminal row if the attempt is dropped: a request body
/// can be megabytes, and holding one per in-flight attempt is far more expensive
/// than the row it would eventually capture. Every capture state, body reference
/// and derived request fact is still computed from the real plan and report
/// context, so the resulting terminal write preserves the capture an earlier
/// non-terminal write recorded rather than clearing it.
pub fn build_usage_event_data_seed_describing_request_bodies(
    plan: &ExecutionPlan,
    report_context: Option<&Value>,
) -> UsageEventData {
    build_usage_event_data_seed_with_detail(plan, report_context, RequestBodyCapture::Describe)
}

fn build_usage_event_data_seed_with_detail(
    plan: &ExecutionPlan,
    report_context: Option<&Value>,
    capture: RequestBodyCapture,
) -> UsageEventData {
    let context = report_context.and_then(Value::as_object);
    let routing = build_runtime_routing_seed(plan, context);
    let request_capture = build_runtime_request_capture_seed(plan, context, capture);
    let api_format = context_string(context, "client_api_format")
        .or_else(|| non_empty_str(Some(plan.client_api_format.as_str())));
    let endpoint_api_format = context_string(context, "provider_api_format")
        .or_else(|| non_empty_str(Some(plan.provider_api_format.as_str())));
    let model = context_string(context, "model")
        .or_else(|| non_empty_str(plan.model_name.as_deref()))
        .unwrap_or_else(|| "unknown".to_string());
    let provider_name = context_string(context, "provider_name")
        .or_else(|| non_empty_str(plan.provider_name.as_deref()))
        .unwrap_or_else(|| "unknown".to_string());
    let request_type = Some(infer_request_type_from_contracts(
        api_format.as_deref(),
        endpoint_api_format.as_deref(),
        request_capture
            .provider_request
            .as_ref()
            .or_else(|| provider_request_body_ref_for_inference(plan, context)),
    ));
    let api_family = api_format
        .as_deref()
        .and_then(infer_api_family)
        .map(ToOwned::to_owned);
    let endpoint_kind = api_format
        .as_deref()
        .and_then(infer_endpoint_kind)
        .map(ToOwned::to_owned);
    let provider_api_family = endpoint_api_format
        .as_deref()
        .and_then(infer_api_family)
        .map(ToOwned::to_owned);
    let provider_endpoint_kind = endpoint_api_format
        .as_deref()
        .and_then(infer_endpoint_kind)
        .map(ToOwned::to_owned);
    let request_metadata = merge_usage_request_metadata_owned(
        build_usage_request_metadata_seed(plan, context),
        build_runtime_request_metadata_seed_from_parts(
            plan,
            context,
            request_capture.request_has_inline_body,
            request_capture.request_body_ref.as_deref(),
            request_capture.provider_request_has_inline_body,
            request_capture.provider_request_body_ref.as_deref(),
            plan.body.body_bytes_b64.as_deref(),
        ),
    );
    sanitize_usage_event_data(UsageEventData {
        user_id: context_string(context, "user_id"),
        api_key_id: context_string(context, "api_key_id"),
        username: context_string(context, "username"),
        api_key_name: context_string(context, "api_key_name"),
        provider_name,
        model,
        target_model: context_string(context, "mapped_model"),
        model_id: context_string(context, "model_id"),
        global_model_id: context_string(context, "global_model_id"),
        provider_id: context_string(context, "provider_id")
            .or_else(|| non_empty_str(Some(plan.provider_id.as_str()))),
        provider_endpoint_id: context_string(context, "endpoint_id")
            .or_else(|| non_empty_str(Some(plan.endpoint_id.as_str()))),
        provider_api_key_id: context_string(context, "key_id")
            .or_else(|| non_empty_str(Some(plan.key_id.as_str()))),
        request_type,
        api_format,
        api_family,
        endpoint_kind,
        endpoint_api_format,
        provider_api_family,
        provider_endpoint_kind,
        has_format_conversion: context_bool(context, "needs_conversion"),
        is_stream: Some(plan.stream),
        request_headers: context_usage_value(context, "original_headers"),
        request_body: request_capture.request_body,
        request_body_ref: request_capture.request_body_ref,
        request_body_state: request_capture.body_states.request_body_state,
        provider_request_headers: context_usage_value(context, "provider_request_headers")
            .or_else(|| headers_to_json(&plan.headers)),
        provider_request_body: request_capture.provider_request,
        provider_request_body_ref: request_capture.provider_request_body_ref,
        provider_request_body_state: request_capture.body_states.provider_request_body_state,
        response_body_ref: context_string(context, "response_body_ref"),
        response_body_state: request_capture.body_states.response_body_state,
        client_response_body_ref: context_string(context, "client_response_body_ref"),
        client_response_body_state: request_capture.body_states.client_response_body_state,
        candidate_id: routing.candidate_id,
        candidate_index: routing.candidate_index,
        key_name: routing.key_name,
        planner_kind: routing.planner_kind,
        route_family: routing.route_family,
        route_kind: routing.route_kind,
        execution_path: routing.execution_path,
        local_execution_runtime_miss_reason: routing.local_execution_runtime_miss_reason,
        request_metadata,
        ..UsageEventData::default()
    })
}
