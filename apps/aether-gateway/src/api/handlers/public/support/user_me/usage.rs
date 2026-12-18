use std::collections::{BTreeMap, BTreeSet};

use aether_ai_serving::UPSTREAM_IS_STREAM_KEY;
use aether_billing::{
    normalize_input_tokens_for_billing, normalize_total_input_context_for_cache_hit_rate,
};
use aether_data_contracts::repository::{
    candidates::{RequestCandidateStatus, StoredRequestCandidate},
    usage::{
        StoredRequestUsageAudit, StoredUsageBreakdownSummaryRow, StoredUsageDailySummary,
        UsageAuditKeywordSearchQuery, UsageAuditListQuery, UsageBreakdownGroupBy,
        UsageBreakdownSummaryQuery, UsageCacheAffinityIntervalGroupBy,
        UsageCacheAffinityIntervalQuery, UsageDashboardSummaryQuery,
    },
};
use axum::{
    body::Body,
    http,
    response::{IntoResponse, Response},
    Json,
};
use chrono::Utc;
use serde_json::{json, Value};

use crate::api::handlers::shared::sample_interval_timeline;
use crate::api::handlers::shared::usage_attempts::{
    attempt_flags_for_item, attempt_status_filter, resolve_attempt_flags_by_usage_id,
    UsageAttemptFlags,
};
use crate::GatewayError;

use super::{
    admin_stats_bad_request_response, build_auth_error_response, build_auth_wallet_summary_payload,
    parse_bounded_u32, query_param_value, resolve_authenticated_local_user, round_to,
    unix_secs_to_rfc3339, AdminStatsTimeRange, AppState, GatewayPublicRequestContext,
};

const USERS_ME_USAGE_DATA_UNAVAILABLE_DETAIL: &str = "用户用量数据暂不可用";
// The active-usage endpoint accepts an explicit list of request IDs.  Keep
// this list bounded before it reaches the repository layer: the database
// expand every value into a bind parameter, while PostgreSQL still has to
// materialize the complete array.  Request IDs are normally UUIDs, but a
// generous per-item bound preserves compatibility with provider-generated
// identifiers without allowing query amplification.
const MAX_USERS_ME_USAGE_IDS: usize = 256;
const MAX_USERS_ME_USAGE_ID_BYTES: usize = 256;
const MAX_USERS_ME_USAGE_IDS_QUERY_BYTES: usize = 64 * 1024;

fn users_me_usage_public_error_message(item: &StoredRequestUsageAudit) -> Option<String> {
    if item
        .error_message
        .as_deref()
        .is_none_or(|value| value.trim().is_empty())
        && item.status_code.is_none_or(|status| status < 400)
    {
        return None;
    }

    item.error_category
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(ToOwned::to_owned)
        .or_else(|| {
            item.status_code
                .filter(|status| *status >= 400)
                .map(|status| format!("http_{status}"))
        })
        .or_else(|| Some("request_failed".to_string()))
}

fn build_users_me_usage_reader_unavailable_response() -> Response<Body> {
    build_auth_error_response(
        http::StatusCode::SERVICE_UNAVAILABLE,
        USERS_ME_USAGE_DATA_UNAVAILABLE_DETAIL,
        false,
    )
}

fn parse_users_me_usage_limit(query: Option<&str>) -> Result<usize, String> {
    match query_param_value(query, "limit") {
        Some(value) => {
            let parsed = value
                .parse::<usize>()
                .map_err(|_| "limit must be an integer between 1 and 200".to_string())?;
            if (1..=200).contains(&parsed) {
                Ok(parsed)
            } else {
                Err("limit must be an integer between 1 and 200".to_string())
            }
        }
        None => Ok(100),
    }
}

