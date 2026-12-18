//! Record measured usage and image dimensions with their source.

use super::context::infer_endpoint_kind;
use super::response::extract_token_counts_from_value;
use super::tokens::{apply_request_cache_usage_estimate, estimate_request_usage, positive_tokens};
use crate::{StandardizedUsage, UsageEventData};
use serde_json::{json, Map, Value};

pub(super) fn apply_standardized_usage_seed(
    usage: &StandardizedUsage,
    data: &mut UsageEventData,
    token_source: &str,
) {
    let token_source = usage
        .token_source
        .map(|source| source.as_str())
        .unwrap_or(token_source);
    // Dimensions such as image_count are not evidence of measured tokens.
    if [
        usage.input_tokens,
        usage.output_tokens,
        usage.cache_creation_tokens,
        usage.cache_creation_ephemeral_5m_tokens,
        usage.cache_creation_ephemeral_1h_tokens,
        usage.cache_read_tokens,
        usage.reasoning_tokens,
    ]
    .into_iter()
    .any(|tokens| tokens > 0)
    {
        mark_analytics_measurement(data, token_source);
    }
    if usage.input_tokens > 0 {
        data.input_tokens = Some(usage.input_tokens as u64);
    }
    if usage.output_tokens > 0 {
        data.output_tokens = Some(usage.output_tokens as u64);
    }
    if usage.cache_creation_tokens > 0 {
        data.cache_creation_input_tokens = Some(usage.cache_creation_tokens as u64);
    }
    if usage.cache_creation_ephemeral_5m_tokens > 0 {
        data.cache_creation_ephemeral_5m_input_tokens =
            Some(usage.cache_creation_ephemeral_5m_tokens as u64);
    }
    if usage.cache_creation_ephemeral_1h_tokens > 0 {
        data.cache_creation_ephemeral_1h_input_tokens =
            Some(usage.cache_creation_ephemeral_1h_tokens as u64);
    }
    if usage.cache_read_tokens > 0 {
        data.cache_read_input_tokens = Some(usage.cache_read_tokens as u64);
    }
    let total_tokens = standardized_usage_total_tokens(usage);
    if total_tokens > 0 {
        data.total_tokens = Some(total_tokens);
    }
    apply_standardized_usage_dimensions_seed(usage, data);
}

fn apply_standardized_usage_dimensions_seed(usage: &StandardizedUsage, data: &mut UsageEventData) {
    if usage.dimensions.is_empty() && usage.request_count <= 0 {
        return;
    }

    let mut dimensions = usage
        .dimensions
        .iter()
        .map(|(key, value)| (key.clone(), value.clone()))
        .collect::<Map<String, Value>>();
    if usage.request_count > 0 {
        dimensions
            .entry("request_count".to_string())
            .or_insert_with(|| json!(usage.request_count));
    }
    if dimensions.is_empty() {
        return;
    }

    let mut metadata = match data.request_metadata.take() {
        Some(Value::Object(object)) => object,
        _ => Map::new(),
    };
    let mut existing_dimensions = match metadata.remove("dimensions") {
        Some(Value::Object(object)) => object,
        _ => Map::new(),
    };
    for (key, value) in dimensions {
        existing_dimensions.insert(key, value);
    }
    metadata.insert("dimensions".to_string(), Value::Object(existing_dimensions));
    data.request_metadata = Some(Value::Object(metadata));
}

fn standardized_usage_total_tokens(usage: &StandardizedUsage) -> u64 {
    if let Some(total_tokens) = standardized_usage_explicit_total_tokens(usage) {
        return total_tokens;
    }

    positive_usage_component(usage.input_tokens)
        .saturating_add(positive_usage_component(usage.output_tokens))
        .saturating_add(positive_usage_component(usage.reasoning_tokens))
}

fn standardized_usage_explicit_total_tokens(usage: &StandardizedUsage) -> Option<u64> {
    usage
        .dimensions
        .get("total_tokens")
        .and_then(|value| {
            value
                .as_u64()
                .or_else(|| value.as_i64().and_then(|v| u64::try_from(v).ok()))
        })
        .filter(|value| *value > 0)
}

fn positive_usage_component(value: i64) -> u64 {
    value.max(0) as u64
}

pub(super) fn apply_completed_image_usage_estimate(data: &mut UsageEventData) {
    if !usage_event_data_is_image(data) {
        return;
    }
    apply_completed_image_dimensions(data);
    if data
        .response_body
        .as_ref()
        .and_then(extract_token_counts_from_value)
        .is_some()
    {
        return;
    }
    let request_usage = data
        .provider_request_body
        .as_ref()
        .or(data.request_body.as_ref())
        .and_then(estimate_request_usage);

    if positive_tokens(data.input_tokens) == 0 {
        if let Some(usage) = request_usage.as_ref() {
            data.input_tokens = Some(usage.input_tokens);
            mark_analytics_measurement(data, "estimated");
        }
    }
    apply_request_cache_usage_estimate(data, request_usage.as_ref());
    if positive_tokens(data.total_tokens) == 0 {
        let total_tokens =
            positive_tokens(data.input_tokens).saturating_add(positive_tokens(data.output_tokens));
        if total_tokens > 0 {
            data.total_tokens = Some(total_tokens);
        }
    }
}

