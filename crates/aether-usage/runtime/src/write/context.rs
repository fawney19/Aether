//! Read request context and infer request type, family and endpoint.

use super::capture::{clone_usage_body_value, clone_usage_capture_value};
use crate::StandardizedUsage;
use aether_contracts::ExecutionPlan;
use serde_json::{Map, Value};

pub(super) fn context_string(context: Option<&Map<String, Value>>, key: &str) -> Option<String> {
    context
        .and_then(|value| value.get(key))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(ToOwned::to_owned)
}

pub(super) fn context_u64(context: Option<&Map<String, Value>>, key: &str) -> Option<u64> {
    context.and_then(|value| {
        value.get(key).and_then(|raw| {
            raw.as_u64()
                .or_else(|| raw.as_i64().and_then(|number| u64::try_from(number).ok()))
        })
    })
}

pub(super) fn routing_u64_from_metadata(value: Option<&Value>, key: &str) -> Option<u64> {
    value
        .and_then(Value::as_object)
        .and_then(|object| object.get(key))
        .and_then(|raw| {
            raw.as_u64()
                .or_else(|| raw.as_i64().and_then(|number| u64::try_from(number).ok()))
        })
}

pub(super) fn context_bool(context: Option<&Map<String, Value>>, key: &str) -> Option<bool> {
    context
        .and_then(|value| value.get(key))
        .and_then(Value::as_bool)
}

pub(super) fn context_value_ref<'a>(
    context: Option<&'a Map<String, Value>>,
    key: &str,
) -> Option<&'a Value> {
    context.and_then(|value| value.get(key))
}

pub(super) fn context_value(context: Option<&Map<String, Value>>, key: &str) -> Option<Value> {
    context.and_then(|value| value.get(key)).cloned()
}

pub(super) fn context_usage_value(
    context: Option<&Map<String, Value>>,
    key: &str,
) -> Option<Value> {
    match context_value_ref(context, key) {
        Some(Value::Null) | None => None,
        Some(value) => clone_usage_capture_value(Some(value)),
    }
}

pub(super) fn context_body_value(context: Option<&Map<String, Value>>, key: &str) -> Option<Value> {
    match context_value_ref(context, key) {
        Some(Value::Null) | None => None,
        Some(value) => clone_usage_body_value(Some(value)),
    }
}

pub(super) fn kiro_simulated_cache_standardized_usage_from_context(
    context: Option<&Map<String, Value>>,
) -> Option<StandardizedUsage> {
    let enabled = context_bool(context, "kiro_simulated_cache_enabled").unwrap_or(false);
    if !enabled {
        return None;
    }

    let input_tokens = context_u64(context, "input_tokens")?;
    let cache_creation_tokens = context_u64(context, "cache_creation_input_tokens").unwrap_or(0);
    let cache_read_tokens = context_u64(context, "cache_read_input_tokens").unwrap_or(0);
    if cache_creation_tokens == 0 && cache_read_tokens == 0 {
        return None;
    }

    let billed_input_tokens = input_tokens
        .saturating_sub(cache_creation_tokens)
        .saturating_sub(cache_read_tokens);
    let mut usage = StandardizedUsage::new();
    usage.input_tokens = billed_input_tokens as i64;
    usage.cache_creation_tokens = cache_creation_tokens as i64;
    usage.cache_read_tokens = cache_read_tokens as i64;
    Some(usage)
}

pub(super) fn context_has_inline_body(context: Option<&Map<String, Value>>, key: &str) -> bool {
    matches!(context_value_ref(context, key), Some(value) if !value.is_null())
}

pub(super) fn plan_has_inline_json_body_for_usage(plan: &ExecutionPlan) -> bool {
    plan.body.body_ref.is_none()
        && plan.body.body_bytes_b64.is_none()
        && plan.body.json_body.is_some()
}

fn infer_request_type(api_format: Option<&str>) -> String {
    match infer_endpoint_kind(api_format.unwrap_or_default()) {
        Some("video") => "video".to_string(),
        Some("image") => "image".to_string(),
        _ => "chat".to_string(),
    }
}

pub(super) fn infer_request_type_from_contracts(
    client_api_format: Option<&str>,
    provider_api_format: Option<&str>,
    provider_request: Option<&Value>,
) -> String {
    let empty_body = Value::Null;
    let provider_request = provider_request.unwrap_or(&empty_body);
    for api_format in [provider_api_format, client_api_format]
        .into_iter()
        .flatten()
    {
        if let Some(operation) =
            aether_ai_formats::openai_responses_request_operation(api_format, provider_request)
        {
            return operation.to_string();
        }
    }
    if matches!(
        infer_endpoint_kind(provider_api_format.unwrap_or_default()),
        Some("image")
    ) {
        return "image".to_string();
    }
    infer_request_type(client_api_format)
}

pub(super) fn infer_api_family(api_format: &str) -> Option<&str> {
    api_format.split_once(':').map(|(family, _)| family)
}

pub(super) fn infer_endpoint_kind(api_format: &str) -> Option<&str> {
    api_format.split_once(':').map(|(_, kind)| kind)
}