fn parse_users_me_usage_offset(query: Option<&str>) -> Result<usize, String> {
    match query_param_value(query, "offset") {
        Some(value) => value
            .parse::<usize>()
            .map_err(|_| "offset must be a non-negative integer".to_string()),
        None => Ok(0),
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct UsersMeUsageRecordFilter {
    attempt: Option<&'static str>,
    client_family: Option<String>,
    hide_unknown: bool,
    model: Option<String>,
    api_key_id: Option<String>,
    api_format: Option<String>,
    statuses: Option<Vec<String>>,
    is_stream: Option<bool>,
    is_websocket: Option<bool>,
    error_only: bool,
}

fn parse_users_me_usage_record_filter(query: Option<&str>) -> UsersMeUsageRecordFilter {
    let mut filter = UsersMeUsageRecordFilter {
        client_family: query_param_value(query, "client_family")
            .map(|value| value.trim().to_owned())
            .filter(|value| !value.is_empty()),
        hide_unknown: query_param_value(query, "hide_unknown").is_some_and(|value| {
            matches!(
                value.trim().to_ascii_lowercase().as_str(),
                "1" | "true" | "yes" | "on"
            )
        }),
        model: query_param_value(query, "model"),
        api_key_id: query_param_value(query, "api_key_id"),
        api_format: query_param_value(query, "api_format")
            .map(|value| value.trim().to_string())
            .filter(|value| !value.is_empty()),
        ..UsersMeUsageRecordFilter::default()
    };
    let Some(status) = query_param_value(query, "status")
        .map(|value| value.trim().to_ascii_lowercase())
        .filter(|value| !value.is_empty())
    else {
        return filter;
    };

    filter.attempt = attempt_status_filter(Some(&status));
    match status.as_str() {
        "stream" => {
            filter.is_stream = Some(true);
            filter.is_websocket = Some(false);
        }
        "standard" => {
            filter.is_stream = Some(false);
            filter.is_websocket = Some(false);
        }
        "websocket" | "ws" => filter.is_websocket = Some(true),
        "error" | "failed" => filter.error_only = true,
        "active" => {
            filter.statuses = Some(vec!["pending".to_string(), "streaming".to_string()]);
        }
        "pending" | "streaming" | "completed" | "cancelled" => {
            filter.statuses = Some(vec![status]);
        }
        _ => {}
    }
    filter
}

fn parse_users_me_usage_hours(query: Option<&str>) -> Result<u32, String> {
    match query_param_value(query, "hours") {
        Some(value) => parse_bounded_u32("hours", &value, 1, 720),
        None => Ok(24),
    }
}

fn parse_users_me_usage_timeline_limit(query: Option<&str>) -> Result<usize, String> {
    match query_param_value(query, "limit") {
        Some(value) => {
            let parsed = value
                .parse::<usize>()
                .map_err(|_| "limit must be an integer between 100 and 20000".to_string())?;
            if (100..=20_000).contains(&parsed) {
                Ok(parsed)
            } else {
                Err("limit must be an integer between 100 and 20000".to_string())
            }
        }
        None => Ok(2_000),
    }
}

fn parse_users_me_usage_ids(query: Option<&str>) -> Result<Option<BTreeSet<String>>, String> {
    let Some(ids) = query_param_value(query, "ids") else {
        return Ok(None);
    };
    if ids.len() > MAX_USERS_ME_USAGE_IDS_QUERY_BYTES {
        return Err(format!(
            "ids query value must not exceed {MAX_USERS_ME_USAGE_IDS_QUERY_BYTES} bytes"
        ));
    }

    let mut values = BTreeSet::new();
    let mut item_count = 0usize;
    for value in ids
        .split(',')
        .map(str::trim)
        .filter(|value| !value.is_empty())
    {
        item_count = item_count.saturating_add(1);
        if item_count > MAX_USERS_ME_USAGE_IDS {
            return Err(format!(
                "ids must contain at most {MAX_USERS_ME_USAGE_IDS} identifiers"
            ));
        }
        if value.len() > MAX_USERS_ME_USAGE_ID_BYTES {
            return Err(format!(
                "each id must not exceed {MAX_USERS_ME_USAGE_ID_BYTES} bytes"
            ));
        }
        values.insert(value.to_owned());
    }
    Ok((!values.is_empty()).then_some(values))
}

fn users_me_usage_cache_creation_tokens(item: &StoredRequestUsageAudit) -> u64 {
    let classified = item
        .cache_creation_ephemeral_5m_input_tokens
        .saturating_add(item.cache_creation_ephemeral_1h_input_tokens);
    if item.cache_creation_input_tokens == 0 && classified > 0 {
        classified
    } else {
        item.cache_creation_input_tokens
    }
}

fn users_me_usage_total_input_context(item: &StoredRequestUsageAudit) -> u64 {
    let api_format = item
        .endpoint_api_format
        .as_deref()
        .or(item.api_format.as_deref());
    let input_tokens = i64::try_from(item.input_tokens).unwrap_or(i64::MAX);
    let cache_creation_tokens =
        i64::try_from(users_me_usage_cache_creation_tokens(item)).unwrap_or(i64::MAX);
    let cache_read_tokens = i64::try_from(item.cache_read_input_tokens).unwrap_or(i64::MAX);
    normalize_total_input_context_for_cache_hit_rate(
        api_format,
        input_tokens,
        cache_creation_tokens,
        cache_read_tokens,
    ) as u64
}

fn users_me_usage_effective_input_tokens(item: &StoredRequestUsageAudit) -> u64 {
    let api_format = item
        .endpoint_api_format
        .as_deref()
        .or(item.api_format.as_deref());
    let input_tokens = i64::try_from(item.input_tokens).unwrap_or(i64::MAX);
    let cache_creation_tokens =
        i64::try_from(users_me_usage_cache_creation_tokens(item)).unwrap_or(i64::MAX);
    let cache_read_tokens = i64::try_from(item.cache_read_input_tokens).unwrap_or(i64::MAX);
    normalize_input_tokens_for_billing(
        api_format,
        input_tokens,
        cache_creation_tokens,
        cache_read_tokens,
    ) as u64
}

fn users_me_usage_effective_unix_secs(item: &StoredRequestUsageAudit) -> u64 {
    item.finalized_at_unix_secs
        .unwrap_or(item.created_at_unix_ms)
}

fn users_me_usage_cache_hit_rate(total_input_context: u64, cache_read_tokens: u64) -> f64 {
    if total_input_context == 0 {
        0.0
    } else {
        round_to(
            cache_read_tokens as f64 / total_input_context as f64 * 100.0,
            2,
        )
    }
}

fn users_me_usage_api_key_name(
    item: &StoredRequestUsageAudit,
    api_key_names: &BTreeMap<String, String>,
    auth_api_key_reader_available: bool,
) -> Option<String> {
    item.api_key_id
        .as_ref()
        .and_then(|api_key_id| api_key_names.get(api_key_id))
        .cloned()
        .or_else(|| {
            (!auth_api_key_reader_available)
                .then(|| item.api_key_name.clone())
                .flatten()
        })
}

fn parse_users_me_usage_search_keywords(search: &str) -> Vec<String> {
    search
        .split_whitespace()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(|value| value.to_ascii_lowercase())
        .collect()
}

fn build_users_me_usage_api_key_payload(
    item: &StoredRequestUsageAudit,
    api_key_names: &BTreeMap<String, String>,
    auth_api_key_reader_available: bool,
) -> serde_json::Value {
    let api_key_name =
        users_me_usage_api_key_name(item, api_key_names, auth_api_key_reader_available);
    match item.api_key_id.as_deref() {
        Some(api_key_id) => json!({
            "id": api_key_id,
            "name": api_key_name.clone(),
            "display": api_key_name.unwrap_or_else(|| api_key_id.to_string()),
        }),
        None => serde_json::Value::Null,
    }
}

fn users_me_usage_request_body_stream_flag(item: &StoredRequestUsageAudit) -> Option<bool> {
    item.request_body
        .as_ref()
        .and_then(serde_json::Value::as_object)
        .and_then(|body| body.get("stream"))
        .and_then(serde_json::Value::as_bool)
}

fn users_me_usage_api_format_defaults_to_non_stream(item: &StoredRequestUsageAudit) -> bool {
    let api_format = item
        .api_format
        .as_deref()
        .or(item.endpoint_api_format.as_deref())
        .map(str::trim)
        .filter(|value| !value.is_empty());
    let Some(value) = api_format else {
        return false;
    };
    crate::execution::serving::api_format_defaults_to_non_stream(value)
}

fn users_me_usage_request_body_implies_default_non_stream(item: &StoredRequestUsageAudit) -> bool {
    let Some(body) = item
        .request_body
        .as_ref()
        .and_then(serde_json::Value::as_object)
    else {
        return false;
    };
    !body.contains_key("stream") && users_me_usage_api_format_defaults_to_non_stream(item)
}

fn users_me_usage_headers_stream_flag(headers: Option<&serde_json::Value>) -> Option<bool> {
    let object = headers.and_then(serde_json::Value::as_object)?;
    let raw = object
        .iter()
        .find(|(key, _)| key.eq_ignore_ascii_case("content-type"))
        .and_then(|(_, value)| match value {
            serde_json::Value::String(text) => Some(text.as_str()),
            serde_json::Value::Array(values) => values.iter().find_map(serde_json::Value::as_str),
            _ => None,
        })?
        .trim();
    if raw.is_empty() {
        return None;
    }

    let normalized = raw.to_ascii_lowercase();
    Some(
        normalized.contains("event-stream")
            || normalized.contains("eventstream")
            || normalized.contains("x-ndjson"),
    )
}

fn users_me_usage_body_is_sse_capture(value: Option<&serde_json::Value>) -> bool {
    let Some(object) = value.and_then(serde_json::Value::as_object) else {
        return false;
    };
    object
        .get("chunks")
        .and_then(serde_json::Value::as_array)
        .is_some()
        && object
            .get("metadata")
            .and_then(serde_json::Value::as_object)
            .and_then(|metadata| metadata.get("stream"))
            .and_then(serde_json::Value::as_bool)
            .unwrap_or(false)
}

fn users_me_usage_infer_client_stream_from_captured_bodies(
    item: &StoredRequestUsageAudit,
) -> Option<bool> {
    let provider_stream = users_me_usage_body_is_sse_capture(item.response_body.as_ref());
    let client_stream = users_me_usage_body_is_sse_capture(item.client_response_body.as_ref());
    if client_stream {
        Some(true)
    } else if provider_stream && item.client_response_body.is_some() {
        Some(false)
    } else {
        None
    }
}

fn users_me_usage_infer_upstream_stream_from_captured_bodies(
    item: &StoredRequestUsageAudit,
) -> Option<bool> {
    let provider_stream = users_me_usage_body_is_sse_capture(item.response_body.as_ref());
    let client_stream = users_me_usage_body_is_sse_capture(item.client_response_body.as_ref());
    if provider_stream {
        Some(true)
    } else if client_stream && item.response_body.is_some() {
        Some(false)
    } else {
        None
    }
}

fn users_me_usage_client_is_stream(item: &StoredRequestUsageAudit) -> bool {
    item.request_metadata
        .as_ref()
        .and_then(serde_json::Value::as_object)
        .and_then(|metadata| metadata.get("client_requested_stream"))
        .and_then(serde_json::Value::as_bool)
        .or_else(|| users_me_usage_request_body_stream_flag(item))
        .or_else(|| users_me_usage_headers_stream_flag(item.client_response_headers.as_ref()))
        .or_else(|| users_me_usage_request_body_implies_default_non_stream(item).then_some(false))
        .or_else(|| users_me_usage_infer_client_stream_from_captured_bodies(item))
        .unwrap_or(item.is_stream)
}

fn users_me_usage_upstream_is_stream(item: &StoredRequestUsageAudit) -> bool {
    item.request_metadata
        .as_ref()
        .and_then(serde_json::Value::as_object)
        .and_then(|metadata| metadata.get(UPSTREAM_IS_STREAM_KEY))
        .and_then(serde_json::Value::as_bool)
        .or_else(|| users_me_usage_headers_stream_flag(item.response_headers.as_ref()))
        .or_else(|| users_me_usage_infer_upstream_stream_from_captured_bodies(item))
        .unwrap_or(item.is_stream)
}

fn users_me_usage_metadata_string<'a>(
    item: &'a StoredRequestUsageAudit,
    key: &str,
) -> Option<&'a str> {
    item.request_metadata
        .as_ref()
        .and_then(serde_json::Value::as_object)
        .and_then(|metadata| metadata.get(key))
        .and_then(serde_json::Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
}

fn users_me_usage_metadata_u64(item: &StoredRequestUsageAudit, key: &str) -> Option<u64> {
    item.request_metadata
        .as_ref()
        .and_then(serde_json::Value::as_object)
        .and_then(|metadata| metadata.get(key))
        .and_then(serde_json::Value::as_u64)
}

fn infer_client_family_from_user_agent(user_agent: &str) -> Option<&'static str> {
    let normalized = user_agent.trim().to_ascii_lowercase();
    if normalized.is_empty() {
        return None;
    }
    if normalized.starts_with("codex_vscode") {
        return Some("codex_vscode");
    }
    if normalized.starts_with("codex") {
        return Some("codex");
    }
    if normalized.contains("claude-code") || normalized.contains("claude_code") {
        return Some("claude_code");
    }
    if normalized.contains("opencode") {
        return Some("opencode");
    }
    if normalized.contains("geminicli") || normalized.contains("gemini-cli") {
        return Some("gemini_cli");
    }
    if normalized.contains("qwencode") {
        return Some("qwen_code");
    }
    if normalized.contains("roo-code") || normalized.contains("roocode") {
        return Some("roo_code");
    }
    if normalized.contains("kilo-code") || normalized.contains("kilocode") {
        return Some("kilocode");
    }
    if normalized.contains("cherrystudio") || normalized.contains("cherry-studio") {
        return Some("cherrystudio");
    }
    if normalized.contains("openui-agent-manager") || normalized.contains("openui") {
        return Some("openui");
    }
    if normalized.contains("cursor") {
        return Some("cursor");
    }
    if normalized.contains("windsurf") {
        return Some("windsurf");
    }
    if normalized.contains("continue") {
        return Some("continue");
    }
    if normalized.contains("cline") {
        return Some("cline");
    }
    if normalized.contains("aider") {
        return Some("aider");
    }
    if normalized.contains("langchain") {
        return Some("langchain");
    }
    if normalized.contains("llamaindex") || normalized.contains("llama-index") {
        return Some("llamaindex");
    }
    if normalized.starts_with("openai/js") {
        return Some("openai_js_sdk");
    }
    if normalized.starts_with("openai/python") {
        return Some("openai_python_sdk");
    }
    if normalized.starts_with("anthropic/js") || normalized.contains("anthropic-sdk-typescript") {
        return Some("anthropic_js_sdk");
    }
    if normalized.starts_with("anthropic/python") || normalized.contains("anthropic-sdk-python") {
        return Some("anthropic_python_sdk");
    }
    if normalized.contains("/js ") || normalized.contains("/python ") {
        return Some("sdk");
    }
    Some("unknown")
}

