//! Bound request capture and sanitize sensitive fields before storage.

use crate::request_metadata::sanitize_usage_request_metadata;
use crate::UsageEventData;
use aether_contracts::ExecutionPlan;
use serde_json::{json, Map, Value};
use std::collections::BTreeMap;

pub(super) const MAX_USAGE_CAPTURE_DEPTH: usize = 64;
const MAX_USAGE_CAPTURE_NODES: usize = 20_000;
pub(super) const MAX_USAGE_CAPTURE_BYTES: usize = 64 * 1024;

fn capture_usage_storage_value(value: Value) -> Value {
    if usage_capture_within_limits(&value) {
        return value;
    }
    json!({
        "truncated": true,
        "reason": "usage_capture_limits_exceeded",
        "max_depth": MAX_USAGE_CAPTURE_DEPTH,
        "max_nodes": MAX_USAGE_CAPTURE_NODES,
        "max_bytes": MAX_USAGE_CAPTURE_BYTES,
        "value_kind": usage_value_kind(&value),
    })
}

pub(super) fn plan_json_body_capture_for_usage(plan: &ExecutionPlan) -> Option<Value> {
    if plan.body.body_ref.is_some() || plan.body.body_bytes_b64.is_some() {
        return None;
    }
    clone_usage_body_value(plan.body.json_body.as_ref())
}

pub(super) fn clone_usage_capture_value(value: Option<&Value>) -> Option<Value> {
    value.cloned().map(capture_usage_storage_value)
}

pub(super) fn clone_usage_body_value(value: Option<&Value>) -> Option<Value> {
    value.cloned().map(mask_sensitive_body_fields)
}

fn sanitize_usage_event_capture_fields(mut data: UsageEventData) -> UsageEventData {
    data.request_headers = sanitize_usage_header_capture(data.request_headers);
    data.request_body_ref = sanitize_usage_body_ref(data.request_body_ref);
    data.provider_request_headers = sanitize_usage_header_capture(data.provider_request_headers);
    data.provider_request_body_ref = sanitize_usage_body_ref(data.provider_request_body_ref);
    data.response_headers = sanitize_usage_header_capture(data.response_headers);
    data.response_body_ref = sanitize_usage_body_ref(data.response_body_ref);
    data.client_response_headers = sanitize_usage_header_capture(data.client_response_headers);
    data.client_response_body_ref = sanitize_usage_body_ref(data.client_response_body_ref);
    data
}

pub(super) fn sanitize_usage_event_capture_fields_trusted(data: UsageEventData) -> UsageEventData {
    sanitize_usage_event_capture_fields(data)
}

pub(super) fn sanitize_usage_event_data(mut data: UsageEventData) -> UsageEventData {
    data = sanitize_usage_event_capture_fields(data);
    data.request_metadata = sanitize_usage_request_metadata(data.request_metadata);
    data
}

pub(super) fn sanitize_usage_header_capture(value: Option<Value>) -> Option<Value> {
    validate_usage_headers_in_json_value(value).map(capture_usage_storage_value)
}

pub(super) fn trim_owned_non_empty_string(value: String) -> Option<String> {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return None;
    }
    if trimmed.len() == value.len() {
        return Some(value);
    }
    Some(trimmed.to_string())
}

fn sanitize_usage_body_ref(value: Option<String>) -> Option<String> {
    value.and_then(trim_owned_non_empty_string)
}

fn usage_capture_within_limits(value: &Value) -> bool {
    let mut nodes = 0usize;
    let mut estimated_bytes = 0usize;
    let mut stack = vec![(value, 1usize)];

    while let Some((current, depth)) = stack.pop() {
        nodes = nodes.saturating_add(1);
        estimated_bytes = estimated_bytes.saturating_add(usage_value_size_hint(current));
        if depth > MAX_USAGE_CAPTURE_DEPTH
            || nodes > MAX_USAGE_CAPTURE_NODES
            || estimated_bytes > MAX_USAGE_CAPTURE_BYTES
        {
            return false;
        }
        match current {
            Value::Array(items) => {
                estimated_bytes = estimated_bytes.saturating_add(items.len().saturating_mul(2));
                for item in items.iter().rev() {
                    stack.push((item, depth + 1));
                }
            }
            Value::Object(object) => {
                estimated_bytes = estimated_bytes
                    .saturating_add(object.len().saturating_mul(3))
                    .saturating_add(
                        object
                            .keys()
                            .map(|key| key.len().saturating_add(2))
                            .sum::<usize>(),
                    );
                for item in object.values() {
                    stack.push((item, depth + 1));
                }
            }
            _ => {}
        }
    }

    true
}

