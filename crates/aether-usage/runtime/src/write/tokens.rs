//! Read token counters and estimate missing cache usage.

use crate::UsageEventData;
use serde_json::Value;

pub(super) fn apply_request_cache_usage_estimate(
    data: &mut UsageEventData,
    request_usage: Option<&EstimatedRequestUsage>,
) {
    let Some(request_usage) = request_usage else {
        return;
    };
    if positive_tokens(data.cache_read_input_tokens) == 0 && request_usage.cache_read_tokens > 0 {
        data.cache_read_input_tokens = Some(request_usage.cache_read_tokens);
    }
    if positive_tokens(data.cache_creation_input_tokens) == 0
        && request_usage.cache_creation_tokens > 0
    {
        data.cache_creation_input_tokens = Some(request_usage.cache_creation_tokens);
    }
    if positive_tokens(data.cache_creation_ephemeral_5m_input_tokens) == 0
        && request_usage.cache_creation_ephemeral_5m_tokens > 0
    {
        data.cache_creation_ephemeral_5m_input_tokens =
            Some(request_usage.cache_creation_ephemeral_5m_tokens);
    }
    if positive_tokens(data.cache_creation_ephemeral_1h_input_tokens) == 0
        && request_usage.cache_creation_ephemeral_1h_tokens > 0
    {
        data.cache_creation_ephemeral_1h_input_tokens =
            Some(request_usage.cache_creation_ephemeral_1h_tokens);
    }
}

pub(super) fn positive_tokens(value: Option<u64>) -> u64 {
    value.unwrap_or_default()
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(super) struct EstimatedRequestUsage {
    pub(super) input_tokens: u64,
    pub(super) cache_read_tokens: u64,
    pub(super) cache_creation_tokens: u64,
    pub(super) cache_creation_ephemeral_5m_tokens: u64,
    pub(super) cache_creation_ephemeral_1h_tokens: u64,
}

pub(super) fn estimate_request_usage(value: &Value) -> Option<EstimatedRequestUsage> {
    let preferred_total = match value {
        Value::Object(object) => [
            "instructions",
            "input",
            "messages",
            "prompt",
            "contents",
            "system",
            "tools",
        ]
        .into_iter()
        .filter_map(|field| object.get(field))
        .map(estimate_json_tokens)
        .fold(0u64, u64::saturating_add),
        _ => 0,
    };
    let total = if preferred_total > 0 {
        preferred_total
    } else {
        estimate_json_tokens(value)
    };
    if total == 0 {
        return None;
    }

    let mut usage = EstimatedRequestUsage {
        input_tokens: total,
        ..EstimatedRequestUsage::default()
    };
    apply_explicit_request_cache_usage(value, &mut usage);
    Some(usage)
}

fn apply_explicit_request_cache_usage(value: &Value, usage: &mut EstimatedRequestUsage) {
    usage.cache_read_tokens = first_positive_u64_path(
        value,
        &[
            &["cache_read_input_tokens"],
            &["cache_read_tokens"],
            &["input_tokens_details", "cached_tokens"],
            &["prompt_tokens_details", "cached_tokens"],
        ],
    )
    .unwrap_or_default();
    usage.cache_creation_tokens = first_positive_u64_path(
        value,
        &[
            &["cache_creation_input_tokens"],
            &["cache_creation_tokens"],
            &["input_tokens_details", "cache_write_tokens"],
            &["prompt_tokens_details", "cache_write_tokens"],
            &["input_tokens_details", "cached_creation_tokens"],
            &["prompt_tokens_details", "cached_creation_tokens"],
        ],
    )
    .unwrap_or_default();
    usage.cache_creation_ephemeral_5m_tokens = first_positive_u64_path(
        value,
        &[
            &["cache_creation", "ephemeral_5m_input_tokens"],
            &["cache_creation_ephemeral_5m_input_tokens"],
        ],
    )
    .unwrap_or_default();
    usage.cache_creation_ephemeral_1h_tokens = first_positive_u64_path(
        value,
        &[
            &["cache_creation", "ephemeral_1h_input_tokens"],
            &["cache_creation_ephemeral_1h_input_tokens"],
        ],
    )
    .unwrap_or_default();
    if usage.cache_creation_tokens == 0 {
        usage.cache_creation_tokens = usage
            .cache_creation_ephemeral_5m_tokens
            .saturating_add(usage.cache_creation_ephemeral_1h_tokens);
    }
}

fn first_positive_u64_path(value: &Value, paths: &[&[&str]]) -> Option<u64> {
    paths
        .iter()
        .find_map(|path| value_at_path(value, path).and_then(value_as_positive_u64))
}

fn value_at_path<'a>(mut value: &'a Value, path: &[&str]) -> Option<&'a Value> {
    for segment in path {
        value = value.get(*segment)?;
    }
    Some(value)
}

