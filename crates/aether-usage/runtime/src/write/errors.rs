//! Extract client-visible and provider errors from response data.

use super::response::decode_body_for_storage;
use crate::UsageEventType;
use serde_json::{json, Map, Value};

pub(super) fn resolve_error_category(
    status_code: u16,
    event_type: UsageEventType,
    is_stream: bool,
    terminal_failure_category: Option<&str>,
) -> Option<String> {
    match event_type {
        UsageEventType::Cancelled => Some("cancelled".to_string()),
        UsageEventType::Failed if status_code >= 500 => Some("server_error".to_string()),
        UsageEventType::Failed if status_code >= 400 => Some("client_error".to_string()),
        UsageEventType::Failed if status_code >= 300 => Some("redirect".to_string()),
        UsageEventType::Failed if (200..300).contains(&status_code) => terminal_failure_category
            .map(ToOwned::to_owned)
            .or_else(|| is_stream.then(|| "stream_terminal_error".to_string()))
            .or_else(|| Some("non_success_status".to_string())),
        UsageEventType::Failed => Some("non_success_status".to_string()),
        _ => None,
    }
}

pub(super) fn build_stream_terminal_error_client_response(
    category: &str,
    message: &str,
    status_code: u16,
    provider_response: Option<&Value>,
) -> Value {
    let mut error = provider_response
        .and_then(extract_error_object_from_json)
        .unwrap_or_default();
    error
        .entry("type".to_string())
        .or_insert_with(|| Value::String(category.to_string()));
    error
        .entry("message".to_string())
        .or_insert_with(|| Value::String(message.to_string()));
    error
        .entry("upstream_status".to_string())
        .or_insert_with(|| Value::from(status_code));

    json!({ "error": Value::Object(error) })
}

fn extract_error_object_from_json(value: &Value) -> Option<Map<String, Value>> {
    value
        .get("error")
        .and_then(value_to_error_object)
        .or_else(|| {
            value
                .get("response")
                .and_then(|response| response.get("error"))
                .and_then(value_to_error_object)
        })
        .or_else(|| {
            value
                .get("chunks")
                .and_then(Value::as_array)
                .and_then(|chunks| chunks.iter().find_map(extract_error_object_from_json))
        })
}

fn value_to_error_object(value: &Value) -> Option<Map<String, Value>> {
    match value {
        Value::Object(object) => Some(object.clone()),
        Value::String(message) if !message.trim().is_empty() => Some(Map::from_iter([(
            "message".to_string(),
            Value::String(message.trim().to_string()),
        )])),
        _ => None,
    }
}

pub(super) fn resolve_error_message(
    status_code: u16,
    body_json: Option<&Value>,
    body_base64: Option<&str>,
) -> Option<String> {
    let decoded_body = body_json
        .is_none()
        .then(|| decode_body_for_storage(body_base64))
        .flatten();
    let error_body = body_json.or(decoded_body.as_ref());
    let explicit_error_message = error_body.and_then(extract_explicit_error_message_from_json);
    if explicit_error_message.is_some() {
        return explicit_error_message;
    }
    if (200..300).contains(&status_code) {
        return None;
    }

    error_body.and_then(extract_generic_error_message_from_json)
}

pub(super) fn extract_explicit_error_message_from_json(value: &Value) -> Option<String> {
    value
        .get("error")
        .and_then(|error| error.get("message"))
        .and_then(Value::as_str)
        .map(ToOwned::to_owned)
        .or_else(|| {
            value
                .get("response")
                .and_then(|response| response.get("error"))
                .and_then(|error| error.get("message"))
                .and_then(Value::as_str)
                .map(ToOwned::to_owned)
        })
        .or_else(|| {
            value
                .get("response")
                .and_then(|response| response.get("incomplete_details"))
                .and_then(|details| details.get("reason"))
                .and_then(Value::as_str)
                .map(|reason| format!("Response incomplete: {reason}"))
        })
        .or_else(|| extract_stream_error_message_from_chunks(value))
}

fn extract_stream_error_message_from_chunks(value: &Value) -> Option<String> {
    value
        .get("chunks")
        .and_then(Value::as_array)?
        .iter()
        .find_map(extract_explicit_error_message_from_json)
}

fn extract_generic_error_message_from_json(value: &Value) -> Option<String> {
    extract_explicit_error_message_from_json(value).or_else(|| {
        value
            .get("message")
            .and_then(Value::as_str)
            .map(ToOwned::to_owned)
    })
}