fn usage_value_kind(value: &Value) -> &'static str {
    match value {
        Value::Null => "null",
        Value::Bool(_) => "bool",
        Value::Number(_) => "number",
        Value::String(_) => "string",
        Value::Array(_) => "array",
        Value::Object(_) => "object",
    }
}

fn usage_value_size_hint(value: &Value) -> usize {
    match value {
        Value::Null => 4,
        Value::Bool(false) => 5,
        Value::Bool(true) => 4,
        Value::Number(number) => number.to_string().len(),
        Value::String(text) => text.len().saturating_add(2),
        Value::Array(_) | Value::Object(_) => 2,
    }
}

pub(super) fn non_empty_str(value: Option<&str>) -> Option<String> {
    value
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(ToOwned::to_owned)
}

pub(super) fn headers_to_json(headers: &BTreeMap<String, String>) -> Option<Value> {
    if headers.is_empty() {
        return None;
    }
    Some(Value::Object(Map::from_iter(headers.iter().map(
        |(key, value)| (key.clone(), Value::String(value.clone())),
    ))))
}

const REDACTED_USAGE_VALUE: &str = "[redacted]";

fn mask_sensitive_header_value(_value: &str) -> String {
    REDACTED_USAGE_VALUE.to_string()
}

/// Non-object values cannot be established as a valid header map and are
/// discarded instead of being persisted verbatim.
pub(super) fn validate_usage_headers_in_json_value(value: Option<Value>) -> Option<Value> {
    aether_data_contracts::repository::usage::sanitize_usage_headers_for_persistence(value)
}

pub(super) fn mask_sensitive_body_fields(mut value: Value) -> Value {
    mask_sensitive_body_fields_in_place(&mut value);
    value
}

fn mask_sensitive_body_fields_in_place(value: &mut Value) {
    match value {
        Value::Object(object) => {
            for (key, value) in object.iter_mut() {
                if is_sensitive_body_key(key) {
                    let replacement = if value.is_null() {
                        Value::Null
                    } else if let Some(text) = value.as_str() {
                        Value::String(mask_sensitive_header_value(text))
                    } else {
                        Value::String(mask_sensitive_header_value(&value.to_string()))
                    };
                    *value = replacement;
                } else {
                    mask_sensitive_body_fields_in_place(value);
                }
            }
        }
        Value::Array(items) => {
            for item in items {
                mask_sensitive_body_fields_in_place(item);
            }
        }
        _ => {}
    }
}

fn is_sensitive_body_key(key: &str) -> bool {
    let normalized = key
        .chars()
        .filter(|ch| ch.is_ascii_alphanumeric())
        .collect::<String>()
        .to_ascii_lowercase();
    is_sensitive_token_body_key(&normalized)
        || normalized.contains("apikey")
        || normalized.contains("password")
        || normalized.contains("authorization")
        || normalized.contains("secret")
        || normalized == "cookie"
}

fn is_sensitive_token_body_key(normalized: &str) -> bool {
    if !normalized.contains("token") || is_token_quantity_body_key(normalized) {
        return false;
    }

    normalized == "token" || normalized.ends_with("token")
}

fn is_token_quantity_body_key(normalized: &str) -> bool {
    normalized.ends_with("tokens")
        || normalized.ends_with("tokencount")
        || normalized.ends_with("tokenlimit")
        || matches!(
            normalized,
            "maxtoken"
                | "maxcompletiontoken"
                | "maxoutputtoken"
                | "inputtoken"
                | "outputtoken"
                | "completiontoken"
                | "prompttoken"
                | "totaltoken"
                | "reasoningtoken"
                | "cachedtoken"
        )
}