fn users_me_usage_chat_pii_redacted(item: &StoredRequestUsageAudit) -> bool {
    item.request_metadata
        .as_ref()
        .and_then(serde_json::Value::as_object)
        .and_then(|metadata| {
            metadata.get(aether_data_contracts::repository::usage::CHAT_PII_REDACTION_METADATA_KEY)
        })
        .and_then(serde_json::Value::as_bool)
        == Some(true)
}

fn users_me_usage_client_family(item: &StoredRequestUsageAudit) -> Option<&str> {
    item.client_family
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .or_else(|| {
            item.request_metadata
                .as_ref()
                .and_then(serde_json::Value::as_object)
                .and_then(|metadata| {
                    metadata
                        .get("client_session_affinity")
                        .and_then(serde_json::Value::as_object)
                        .and_then(|affinity| affinity.get("client_family"))
                        .and_then(serde_json::Value::as_str)
                        .or_else(|| {
                            metadata
                                .get("client_family")
                                .and_then(serde_json::Value::as_str)
                        })
                })
                .map(str::trim)
                .filter(|value| !value.is_empty())
        })
        .or_else(|| {
            users_me_usage_metadata_string(item, "user_agent")
                .and_then(infer_client_family_from_user_agent)
        })
}

fn build_users_me_usage_record_payload(
    item: &StoredRequestUsageAudit,
    include_actual_cost: bool,
    api_key_names: &BTreeMap<String, String>,
    auth_api_key_reader_available: bool,
) -> serde_json::Value {
    let input_price_per_1m = item.settlement_input_price_per_1m();
    let output_price_per_1m = item.settlement_output_price_per_1m();
    let cache_creation_price_per_1m = item.settlement_cache_creation_price_per_1m();
    let cache_read_price_per_1m = item.settlement_cache_read_price_per_1m();
    let cache_creation_input_tokens = users_me_usage_cache_creation_tokens(item);
    let rate_multiplier = item.settlement_rate_multiplier();
    let billing_multiplier = item.billing_multiplier();
    let billing_cost = item.billing_cost().map(|cost| round_to(cost, 6));
    let client_is_stream = users_me_usage_client_is_stream(item);
    let upstream_is_stream = users_me_usage_upstream_is_stream(item);
    let mut payload = json!({
        "id": item.id,
        "model": item.model,
        "target_model": serde_json::Value::Null,
        "response_model": item.provider_response_model(),
        "api_format": item.api_format,
        "endpoint_api_format": item.endpoint_api_format,
        "has_format_conversion": item.has_format_conversion,
        "input_tokens": item.input_tokens,
        "effective_input_tokens": users_me_usage_effective_input_tokens(item),
        "output_tokens": item.output_tokens,
        "total_tokens": item.total_tokens,
        "cost": round_to(item.total_cost_usd, 6),
        "billing_multiplier": billing_multiplier,
        "billing_cost": billing_cost,
        "response_time_ms": item.response_time_ms,
        "first_byte_time_ms": item.first_byte_time_ms,
        "is_stream": item.is_stream,
        "is_websocket": item.is_websocket(),
        "websocket_transport": item.websocket_transport(),
        "usage_available": item.usage_available(),
        "usage_pricing_available": item.usage_pricing_available(),
        "input_audio_tokens": item.realtime_input_audio_tokens(),
        "output_audio_tokens": item.realtime_output_audio_tokens(),
        "upstream_is_stream": upstream_is_stream,
        "client_requested_stream": client_is_stream,
        "client_is_stream": client_is_stream,
        "client_family": users_me_usage_client_family(item),
        "client_ip": users_me_usage_metadata_string(item, "client_ip"),
        "user_agent": users_me_usage_metadata_string(item, "user_agent"),
        "request_path": users_me_usage_metadata_string(item, "request_path"),
        "request_path_and_query": users_me_usage_metadata_string(item, "request_path_and_query"),
        "status": item.status,
        "has_fallback": item.has_fallback(),
        "chat_pii_redaction": users_me_usage_chat_pii_redacted(item),
        "created_at": unix_secs_to_rfc3339(item.created_at_unix_ms),
        "cache_creation_input_tokens": cache_creation_input_tokens,
        "cache_creation_ephemeral_5m_input_tokens": item.cache_creation_ephemeral_5m_input_tokens,
        "cache_creation_ephemeral_1h_input_tokens": item.cache_creation_ephemeral_1h_input_tokens,
        "cache_read_input_tokens": item.cache_read_input_tokens,
        "status_code": item.status_code,
        "error_message": users_me_usage_public_error_message(item),
        "request_type": item.request_type,
        "input_price_per_1m": input_price_per_1m,
        "output_price_per_1m": output_price_per_1m,
        "cache_creation_price_per_1m": cache_creation_price_per_1m,
        "cache_read_price_per_1m": cache_read_price_per_1m,
        "api_key": build_users_me_usage_api_key_payload(
            item,
            api_key_names,
            auth_api_key_reader_available,
        ),
    });
    payload["end_to_end_time_ms"] = json!(users_me_usage_metadata_u64(item, "end_to_end_time_ms"));
    payload["routing_group_id"] = json!(item.routing_group_id());
    payload["routing_group_name"] = json!(item.routing_group_name());
    payload["end_to_end_first_byte_time_ms"] = json!(users_me_usage_metadata_u64(
        item,
        "end_to_end_first_byte_time_ms"
    ));

    if item.target_model.is_some() {
        payload["target_model"] = json!(item.target_model.clone());
    }
    if let Some(reasoning_effort) = item.provider_reasoning_effort() {
        payload["reasoning_effort"] = json!(reasoning_effort);
    }
    if let Some(requested_reasoning_effort) = item.requested_reasoning_effort() {
        payload["requested_reasoning_effort"] = json!(requested_reasoning_effort);
    }
    if let Some(service_tier) = item.provider_service_tier() {
        payload["service_tier"] = json!(service_tier);
    }
    if let Some(actual_service_tier) = item.provider_actual_service_tier() {
        payload["actual_service_tier"] = json!(actual_service_tier);
    }
    if include_actual_cost {
        payload["actual_cost"] = json!(round_to(item.actual_total_cost_usd, 6));
        payload["rate_multiplier"] = json!(rate_multiplier);
    }
    payload
}

