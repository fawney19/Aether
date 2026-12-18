//! Conservative cost bounds for the final, converted provider request.
use crate::{
    BillingAuthorizationEstimateInput, BillingModelPricingSnapshot, BillingService,
    ExpressionEvaluationError,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AuthorizationBounds {
    pub task_type: &'static str,
    pub input_tokens: i64,
    pub max_output_tokens: Option<i64>,
}

impl AuthorizationBounds {
    pub fn for_request(
        api_format: &str,
        body: Option<&serde_json::Value>,
        image_request: bool,
    ) -> Option<Self> {
        let body = body?;
        if image_request
            || api_format == "openai:image"
            || !openai_request_input_is_self_contained(api_format, body)
        {
            return None;
        }
        let task_type = if api_format.ends_with(":embedding") {
            "embedding"
        } else if api_format.ends_with(":rerank") {
            "rerank"
        } else {
            "chat"
        };
        let input_tokens = json_token_count_upper_bound(body)?;
        let max_output_tokens = max_output_tokens_from_request(body)
            .and_then(|count| count.checked_mul(output_choice_count_upper_bound(api_format, body)))
            .and_then(|count| i64::try_from(count).ok());
        Some(Self {
            task_type,
            input_tokens,
            max_output_tokens,
        })
    }

    /// The base is independent of the provider's procurement terms. The caller
    /// may cache this price before applying an immutable customer rate.
    pub fn estimate(
        self,
        mut pricing: BillingModelPricingSnapshot,
        api_format: &str,
        tier: Option<&str>,
        cache_ttl_minutes: Option<i64>,
        use_base_cost: bool,
    ) -> Result<Option<f64>, ExpressionEvaluationError> {
        let mut estimate =
            BillingAuthorizationEstimateInput::new(self.task_type, self.input_tokens);
        estimate.api_format = Some(api_format.to_owned());
        estimate.requested_processing_tier = tier.map(ToOwned::to_owned);
        estimate.cache_ttl_minutes = cache_ttl_minutes;
        estimate.max_output_tokens = self.max_output_tokens;
        if use_base_cost {
            pricing.provider_billing_type = None;
            pricing.provider_api_key_rate_multipliers = None;
        }
        BillingService::new().estimate_authorization_cost_upper_bound(&pricing, &estimate)
    }
}

fn max_output_tokens_from_request(value: &serde_json::Value) -> Option<u64> {
    ["max_tokens", "max_completion_tokens", "max_output_tokens"]
        .iter()
        .filter_map(|field| value.get(*field).and_then(serde_json::Value::as_u64))
        .filter(|value| *value > 0)
        .max()
}

fn output_choice_count_upper_bound(api_format: &str, value: &serde_json::Value) -> u64 {
    if api_format != "openai:chat" {
        return 1;
    }
    value
        .get("n")
        .and_then(serde_json::Value::as_u64)
        .filter(|value| *value > 0)
        .unwrap_or(1)
}

fn openai_request_input_is_self_contained(api_format: &str, value: &serde_json::Value) -> bool {
    if !api_format.starts_with("openai:") {
        return false;
    }
    let Some(object) = value.as_object() else {
        return true;
    };
    if ["previous_response_id", "conversation"]
        .iter()
        .any(|key| object.get(*key).is_some_and(has_reference_value))
    {
        return false;
    }
    if object
        .get("prompt")
        .and_then(serde_json::Value::as_object)
        .and_then(|prompt| prompt.get("id"))
        .is_some_and(has_reference_value)
    {
        return false;
    }
    !contains_indirect_request_input(value)
}

fn contains_indirect_request_input(value: &serde_json::Value) -> bool {
    match value {
        serde_json::Value::Array(items) => items.iter().any(contains_indirect_request_input),
        serde_json::Value::Object(object) => {
            let item_type = object
                .get("type")
                .and_then(serde_json::Value::as_str)
                .map(str::trim);
            if item_type.is_some_and(|kind| {
                [
                    "url",
                    "item_reference",
                    "input_file",
                    "input_image",
                    "input_audio",
                    "image_url",
                    "file_search",
                    "web_search",
                    "web_search_preview",
                    "computer_use",
                    "computer_use_preview",
                    "code_interpreter",
                    "mcp",
                    "image_generation",
                ]
                .iter()
                .any(|ty| kind.eq_ignore_ascii_case(ty))
            }) {
                return true;
            }
            if ["file_id", "file_uri", "fileUri", "vector_store_ids"]
                .iter()
                .any(|key| object.get(*key).is_some_and(has_reference_value))
            {
                return true;
            }
            object.values().any(contains_indirect_request_input)
        }
        _ => false,
    }
}

fn has_reference_value(value: &serde_json::Value) -> bool {
    match value {
        serde_json::Value::Null => false,
        serde_json::Value::String(value) => !value.trim().is_empty(),
        serde_json::Value::Array(values) => !values.is_empty(),
        serde_json::Value::Object(values) => !values.is_empty(),
        _ => true,
    }
}

/// Count the compact JSON representation without allocating a second body.
/// serde_json uses the same serializer for Vec and Write.
#[derive(Default)]
struct ByteCount(usize);

impl std::io::Write for ByteCount {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0 = self.0.saturating_add(bytes.len());
        Ok(bytes.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

fn json_token_count_upper_bound(value: &serde_json::Value) -> Option<i64> {
    let mut count = ByteCount::default();
    serde_json::to_writer(&mut count, value).ok()?;
    i64::try_from(count.0).ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn bound_matches_compact_serialization_for_large_multilingual_and_escaped_bodies() {
        for text in ["", "混合🌏\n\t\"\u{0002}", &"x".repeat(1_048_576)] {
            let body = json!({"input":text, "n":3, "max_completion_tokens": 12});
            let bound =
                AuthorizationBounds::for_request("openai:chat", Some(&body), false).unwrap();
            assert_eq!(
                bound.input_tokens,
                serde_json::to_vec(&body).unwrap().len() as i64
            );
            assert_eq!(bound.max_output_tokens, Some(36));
            assert!(AuthorizationBounds::for_request("openai:chat", Some(&body), true).is_none());
        }
    }

    #[test]
    fn output_bound_uses_largest_supported_field_and_chat_choice_count() {
        let body = json!({
            "max_tokens": 1,
            "max_completion_tokens": 100_000,
            "max_output_tokens": 50_000,
            "n": 3
        });

        assert_eq!(max_output_tokens_from_request(&body), Some(100_000));
        assert_eq!(output_choice_count_upper_bound("openai:chat", &body), 3);
        assert_eq!(
            output_choice_count_upper_bound("openai:responses", &body),
            1
        );
    }

    #[test]
    fn indirect_request_inputs_are_not_treated_as_body_bounded() {
        let self_contained = json!({
            "input": [{
                "role": "user",
                "content": [{"type": "input_text", "text": "hello"}]
            }],
            "tools": [{"type": "function", "name": "lookup", "parameters": {}}]
        });
        assert!(openai_request_input_is_self_contained(
            "openai:responses",
            &self_contained
        ));

        for indirect in [
            json!({"input": "continue", "previous_response_id": "resp_123"}),
            json!({"input": "hello", "conversation": "conv_123"}),
            json!({"prompt": {"id": "pmpt_123", "variables": {}}}),
            json!({"input": [{"type": "item_reference", "id": "item_123"}]}),
            json!({"input": [{"type": "input_file", "file_id": "file_123"}]}),
            json!({"input": [{"type": "input_image", "image_url": "https://example.test/a.png"}]}),
            json!({"input": [{"type": "url", "url": "https://example.test/document"}]}),
            json!({"input": [{"file_uri": "https://example.test/file"}]}),
            json!({"input": "search", "tools": [{"type": "file_search", "vector_store_ids": ["vs_123"]}]}),
        ] {
            assert!(!openai_request_input_is_self_contained(
                "openai:responses",
                &indirect
            ));
        }
        assert!(!openai_request_input_is_self_contained(
            "claude:messages",
            &self_contained
        ));
    }
}