pub(super) fn mark_analytics_measurement(data: &mut UsageEventData, source: &str) {
    let mut metadata = data
        .request_metadata
        .take()
        .and_then(|value| value.as_object().cloned())
        .unwrap_or_default();
    let previous = metadata
        .get("analytics_measurement")
        .and_then(|value| value.get("source"))
        .and_then(Value::as_str);
    let source = match previous {
        Some("mixed") => "mixed",
        Some(old) if old != source && old != "unknown" => "mixed",
        _ => source,
    };
    metadata.insert("analytics_measurement".into(), json!({"source":source}));
    data.request_metadata = Some(Value::Object(metadata));
}

fn apply_completed_image_dimensions(data: &mut UsageEventData) {
    let image_count = usage_dimension_i64(data.request_metadata.as_ref(), "image_count")
        .or_else(|| image_response_count(data.response_body.as_ref()))
        .or_else(|| image_request_count(data.provider_request_body.as_ref()))
        .or_else(|| image_request_count(data.request_body.as_ref()));

    if let Some(image_count) = image_count.filter(|value| *value > 0) {
        set_usage_dimension_if_absent(data, "image_count", json!(image_count));
    }

    for (dimension, request_key) in [
        ("image_size", "size"),
        ("image_quality", "quality"),
        ("image_output_format", "output_format"),
    ] {
        if usage_dimension_string(data.request_metadata.as_ref(), dimension).is_some() {
            continue;
        }
        if let Some(value) = image_request_string(data.provider_request_body.as_ref(), request_key)
            .or_else(|| image_request_string(data.request_body.as_ref(), request_key))
        {
            set_usage_dimension_if_absent(data, dimension, json!(value));
        }
    }
}

fn usage_dimension_i64(metadata: Option<&Value>, key: &str) -> Option<i64> {
    metadata
        .and_then(Value::as_object)
        .and_then(|object| object.get("dimensions"))
        .and_then(Value::as_object)
        .and_then(|object| object.get(key))
        .and_then(|value| {
            value
                .as_i64()
                .or_else(|| value.as_u64().and_then(|number| i64::try_from(number).ok()))
        })
}

fn usage_dimension_string(metadata: Option<&Value>, key: &str) -> Option<String> {
    metadata
        .and_then(Value::as_object)
        .and_then(|object| object.get("dimensions"))
        .and_then(Value::as_object)
        .and_then(|object| object.get(key))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(ToOwned::to_owned)
}

fn set_usage_dimension_if_absent(data: &mut UsageEventData, key: &str, value: Value) {
    let mut metadata = match data.request_metadata.take() {
        Some(Value::Object(object)) => object,
        _ => Map::new(),
    };
    let mut dimensions = match metadata.remove("dimensions") {
        Some(Value::Object(object)) => object,
        _ => Map::new(),
    };
    dimensions.entry(key.to_string()).or_insert(value);
    metadata.insert("dimensions".to_string(), Value::Object(dimensions));
    data.request_metadata = Some(Value::Object(metadata));
}

fn image_response_count(value: Option<&Value>) -> Option<i64> {
    let value = value?;
    value
        .get("data")
        .and_then(Value::as_array)
        .map(|items| items.len() as i64)
        .filter(|count| *count > 0)
        .or_else(|| image_result_count(value.get("result")))
}

fn image_result_count(value: Option<&Value>) -> Option<i64> {
    match value? {
        Value::Array(items) => Some(items.len() as i64).filter(|count| *count > 0),
        Value::Object(object) if !object.is_empty() => Some(1),
        Value::String(text) if !text.trim().is_empty() => Some(1),
        _ => None,
    }
}

fn image_request_count(value: Option<&Value>) -> Option<i64> {
    value
        .and_then(|value| value.get("n"))
        .and_then(|value| {
            value
                .as_i64()
                .or_else(|| value.as_u64().and_then(|number| i64::try_from(number).ok()))
        })
        .filter(|count| *count > 0)
}

fn image_request_string(value: Option<&Value>, key: &str) -> Option<String> {
    value
        .and_then(|value| value.get(key))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(ToOwned::to_owned)
}

fn usage_event_data_is_image(data: &UsageEventData) -> bool {
    data.request_type
        .as_deref()
        .is_some_and(|value| value.eq_ignore_ascii_case("image"))
        || data
            .endpoint_kind
            .as_deref()
            .is_some_and(|value| value.eq_ignore_ascii_case("image"))
        || data
            .provider_endpoint_kind
            .as_deref()
            .is_some_and(|value| value.eq_ignore_ascii_case("image"))
        || data
            .endpoint_api_format
            .as_deref()
            .and_then(infer_endpoint_kind)
            .is_some_and(|value| value.eq_ignore_ascii_case("image"))
        || data
            .api_format
            .as_deref()
            .and_then(infer_endpoint_kind)
            .is_some_and(|value| value.eq_ignore_ascii_case("image"))
}