fn build_users_me_usage_active_payload(item: &StoredRequestUsageAudit) -> serde_json::Value {
    let cache_creation_input_tokens = users_me_usage_cache_creation_tokens(item);
    let billing_multiplier = item.billing_multiplier();
    let billing_cost = item.billing_cost().map(|cost| round_to(cost, 6));
    let client_is_stream = users_me_usage_client_is_stream(item);
    let upstream_is_stream = users_me_usage_upstream_is_stream(item);
    let mut payload = json!({
        "id": item.id,
        "status": item.status,
        "request_type": item.request_type,
        "input_tokens": item.input_tokens,
        "effective_input_tokens": users_me_usage_effective_input_tokens(item),
        "output_tokens": item.output_tokens,
        "cache_creation_input_tokens": cache_creation_input_tokens,
        "cache_creation_ephemeral_5m_input_tokens": item.cache_creation_ephemeral_5m_input_tokens,
        "cache_creation_ephemeral_1h_input_tokens": item.cache_creation_ephemeral_1h_input_tokens,
        "cache_read_input_tokens": item.cache_read_input_tokens,
        "cost": round_to(item.total_cost_usd, 6),
        "actual_cost": round_to(item.actual_total_cost_usd, 6),
        "rate_multiplier": item.settlement_rate_multiplier(),
        "billing_multiplier": billing_multiplier,
        "billing_cost": billing_cost,
        "response_time_ms": item.response_time_ms,
        "first_byte_time_ms": item.first_byte_time_ms,
        "updated_at": unix_secs_to_rfc3339(item.updated_at_unix_secs),
        "response_time_updated_at": users_me_usage_response_time_updated_at(item),
        "status_code": item.status_code,
        "error_message": users_me_usage_public_error_message(item),
        "api_format": item.api_format,
        "endpoint_api_format": item.endpoint_api_format,
        "is_stream": item.is_stream,
        "is_websocket": item.is_websocket(),
        "websocket_transport": item.websocket_transport(),
        "usage_available": item.usage_available(),
        "usage_pricing_available": item.usage_pricing_available(),
        "input_audio_tokens": item.realtime_input_audio_tokens(),
        "output_audio_tokens": item.realtime_output_audio_tokens(),
        "upstream_is_stream": upstream_is_stream,
        "client_requested_stream": client_is_stream,
        "client_is_stream": client_is_stream,
        "has_format_conversion": item.has_format_conversion,
        "client_family": users_me_usage_client_family(item),
        "client_ip": users_me_usage_metadata_string(item, "client_ip"),
        "user_agent": users_me_usage_metadata_string(item, "user_agent"),
        "target_model": item.target_model,
        "response_model": item.provider_response_model(),
        "has_fallback": item.has_fallback(),
        "chat_pii_redaction": users_me_usage_chat_pii_redacted(item),
    });
    payload["routing_group_id"] = json!(item.routing_group_id());
    payload["routing_group_name"] = json!(item.routing_group_name());
    payload["end_to_end_time_ms"] = json!(users_me_usage_metadata_u64(item, "end_to_end_time_ms"));
    payload["end_to_end_first_byte_time_ms"] = json!(users_me_usage_metadata_u64(
        item,
        "end_to_end_first_byte_time_ms"
    ));
    if item.api_format.is_none() {
        payload
            .as_object_mut()
            .expect("object")
            .remove("api_format");
    }
    if item.endpoint_api_format.is_none() {
        payload
            .as_object_mut()
            .expect("object")
            .remove("endpoint_api_format");
    }
    if item.target_model.is_none() {
        payload
            .as_object_mut()
            .expect("object")
            .remove("target_model");
    }
    if let Some(reasoning_effort) = item.provider_reasoning_effort() {
        payload["reasoning_effort"] = json!(reasoning_effort);
    }
    if let Some(requested_reasoning_effort) = item.requested_reasoning_effort() {
        payload["requested_reasoning_effort"] = json!(requested_reasoning_effort);
    }
    if let Some(service_tier) = item.provider_service_tier() {
        payload["service_tier"] = json!(service_tier);
    }
    if let Some(actual_service_tier) = item.provider_actual_service_tier() {
        payload["actual_service_tier"] = json!(actual_service_tier);
    }
    payload
}

fn users_me_usage_response_time_updated_at(item: &StoredRequestUsageAudit) -> Option<String> {
    item.response_time_ms?;
    if matches!(item.status.as_str(), "pending" | "streaming")
        && item.updated_at_unix_secs <= item.created_at_unix_ms
    {
        return None;
    }
    unix_secs_to_rfc3339(item.updated_at_unix_secs)
}

fn unix_millis_to_rfc3339(unix_ms: u64) -> Option<String> {
    let secs = i64::try_from(unix_ms / 1_000).ok()?;
    let nanos = u32::try_from(unix_ms % 1_000)
        .ok()?
        .saturating_mul(1_000_000);
    chrono::DateTime::<Utc>::from_timestamp(secs, nanos).map(|timestamp| timestamp.to_rfc3339())
}

fn users_me_usage_current_candidate(
    candidates: &[StoredRequestCandidate],
) -> Option<&StoredRequestCandidate> {
    candidates
        .iter()
        .filter(|candidate| {
            !matches!(
                candidate.status,
                RequestCandidateStatus::Available
                    | RequestCandidateStatus::Unused
                    | RequestCandidateStatus::Skipped
            )
        })
        .max_by_key(|candidate| {
            (
                candidate.candidate_index,
                candidate.retry_index,
                candidate
                    .started_at_unix_ms
                    .or(candidate.finished_at_unix_ms)
                    .unwrap_or(candidate.created_at_unix_ms),
            )
        })
}