fn value_as_positive_u64(value: &Value) -> Option<u64> {
    value
        .as_u64()
        .or_else(|| value.as_i64().and_then(|number| u64::try_from(number).ok()))
        .filter(|value| *value > 0)
}

fn estimate_json_tokens(value: &Value) -> u64 {
    match value {
        Value::String(text) => estimate_text_tokens(text),
        Value::Array(items) => items
            .iter()
            .map(estimate_json_tokens)
            .fold(0u64, u64::saturating_add),
        Value::Object(object) => object
            .iter()
            .map(|(key, value)| {
                estimate_text_tokens(key).saturating_add(estimate_json_tokens(value))
            })
            .fold(0u64, u64::saturating_add),
        Value::Null => 0,
        _ => 1,
    }
}

fn estimate_text_tokens(text: &str) -> u64 {
    let chars = text.chars().count() as u64;
    if chars == 0 {
        0
    } else {
        chars.div_ceil(4).max(1)
    }
}

pub(super) fn extract_token_counts_from_json(value: &Value) -> Option<(u64, u64, u64)> {
    if let Some(usage) = value.get("usage").and_then(Value::as_object) {
        let input = usage
            .get("input_tokens")
            .or_else(|| usage.get("prompt_tokens"))
            .and_then(Value::as_u64)
            .unwrap_or_default();
        let output = usage
            .get("output_tokens")
            .or_else(|| usage.get("completion_tokens"))
            .and_then(Value::as_u64)
            .unwrap_or_default();
        let reasoning = usage
            .get("reasoning_tokens")
            .and_then(Value::as_u64)
            .or_else(|| {
                usage
                    .get("output_tokens_details")
                    .or_else(|| usage.get("completion_tokens_details"))
                    .and_then(Value::as_object)
                    .and_then(|details| details.get("reasoning_tokens"))
                    .and_then(Value::as_u64)
            })
            .unwrap_or_default();
        let total = usage
            .get("total_tokens")
            .and_then(Value::as_u64)
            .unwrap_or_else(|| input.saturating_add(output).saturating_add(reasoning));
        return Some((input, output, total));
    }

    if let Some(usage) = value.get("usageMetadata").and_then(Value::as_object) {
        let input = usage
            .get("promptTokenCount")
            .and_then(Value::as_u64)
            .unwrap_or_default();
        let output = usage
            .get("candidatesTokenCount")
            .and_then(Value::as_u64)
            .unwrap_or_default();
        let raw_total = usage
            .get("totalTokenCount")
            .and_then(Value::as_u64)
            .unwrap_or(input + output);
        return Some((input, output, raw_total));
    }

    if let Some(chunks) = value.get("chunks").and_then(Value::as_array) {
        if let Some(tokens) = chunks.iter().rev().find_map(extract_token_counts_from_json) {
            return Some(tokens);
        }
    }

    if let Some(response) = value.get("response") {
        return extract_token_counts_from_json(response);
    }

    None
}
