//! Measure and format captured body sizes.

use super::context::context_value_ref;
use crate::body_capture::decoded_base64_len_hint;
use aether_contracts::ExecutionPlan;
use serde_json::{Map, Value};

pub(super) fn build_runtime_body_size_metadata(
    plan: &ExecutionPlan,
    context: Option<&Map<String, Value>>,
) -> Option<Value> {
    let client_body_bytes =
        context_value_ref(context, "original_request_body").and_then(captured_body_size_bytes);
    let provider_body_bytes = plan_body_size_bytes(plan);
    if client_body_bytes.is_none() && provider_body_bytes.is_none() {
        return None;
    }

    let mut metadata = Map::new();
    if let Some(bytes) = client_body_bytes {
        metadata.insert(
            "client_request_body".to_string(),
            Value::String(format_data_size(bytes)),
        );
    }
    if let Some(bytes) = provider_body_bytes {
        metadata.insert(
            "provider_request_body".to_string(),
            Value::String(format_data_size(bytes)),
        );
    }
    if let (Some(client_bytes), Some(provider_bytes)) = (client_body_bytes, provider_body_bytes) {
        if let Some(ratio) = format_size_ratio(provider_bytes, client_bytes) {
            metadata.insert("provider_over_client".to_string(), Value::String(ratio));
        }
    }
    metadata.insert(
        "basis".to_string(),
        Value::String("serialized gateway request bodies after normalization".to_string()),
    );

    Some(Value::Object(metadata))
}

pub(super) fn build_runtime_body_size_request_metadata(
    plan: &ExecutionPlan,
    context: Option<&Map<String, Value>>,
) -> Option<Value> {
    let body_size = build_runtime_body_size_metadata(plan, context)?;
    let mut metadata = Map::new();
    metadata.insert("body_size".to_string(), body_size);
    Some(Value::Object(metadata))
}

fn captured_body_size_bytes(value: &Value) -> Option<u64> {
    if value.is_null() {
        return None;
    }
    if let Some(body_base64) = value
        .as_object()
        .and_then(|object| object.get("body_bytes_b64"))
        .and_then(Value::as_str)
    {
        return decoded_base64_len_hint(body_base64);
    }
    json_serialized_len(value)
}

fn plan_body_size_bytes(plan: &ExecutionPlan) -> Option<u64> {
    if let Some(body_base64) = plan.body.body_bytes_b64.as_deref() {
        return decoded_base64_len_hint(body_base64);
    }
    plan.body.json_body.as_ref().and_then(json_serialized_len)
}

fn json_serialized_len(value: &Value) -> Option<u64> {
    serde_json::to_vec(value)
        .ok()
        .and_then(|bytes| u64::try_from(bytes.len()).ok())
}

fn format_data_size(bytes: u64) -> String {
    const KIB: f64 = 1024.0;
    const MIB: f64 = KIB * 1024.0;
    const GIB: f64 = MIB * 1024.0;

    let bytes = bytes as f64;
    let (value, unit) = if bytes >= GIB {
        (bytes / GIB, "GB")
    } else if bytes >= MIB {
        (bytes / MIB, "MB")
    } else {
        (bytes / KIB, "KB")
    };
    format!("{} {}", format_compact_decimal(value), unit)
}

fn format_size_ratio(numerator: u64, denominator: u64) -> Option<String> {
    if denominator == 0 {
        return None;
    }
    Some(format!(
        "{}x",
        format_compact_decimal(numerator as f64 / denominator as f64)
    ))
}

fn format_compact_decimal(value: f64) -> String {
    let digits = if value >= 100.0 {
        0
    } else if value >= 10.0 {
        1
    } else {
        2
    };
    let formatted = format!("{value:.digits$}");
    formatted
        .trim_end_matches('0')
        .trim_end_matches('.')
        .to_string()
}