fn users_me_usage_terminal_candidate_state_override(
    candidates: &[StoredRequestCandidate],
) -> Option<Value> {
    let candidate = users_me_usage_current_candidate(candidates)?;

    let status = match candidate.status {
        RequestCandidateStatus::Success => "completed",
        RequestCandidateStatus::Failed => "failed",
        RequestCandidateStatus::Cancelled => "cancelled",
        _ => return None,
    };
    let latency_ms = candidate.latency_ms.or_else(|| {
        Some(
            candidate
                .finished_at_unix_ms?
                .saturating_sub(candidate.started_at_unix_ms?),
        )
    });
    let mut payload = json!({ "status": status });
    if let Some(latency_ms) = latency_ms {
        payload["response_time_ms"] = json!(latency_ms);
        if let Some(response_time_updated_at) = candidate
            .finished_at_unix_ms
            .or_else(|| {
                candidate
                    .started_at_unix_ms
                    .map(|started_at| started_at.saturating_add(latency_ms))
            })
            .and_then(unix_millis_to_rfc3339)
        {
            payload["response_time_updated_at"] = json!(response_time_updated_at);
        }
    }
    if let Some(status_code) = candidate.status_code {
        payload["status_code"] = json!(status_code);
    }
    Some(payload)
}

async fn resolve_users_me_usage_active_state_overrides_by_request_id(
    state: &AppState,
    items: &[StoredRequestUsageAudit],
) -> Result<BTreeMap<String, Value>, GatewayError> {
    if !state.has_request_candidate_data_reader() || items.is_empty() {
        return Ok(BTreeMap::new());
    }

    let active_request_ids = items
        .iter()
        .filter(|item| matches!(item.status.as_str(), "pending" | "streaming"))
        .map(|item| item.request_id.clone())
        .collect::<BTreeSet<_>>();
    let mut overrides = BTreeMap::new();
    for request_id in active_request_ids {
        let candidates = state
            .read_request_candidates_by_request_id(&request_id)
            .await?;
        if let Some(override_payload) =
            users_me_usage_terminal_candidate_state_override(&candidates)
        {
            overrides.insert(request_id, override_payload);
        }
    }
    Ok(overrides)
}

fn users_me_usage_is_failed(item: &StoredRequestUsageAudit) -> bool {
    let has_failure_signal = item.status_code.is_some_and(|value| value >= 400)
        || item
            .error_message
            .as_deref()
            .is_some_and(|value| !value.trim().is_empty());
    let status = item.status.trim().to_ascii_lowercase();
    if status.is_empty() {
        return has_failure_signal;
    }
    match status.as_str() {
        "completed" | "cancelled" => false,
        "pending" | "streaming" => has_failure_signal,
        "failed" => true,
        _ => false,
    }
}

fn build_users_me_usage_summary_by_model(
    rows: &[StoredUsageBreakdownSummaryRow],
    include_actual_cost: bool,
) -> Vec<serde_json::Value> {
    rows.iter()
        .map(|row| {
            let mut value = json!({
                "model": row.group_key,
                "requests": row.request_count,
                "input_tokens": row.input_tokens,
                "effective_input_tokens": row.effective_input_tokens,
                "output_tokens": row.output_tokens,
                "total_tokens": row.total_tokens,
                "cache_read_tokens": row.cache_read_tokens,
                "cache_creation_tokens": row.cache_creation_tokens,
                "cache_creation_ephemeral_5m_tokens": row.cache_creation_ephemeral_5m_tokens,
                "cache_creation_ephemeral_1h_tokens": row.cache_creation_ephemeral_1h_tokens,
                "total_input_context": row.total_input_context,
                "cache_hit_rate": users_me_usage_cache_hit_rate(
                    row.total_input_context,
                    row.cache_read_tokens,
                ),
                "total_cost_usd": round_to(row.total_cost_usd, 6),
            });
            if include_actual_cost {
                value["actual_total_cost_usd"] = json!(round_to(row.actual_total_cost_usd, 6));
            }
            value
        })
        .collect()
}

fn build_users_me_usage_summary_by_provider(
    rows: &[StoredUsageBreakdownSummaryRow],
) -> Vec<serde_json::Value> {
    rows.iter()
        .map(|row| {
            json!({
                "provider": row.group_key,
                "requests": row.request_count,
                "effective_input_tokens": row.effective_input_tokens,
                "total_tokens": row.total_tokens,
                "total_input_context": row.total_input_context,
                "output_tokens": row.output_tokens,
                "cache_read_tokens": row.cache_read_tokens,
                "cache_creation_tokens": row.cache_creation_tokens,
                "cache_creation_ephemeral_5m_tokens": row.cache_creation_ephemeral_5m_tokens,
                "cache_creation_ephemeral_1h_tokens": row.cache_creation_ephemeral_1h_tokens,
                "cache_hit_rate": users_me_usage_cache_hit_rate(
                    row.total_input_context,
                    row.cache_read_tokens,
                ),
                "total_cost_usd": round_to(row.total_cost_usd, 6),
                "success_rate": if row.request_count == 0 {
                    100.0
                } else {
                    round_to(row.success_count as f64 / row.request_count as f64 * 100.0, 2)
                },
                "avg_response_time_ms": if row.response_time_samples == 0 {
                    0.0
                } else {
                    round_to(row.response_time_sum_ms / row.response_time_samples as f64, 2)
                },
            })
        })
        .collect()
}

fn build_users_me_usage_summary_by_api_format(
    rows: &[StoredUsageBreakdownSummaryRow],
) -> Vec<serde_json::Value> {
    rows.iter()
        .map(|row| {
            json!({
                "api_format": row.group_key,
                "request_count": row.request_count,
                "total_tokens": row.total_tokens,
                "effective_input_tokens": row.effective_input_tokens,
                "total_input_context": row.total_input_context,
                "output_tokens": row.output_tokens,
                "cache_read_tokens": row.cache_read_tokens,
                "cache_creation_tokens": row.cache_creation_tokens,
                "cache_creation_ephemeral_5m_tokens": row.cache_creation_ephemeral_5m_tokens,
                "cache_creation_ephemeral_1h_tokens": row.cache_creation_ephemeral_1h_tokens,
                "cache_hit_rate": users_me_usage_cache_hit_rate(
                    row.total_input_context,
                    row.cache_read_tokens,
                ),
                "total_cost_usd": round_to(row.total_cost_usd, 6),
                "avg_response_time_ms": if row.overall_response_time_samples == 0 {
                    0.0
                } else {
                    round_to(
                        row.overall_response_time_sum_ms
                            / row.overall_response_time_samples as f64,
                        2,
                    )
                },
            })
        })
        .collect()
}

async fn load_users_me_usage_by_ids(
    state: &AppState,
    requested_ids: &BTreeSet<String>,
    user_id: &str,
) -> Result<Vec<StoredRequestUsageAudit>, GatewayError> {
    let usage_ids = requested_ids.iter().cloned().collect::<Vec<_>>();
    let mut items = state.list_request_usage_by_ids(&usage_ids).await?;
    items.retain(|item| item.user_id.as_deref() == Some(user_id));
    Ok(items)
}

async fn resolve_users_me_api_key_names(
    state: &AppState,
    items: &[StoredRequestUsageAudit],
) -> Result<BTreeMap<String, String>, GatewayError> {
    if !state.has_auth_api_key_data_reader() {
        return Ok(BTreeMap::new());
    }

    let api_key_ids = items
        .iter()
        .filter_map(|item| item.api_key_id.clone())
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect::<Vec<_>>();
    if api_key_ids.is_empty() {
        return Ok(BTreeMap::new());
    }

    state.resolve_auth_api_key_names_by_ids(&api_key_ids).await
}

async fn resolve_users_me_search_api_key_context(
    state: &AppState,
    user_id: &str,
    keywords: &[String],
) -> Result<(BTreeMap<String, String>, Vec<Vec<String>>), GatewayError> {
    if !state.has_auth_api_key_data_reader() {
        return Ok((BTreeMap::new(), Vec::new()));
    }

    let user_ids = [user_id.to_string()];
    let export_records = state
        .list_auth_api_key_export_records_by_user_ids(&user_ids)
        .await?;
    let api_key_names = export_records
        .iter()
        .filter_map(|record| {
            record
                .name
                .clone()
                .map(|name| (record.api_key_id.clone(), name))
        })
        .collect::<BTreeMap<_, _>>();
    let matched_api_key_ids_by_keyword = keywords
        .iter()
        .map(|keyword| {
            export_records
                .iter()
                .filter(|record| {
                    record
                        .name
                        .as_deref()
                        .unwrap_or_default()
                        .to_ascii_lowercase()
                        .contains(keyword)
                })
                .map(|record| record.api_key_id.clone())
                .collect::<Vec<_>>()
        })
        .collect::<Vec<_>>();

    Ok((api_key_names, matched_api_key_ids_by_keyword))
}

// Derived filters depend on attempt history and on the client inferred from
// older user agents. Count matches across all database pages before slicing.
async fn personal_usage_page(
    state: &AppState,
    mut query: UsageAuditKeywordSearchQuery,
    filter: &UsersMeUsageRecordFilter,
    offset: usize,
    limit: usize,
) -> Result<
    (
        usize,
        Vec<StoredRequestUsageAudit>,
        BTreeMap<String, UsageAttemptFlags>,
    ),
    GatewayError,
> {
    if filter.attempt.is_none() && filter.client_family.is_none() {
        let total = state.count_usage_audits_by_keyword_search(&query).await?;
        query.limit = Some(limit);
        query.offset = Some(offset);
        let records = state.list_usage_audits_by_keyword_search(&query).await?;
        let flags = resolve_attempt_flags_by_usage_id(state, &records).await?;
        return Ok((usize::try_from(total).unwrap_or(usize::MAX), records, flags));
    }

    const BATCH: usize = 256;
    let mut total = 0;
    let mut page = Vec::with_capacity(limit);
    let mut page_flags = BTreeMap::new();
    let mut scanned = 0;
    query.limit = Some(BATCH);
    loop {
        query.offset = Some(scanned);
        let mut batch = state.list_usage_audits_by_keyword_search(&query).await?;
        let count = batch.len();
        if let Some(family) = filter.client_family.as_deref() {
            batch.retain(|item| {
                users_me_usage_client_family(item)
                    .is_some_and(|value| value.eq_ignore_ascii_case(family))
            });
        }
        let mut attempts = if filter.attempt.is_some() {
            resolve_attempt_flags_by_usage_id(state, &batch).await?
        } else {
            BTreeMap::new()
        };
        for item in batch {
            if let Some(status) = filter.attempt {
                let flags = attempt_flags_for_item(
                    &item,
                    &attempts,
                    state.has_request_candidate_data_reader(),
                );
                if !flags.matches(status) {
                    continue;
                }
            }
            if total >= offset && page.len() < limit {
                if let Some(flags) = attempts.remove(&item.id) {
                    page_flags.insert(item.id.clone(), flags);
                }
                page.push(item);
            }
            total += 1;
        }
        if count < BATCH {
            break;
        }
        scanned += count;
    }
    if filter.attempt.is_none() {
        page_flags = resolve_attempt_flags_by_usage_id(state, &page).await?;
    }
    Ok((total, page, page_flags))
}

pub(super) async fn handle_users_me_usage_get(
    state: &AppState,
    request_context: &GatewayPublicRequestContext,
    headers: &http::HeaderMap,
) -> Response<Body> {
    if !state.has_usage_data_reader() {
        return build_users_me_usage_reader_unavailable_response();
    }

    let auth = match resolve_authenticated_local_user(state, request_context, headers).await {
        Ok(value) => value,
        Err(response) => return response,
    };
    let query = request_context.request_query_string.as_deref();
    let precise_range =
        match crate::api::handlers::shared::time_bounds::resolve_precise_time_bounds(query) {
            Ok(value) => value,
            Err(detail) => return admin_stats_bad_request_response(detail),
        };
    let time_range = match AdminStatsTimeRange::resolve_optional(query) {
        Ok(value) => value,
        Err(detail) => return admin_stats_bad_request_response(detail),
    };
    let search = query_param_value(query, "search");
    let limit = match parse_users_me_usage_limit(query) {
        Ok(value) => value,
        Err(detail) => return admin_stats_bad_request_response(detail),
    };
    let offset = match parse_users_me_usage_offset(query) {
        Ok(value) => value,
        Err(detail) => return admin_stats_bad_request_response(detail),
    };
    let record_filter = parse_users_me_usage_record_filter(query);
    let dashboard_only = query_param_value(query, "record_scope").as_deref() == Some("dashboard");

    // When no time range is specified, default to 7 days to avoid full-table scans.
    let effective_time_range = time_range.or_else(|| {
        let today = Utc::now().date_naive();
        let start_date = today
            .checked_sub_signed(chrono::Duration::days(6))
            .unwrap_or(today);
        Some(AdminStatsTimeRange {
            start_date,
            end_date: today,
            tz_offset_minutes: 0,
        })
    });

    let include_actual_cost = auth.user.role.eq_ignore_ascii_case("admin");
    let auth_api_key_reader_available = state.has_auth_api_key_data_reader();
    let mut usage_summary =
        aether_data_contracts::repository::usage::StoredUsageDashboardSummary::default();
    let mut summary_by_model = Vec::<StoredUsageBreakdownSummaryRow>::new();
    let mut summary_by_provider = Vec::<StoredUsageBreakdownSummaryRow>::new();
    let mut summary_by_api_format = Vec::<StoredUsageBreakdownSummaryRow>::new();
    let mut api_key_names = BTreeMap::new();
    let mut total_record_count = 0usize;
    let mut record_items = Vec::<StoredRequestUsageAudit>::new();
    let mut record_attempts = BTreeMap::new();

    if let Some((created_from_unix_secs, created_until_unix_secs)) = precise_range.or_else(|| {
        effective_time_range
            .as_ref()
            .and_then(AdminStatsTimeRange::to_unix_bounds)
    }) {
        usage_summary = match state
            .summarize_dashboard_usage(&UsageDashboardSummaryQuery {
                created_from_unix_secs,
                created_until_unix_secs,
                user_id: Some(auth.user.id.clone()),
            })
            .await
        {
            Ok(value) => value,
            Err(err) => {
                return build_auth_error_response(
                    http::StatusCode::INTERNAL_SERVER_ERROR,
                    format!("user usage summary lookup failed: {err:?}"),
                    false,
                );
            }
        };
        summary_by_model = match state
            .summarize_usage_breakdown(&UsageBreakdownSummaryQuery {
                created_from_unix_secs,
                created_until_unix_secs,
                user_id: Some(auth.user.id.clone()),
                provider_name: None,
                model: None,
                api_format: None,
                exclude_status_codes: Vec::new(),
                group_by: UsageBreakdownGroupBy::Model,
            })
            .await
        {
            Ok(value) => value,
            Err(err) => {
                return build_auth_error_response(
                    http::StatusCode::INTERNAL_SERVER_ERROR,
                    format!("user usage model breakdown lookup failed: {err:?}"),
                    false,
                );
            }
        };
        if include_actual_cost {
            summary_by_provider = match state
                .summarize_usage_breakdown(&UsageBreakdownSummaryQuery {
                    created_from_unix_secs,
                    created_until_unix_secs,
                    user_id: Some(auth.user.id.clone()),
                    provider_name: None,
                    model: None,
                    api_format: None,
                    exclude_status_codes: Vec::new(),
                    group_by: UsageBreakdownGroupBy::Provider,
                })
                .await
            {
                Ok(value) => value,
                Err(err) => {
                    return build_auth_error_response(
                        http::StatusCode::INTERNAL_SERVER_ERROR,
                        format!("user usage provider breakdown lookup failed: {err:?}"),
                        false,
                    );
                }
            };
        }
        summary_by_api_format = match state
            .summarize_usage_breakdown(&UsageBreakdownSummaryQuery {
                created_from_unix_secs,
                created_until_unix_secs,
                user_id: Some(auth.user.id.clone()),
                provider_name: None,
                model: None,
                api_format: None,
                exclude_status_codes: Vec::new(),
                group_by: UsageBreakdownGroupBy::ApiFormat,
            })
            .await
        {
            Ok(value) => value,
            Err(err) => {
                return build_auth_error_response(
                    http::StatusCode::INTERNAL_SERVER_ERROR,
                    format!("user usage api_format breakdown lookup failed: {err:?}"),
                    false,
                );
            }
        };

        let keywords = search
            .as_deref()
            .map(parse_users_me_usage_search_keywords)
            .unwrap_or_default();
        let matched_api_key_ids_by_keyword;
        if keywords.is_empty() {
            matched_api_key_ids_by_keyword = Vec::new();
        } else {
            (api_key_names, matched_api_key_ids_by_keyword) =
                match resolve_users_me_search_api_key_context(state, &auth.user.id, &keywords).await
                {
                    Ok(value) => value,
                    Err(_) => return build_users_me_usage_reader_unavailable_response(),
                };
        }

        // With an empty keyword list this has the same account, date and model
        // constraints as a regular list. Both count and page share this query.
        let record_query = UsageAuditKeywordSearchQuery {
            dashboard_only,
            created_from_unix_secs: Some(created_from_unix_secs),
            created_until_unix_secs: Some(created_until_unix_secs),
            user_id: Some(auth.user.id.clone()),
            model: record_filter.model.clone(),
            api_key_id: record_filter.api_key_id.clone(),
            api_format: record_filter.api_format.clone(),
            exclude_unknown_model_or_provider: record_filter.hide_unknown,
            statuses: record_filter.statuses.clone(),
            is_stream: record_filter.is_stream,
            is_websocket: record_filter.is_websocket,
            error_only: record_filter.error_only,
            keywords,
            matched_api_key_ids_by_keyword,
            auth_api_key_reader_available,
            newest_first: true,
            ..Default::default()
        };
        (total_record_count, record_items, record_attempts) =
            match personal_usage_page(state, record_query, &record_filter, offset, limit).await {
                Ok(page) => page,
                Err(_) => return build_users_me_usage_reader_unavailable_response(),
            };
        if api_key_names.is_empty() {
            api_key_names = match resolve_users_me_api_key_names(state, &record_items).await {
                Ok(value) => value,
                Err(_) => return build_users_me_usage_reader_unavailable_response(),
            };
        }
    }

    let total_requests = usage_summary.total_requests;
    let total_input_tokens = usage_summary.input_tokens;
    let total_output_tokens = usage_summary.output_tokens;
    let total_tokens = usage_summary.total_tokens;
    let total_cost = round_to(usage_summary.total_cost_usd, 6);
    let total_actual_cost = round_to(usage_summary.actual_total_cost_usd, 6);
    let avg_response_time = if usage_summary.response_time_samples == 0 {
        0.0
    } else {
        round_to(
            usage_summary.response_time_sum_ms
                / usage_summary.response_time_samples as f64
                / 1000.0,
            2,
        )
    };

    let records = record_items
        .into_iter()
        .map(|item| {
            let flags = attempt_flags_for_item(
                &item,
                &record_attempts,
                state.has_request_candidate_data_reader(),
            );
            let mut record = build_users_me_usage_record_payload(
                &item,
                include_actual_cost,
                &api_key_names,
                auth_api_key_reader_available,
            );
            // Routing identities and skip reasons stay in the admin response.
            record["has_fallback"] = json!(flags.has_fallback);
            record["has_retry"] = json!(flags.has_retry);
            record["has_skipped_candidate"] = json!(flags.has_skipped_candidate);
            record
        })
        .collect::<Vec<_>>();

    let wallet = state
        .read_wallet_snapshot_for_auth(&auth.user.id, "", false)
        .await
        .ok()
        .flatten();

    let mut payload = json!({
        "total_requests": total_requests,
        "total_input_tokens": total_input_tokens,
        "total_output_tokens": total_output_tokens,
        "total_tokens": total_tokens,
        "total_cost": total_cost,
        "avg_response_time": avg_response_time,
        "billing": build_auth_wallet_summary_payload(wallet.as_ref()),
        "summary_by_model": build_users_me_usage_summary_by_model(&summary_by_model, include_actual_cost),
        "summary_by_api_format": build_users_me_usage_summary_by_api_format(&summary_by_api_format),
        "pagination": {
            "total": total_record_count,
            "filters_applied": true,
            "record_scope": if dashboard_only { "dashboard" } else { "all" },
            "limit": limit,
            "offset": offset,
            "has_more": offset.saturating_add(limit) < total_record_count,
        },
        "records": records,
    });
    if include_actual_cost {
        payload["total_actual_cost"] = json!(total_actual_cost);
        payload["summary_by_provider"] = json!(build_users_me_usage_summary_by_provider(
            &summary_by_provider
        ));
    }
    Json(payload).into_response()
}

pub(super) async fn handle_users_me_usage_active_get(
    state: &AppState,
    request_context: &GatewayPublicRequestContext,
    headers: &http::HeaderMap,
) -> Response<Body> {
    if !state.has_usage_data_reader() {
        return build_users_me_usage_reader_unavailable_response();
    }

    let auth = match resolve_authenticated_local_user(state, request_context, headers).await {
        Ok(value) => value,
        Err(response) => return response,
    };
    let ids = match parse_users_me_usage_ids(request_context.request_query_string.as_deref()) {
        Ok(value) => value,
        Err(message) => {
            return build_auth_error_response(http::StatusCode::BAD_REQUEST, message, false);
        }
    };
    // When polling for active (pending/streaming) requests without specific ids,
    // limit to the last 1 hour to avoid scanning all historical records.
    let items = match ids.as_ref() {
        Some(ids) => match load_users_me_usage_by_ids(state, ids, &auth.user.id).await {
            Ok(mut value) => {
                value.sort_by(|left, right| {
                    right
                        .created_at_unix_ms
                        .cmp(&left.created_at_unix_ms)
                        .then_with(|| left.id.cmp(&right.id))
                });
                value
            }
            Err(err) => {
                return build_auth_error_response(
                    http::StatusCode::INTERNAL_SERVER_ERROR,
                    format!("user active usage lookup failed: {err:?}"),
                    false,
                );
            }
        },
        None => match state
            .list_usage_audits(&UsageAuditListQuery {
                created_from_unix_secs: Some(Utc::now().timestamp().saturating_sub(3600) as u64),
                created_until_unix_secs: None,
                user_id: Some(auth.user.id.clone()),
                provider_name: None,
                model: None,
                api_format: None,
                client_family: None,
                exclude_unknown_model_or_provider: false,
                statuses: Some(vec!["pending".to_string(), "streaming".to_string()]),
                exclude_status_codes: Vec::new(),
                is_stream: None,
                is_websocket: None,
                error_only: false,
                limit: Some(50),
                offset: None,
                newest_first: true,
                ..Default::default()
            })
            .await
        {
            Ok(value) => value,
            Err(err) => {
                return build_auth_error_response(
                    http::StatusCode::INTERNAL_SERVER_ERROR,
                    format!("user active usage lookup failed: {err:?}"),
                    false,
                );
            }
        },
    };

    let items = if ids.is_some() {
        items
    } else {
        items
            .into_iter()
            .filter(|item| !users_me_usage_is_failed(item))
            .collect::<Vec<_>>()
    };
    let active_state_overrides =
        match resolve_users_me_usage_active_state_overrides_by_request_id(state, &items).await {
            Ok(value) => value,
            Err(err) => {
                return build_auth_error_response(
                    http::StatusCode::INTERNAL_SERVER_ERROR,
                    format!("user active usage candidate lookup failed: {err:?}"),
                    false,
                );
            }
        };

    Json(json!({
        "requests": items
            .iter()
            .map(|item| {
                let mut payload = build_users_me_usage_active_payload(item);
                if let (Some(payload), Some(overrides)) = (
                    payload.as_object_mut(),
                    active_state_overrides
                        .get(&item.request_id)
                        .and_then(Value::as_object),
                ) {
                    for (key, value) in overrides {
                        payload.insert(key.clone(), value.clone());
                    }
                }
                payload
            })
            .collect::<Vec<_>>(),
    }))
    .into_response()
}

pub(super) async fn handle_users_me_usage_interval_timeline_get(
    state: &AppState,
    request_context: &GatewayPublicRequestContext,
    headers: &http::HeaderMap,
) -> Response<Body> {
    if !state.has_usage_data_reader() {
        return build_users_me_usage_reader_unavailable_response();
    }

    let auth = match resolve_authenticated_local_user(state, request_context, headers).await {
        Ok(value) => value,
        Err(response) => return response,
    };
    let query = request_context.request_query_string.as_deref();
    let hours = match parse_users_me_usage_hours(query) {
        Ok(value) => value,
        Err(detail) => return admin_stats_bad_request_response(detail),
    };
    let limit = match parse_users_me_usage_timeline_limit(query) {
        Ok(value) => value,
        Err(detail) => return admin_stats_bad_request_response(detail),
    };
    let now_unix_secs = u64::try_from(Utc::now().timestamp()).unwrap_or_default();
    let created_from_unix_secs = now_unix_secs.saturating_sub(u64::from(hours) * 3600);

    let intervals = match state
        .list_usage_cache_affinity_intervals(&UsageCacheAffinityIntervalQuery {
            created_from_unix_secs,
            created_until_unix_secs: now_unix_secs.saturating_add(1),
            group_by: UsageCacheAffinityIntervalGroupBy::User,
            user_id: Some(auth.user.id.clone()),
            api_key_id: None,
        })
        .await
    {
        Ok(value) => value,
        Err(err) => {
            return build_auth_error_response(
                http::StatusCode::INTERNAL_SERVER_ERROR,
                format!("user interval timeline lookup failed: {err:?}"),
                false,
            );
        }
    };

    // 按请求顺序抽样并保留首尾点，避免窗口末尾的稀疏请求被截掉。
    let total_points = intervals.len();
    let points = sample_interval_timeline(intervals, limit)
        .into_iter()
        .map(|row| {
            json!({
                "x": unix_secs_to_rfc3339(row.created_at_unix_secs),
                "y": round_to(row.interval_minutes, 2),
                "model": row.model,
            })
        })
        .collect::<Vec<_>>();

    Json(json!({
        "analysis_period_hours": hours,
        "total_points": total_points,
        "truncated": points.len() < total_points,
        "points": points,
    }))
    .into_response()
}

pub(super) async fn handle_users_me_usage_heatmap_get(
    state: &AppState,
    request_context: &GatewayPublicRequestContext,
    headers: &http::HeaderMap,
) -> Response<Body> {
    if !state.has_usage_data_reader() {
        return build_users_me_usage_reader_unavailable_response();
    }

    let auth = match resolve_authenticated_local_user(state, request_context, headers).await {
        Ok(value) => value,
        Err(response) => return response,
    };
    let today = Utc::now().date_naive();
    let start_date = today
        .checked_sub_signed(chrono::Duration::days(364))
        .unwrap_or(today);
    let Some(start_of_day) = start_date.and_hms_opt(0, 0, 0) else {
        return build_auth_error_response(
            http::StatusCode::INTERNAL_SERVER_ERROR,
            "heatmap start date is invalid",
            false,
        );
    };
    let created_from_unix_secs = u64::try_from(
        chrono::DateTime::<chrono::Utc>::from_naive_utc_and_offset(start_of_day, chrono::Utc)
            .timestamp(),
    )
    .unwrap_or_default();

    let summaries = match build_usage_heatmap_summaries(
        state,
        created_from_unix_secs,
        start_date,
        today,
        Some(auth.user.id.as_str()),
    )
    .await
    {
        Ok(value) => value,
        Err(err) => {
            return build_auth_error_response(
                http::StatusCode::INTERNAL_SERVER_ERROR,
                format!("user heatmap lookup failed: {err:?}"),
                false,
            );
        }
    };

    let include_actual_cost = auth.user.role.eq_ignore_ascii_case("admin");
    let grouped: std::collections::HashMap<String, _> =
        summaries.into_iter().map(|s| (s.date.clone(), s)).collect();

    let mut max_requests = 0_u64;
    let mut active_days = 0_u64;
    let mut cursor = start_date;
    let mut days = Vec::new();
    while cursor <= today {
        let date_str = cursor.to_string();
        let (requests, total_tokens, total_cost, actual_total_cost) =
            if let Some(s) = grouped.get(&date_str) {
                (
                    s.requests,
                    s.total_tokens,
                    s.total_cost_usd,
                    s.actual_total_cost_usd,
                )
            } else {
                (0, 0, 0.0, 0.0)
            };
        max_requests = max_requests.max(requests);
        if requests > 0 {
            active_days = active_days.saturating_add(1);
        }
        let mut day = json!({
            "date": date_str,
            "requests": requests,
            "total_tokens": total_tokens,
            "total_cost": round_to(total_cost, 6),
        });
        if include_actual_cost {
            day["actual_total_cost"] = json!(round_to(actual_total_cost, 6));
        }
        days.push(day);
        cursor = cursor
            .checked_add_signed(chrono::Duration::days(1))
            .unwrap_or(today + chrono::Duration::days(1));
    }

    Json(json!({
        "start_date": start_date.to_string(),
        "end_date": today.to_string(),
        "total_days": days.len(),
        "active_days": active_days,
        "max_requests": max_requests,
        "days": days,
    }))
    .into_response()
}

async fn build_usage_heatmap_summaries(
    state: &AppState,
    created_from_unix_secs: u64,
    _start_date: chrono::NaiveDate,
    _today: chrono::NaiveDate,
    user_id: Option<&str>,
) -> Result<Vec<StoredUsageDailySummary>, GatewayError> {
    let query = aether_data_contracts::repository::usage::UsageDailyHeatmapQuery {
        created_from_unix_secs,
        user_id: user_id.map(ToOwned::to_owned),
        admin_mode: user_id.is_none(),
    };
    let mut summaries = state.summarize_usage_daily_heatmap(&query).await?;
    summaries.sort_by(|left, right| left.date.cmp(&right.date));
    Ok(summaries)
}

#[cfg(test)]
mod tests;
