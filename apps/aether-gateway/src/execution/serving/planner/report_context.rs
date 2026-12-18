use std::collections::BTreeMap;

use aether_ai_serving::{
    build_ai_execution_report_context,
    insert_provider_stream_event_api_format as insert_ai_provider_stream_event_api_format,
    provider_stream_event_api_format_for_provider_type as ai_provider_stream_event_api_format_for_provider_type,
    AiExecutionReportContextParts, AiRequestOrigin, STICKY_KEY_ATTEMPTS_REPORT_FIELD,
};
use aether_data_contracts::repository::usage::CHAT_PII_REDACTION_METADATA_KEY;
use aether_runtime_state::RuntimeLockLease;
use aether_scheduling_routing::ResolvedRoutingPolicy;
use aether_scheduling_selection::{ClientSessionAffinity, SchedulerRankingOutcome};
use serde_json::{Map, Value};

use crate::dispatch::client_session_affinity::{
    client_session_affinity_report_context_value, CLIENT_SESSION_AFFINITY_REPORT_CONTEXT_FIELD,
};
use crate::dispatch::scheduler::affinity::insert_scheduler_affinity_policy_report_context_field;
use crate::execution::orchestration::{
    insert_pool_key_lease_report_context_fields, ExecutionAttemptIdentity,
    ROUTING_EXECUTION_POLICY_REPORT_FIELD, ROUTING_POOL_POLICY_OVERRIDE_REPORT_FIELD,
    SCHEDULER_AFFINITY_EPOCH_REPORT_FIELD,
};
use crate::execution::serving::{
    request_origin_from_headers, request_path_implies_stream_request, sanitize_request_path,
    sanitize_request_path_and_query, sanitize_request_query_string, ExecutionRuntimeAuthContext,
    RequestOrigin,
};

pub(crate) struct LocalExecutionReportContextParts<'a> {
    pub(crate) auth_context: &'a ExecutionRuntimeAuthContext,
    pub(crate) request_id: &'a str,
    pub(crate) candidate_id: &'a str,
    pub(crate) attempt_identity: ExecutionAttemptIdentity,
    pub(crate) model: &'a str,
    pub(crate) provider_name: &'a str,
    pub(crate) provider_id: &'a str,
    pub(crate) endpoint_id: &'a str,
    pub(crate) key_id: &'a str,
    pub(crate) key_name: Option<&'a str>,
    pub(crate) model_id: Option<&'a str>,
    pub(crate) global_model_id: Option<&'a str>,
    pub(crate) global_model_name: Option<&'a str>,
    pub(crate) provider_api_format: &'a str,
    pub(crate) client_api_format: &'a str,
    pub(crate) mapped_model: Option<&'a str>,
    pub(crate) candidate_group_id: Option<&'a str>,
    pub(crate) pool_key_lease: Option<&'a RuntimeLockLease>,
    pub(crate) ranking: Option<&'a SchedulerRankingOutcome>,
    pub(crate) upstream_url: Option<&'a str>,
    pub(crate) header_rules: Option<&'a Value>,
    pub(crate) body_rules: Option<&'a Value>,
    pub(crate) provider_request_method: Option<Value>,
    pub(crate) provider_request_headers: Option<&'a BTreeMap<String, String>>,
    pub(crate) original_headers: &'a http::HeaderMap,
    pub(crate) request_path: Option<&'a str>,
    pub(crate) request_query_string: Option<&'a str>,
    pub(crate) request_origin: Option<RequestOrigin>,
    pub(crate) original_request_body_json: Option<&'a Value>,
    pub(crate) original_request_body_base64: Option<&'a str>,
    pub(crate) client_session_affinity: Option<&'a ClientSessionAffinity>,
    pub(crate) routing_policy: Option<&'a ResolvedRoutingPolicy>,
    pub(crate) scheduler_affinity_epoch: Option<u64>,
    /// Routing policy sticky-key attempt budget; read back by the attempt
    /// loop to derive same-key retries lazily.
    pub(crate) sticky_key_attempts: Option<u32>,
    pub(crate) client_requested_stream: bool,
    pub(crate) upstream_is_stream: bool,
    pub(crate) has_envelope: bool,
    pub(crate) needs_conversion: bool,
    pub(crate) extra_fields: Map<String, Value>,
}

/// 把“本请求确实命中过敏感信息脱敏”写进 report context，最终投影为使用记录的
/// `chat_pii_redaction` 元数据。
///
/// HTTP 路径由 planner 的脱敏结果直接给出命中事实（`request_redacted`）；
/// Responses WebSocket 路径在规划前就完成了脱敏，planner 看到的事件已是占位符态，
/// 命中事实由 [`crate::privacy::ChatPiiRedactionTurnMarker`] 扩展带进来。
/// 只在真正发生替换时写入，避免把“功能开着”误标成“这次脱敏了”。
pub(crate) fn mark_chat_pii_redaction(
    extra_fields: &mut Map<String, Value>,
    parts: &http::request::Parts,
    request_redacted: bool,
) {
    if request_redacted
        || parts
            .extensions
            .get::<crate::privacy::ChatPiiRedactionTurnMarker>()
            .is_some()
    {
        extra_fields.insert(
            CHAT_PII_REDACTION_METADATA_KEY.to_string(),
            Value::Bool(true),
        );
    }
}

pub(crate) fn build_local_execution_report_context(
    parts: LocalExecutionReportContextParts<'_>,
) -> Value {
    let RequestOrigin {
        client_ip,
        user_agent,
        forwarded_headers_trusted,
    } = parts
        .request_origin
        .unwrap_or_else(|| request_origin_from_headers(parts.original_headers));
    let original_headers =
        collect_report_context_original_headers(parts.original_headers, forwarded_headers_trusted);
    let original_request_body =
        crate::execution::serving::build_report_context_original_request_echo(
            parts.original_request_body_json,
            parts.original_request_body_base64,
        );
    let mut extra_fields = parts.extra_fields;
    let route = parts.routing_policy;
    aether_billing::RequestPricing {
        user_id: &parts.auth_context.user_id,
        standalone_key: parts.auth_context.api_key_is_standalone,
        global_model_id: parts.global_model_id,
        provider_id: parts.provider_id,
        routing_group_id: route.and_then(|policy| policy.group_id.as_deref()),
        routing_group_name: route.and_then(|policy| policy.group_name.as_deref()),
        routing_multiplier: route.map(|policy| policy.billing_multiplier),
    }
    .record(&mut extra_fields);
    if let Some(value) = parts
        .client_session_affinity
        .and_then(client_session_affinity_report_context_value)
    {
        if let Some(client_family) = value
            .as_object()
            .and_then(|object| object.get("client_family"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|client_family| !client_family.is_empty())
        {
            extra_fields.insert(
                "client_family".to_string(),
                Value::String(client_family.to_ascii_lowercase()),
            );
        }
        extra_fields.insert(
            CLIENT_SESSION_AFFINITY_REPORT_CONTEXT_FIELD.to_string(),
            value,
        );
    }
    if forwarded_headers_trusted {
        if let Some(incoming_tls) =
            crate::execution::serving::tls_fingerprint_from_headers(parts.original_headers)
        {
            merge_incoming_tls_fingerprint(&mut extra_fields, incoming_tls);
        }
    }
    insert_pool_key_lease_report_context_fields(&mut extra_fields, parts.pool_key_lease);
    insert_scheduler_affinity_policy_report_context_field(&mut extra_fields, parts.routing_policy);
    if let Some(policy) = parts.routing_policy {
        if let Ok(value) = serde_json::to_value(&policy.execution_policy) {
            extra_fields.insert(ROUTING_EXECUTION_POLICY_REPORT_FIELD.to_string(), value);
        }
    }
    if let Some(override_policy) = parts
        .routing_policy
        .and_then(|policy| policy.pool_policy_overrides.get(parts.provider_id))
        .filter(|override_policy| !override_policy.scheduling_presets.is_empty())
    {
        if let Ok(value) = serde_json::to_value(override_policy) {
            extra_fields.insert(ROUTING_POOL_POLICY_OVERRIDE_REPORT_FIELD.to_string(), value);
        }
    }
    if let Some(epoch) = parts.scheduler_affinity_epoch {
        extra_fields.insert(
            SCHEDULER_AFFINITY_EPOCH_REPORT_FIELD.to_string(),
            Value::Number(epoch.into()),
        );
    }
    if let Some(sticky_key_attempts) = parts.sticky_key_attempts {
        extra_fields.insert(
            STICKY_KEY_ATTEMPTS_REPORT_FIELD.to_string(),
            Value::Number(sticky_key_attempts.into()),
        );
    }
    insert_request_path_fields(
        &mut extra_fields,
        parts.request_path,
        parts.request_query_string,
    );
    let client_requested_stream = parts.client_requested_stream
        || parts
            .request_path
            .is_some_and(request_path_implies_stream_request);

    build_ai_execution_report_context(AiExecutionReportContextParts {
        auth_context: parts.auth_context,
        request_id: parts.request_id,
        candidate_id: parts.candidate_id,
        candidate_index: parts.attempt_identity.candidate_index,
        retry_index: parts.attempt_identity.retry_index,
        pool_key_index: parts.attempt_identity.pool_key_index,
        model: parts.model,
        provider_name: parts.provider_name,
        provider_id: parts.provider_id,
        endpoint_id: parts.endpoint_id,
        key_id: parts.key_id,
        key_name: parts.key_name,
        model_id: parts.model_id,
        global_model_id: parts.global_model_id,
        global_model_name: parts.global_model_name,
        provider_api_format: parts.provider_api_format,
        client_api_format: parts.client_api_format,
        mapped_model: parts.mapped_model,
        candidate_group_id: parts.candidate_group_id,
        ranking: parts.ranking,
        upstream_url: parts.upstream_url,
        header_rules: parts.header_rules,
        body_rules: parts.body_rules,
        provider_request_method: parts.provider_request_method,
        provider_request_headers: parts.provider_request_headers,
        original_headers: &original_headers,
        original_request_body,
        request_origin: AiRequestOrigin {
            client_ip,
            user_agent,
        },
        client_requested_stream,
        upstream_is_stream: parts.upstream_is_stream,
        has_envelope: parts.has_envelope,
        needs_conversion: parts.needs_conversion,
        extra_fields,
    })
}

fn collect_report_context_original_headers(
    headers: &http::HeaderMap,
    forwarded_headers_trusted: bool,
) -> BTreeMap<String, String> {
    let mut collected = crate::execution::serving::collect_control_headers(headers);
    if !forwarded_headers_trusted {
        collected.retain(|name, _| !name.starts_with("x-aether-tls-"));
    }
    collected
}

fn insert_request_path_fields(
    extra_fields: &mut Map<String, Value>,
    request_path: Option<&str>,
    request_query_string: Option<&str>,
) {
    let Some(path) = request_path.and_then(sanitize_request_path) else {
        return;
    };
    let query = request_query_string.and_then(sanitize_request_query_string);
    let path_and_query = sanitize_request_path_and_query(path.as_str(), query.as_deref())
        .unwrap_or_else(|| path.clone());
    extra_fields
        .entry("request_path".to_string())
        .or_insert_with(|| Value::String(path.clone()));
    if let Some(query) = query.clone() {
        extra_fields
            .entry("request_query_string".to_string())
            .or_insert_with(|| Value::String(query.to_string()));
    }
    extra_fields
        .entry("request_path_and_query".to_string())
        .or_insert_with(|| Value::String(path_and_query));
}

pub(crate) fn provider_stream_event_api_format_for_provider_type(
    provider_type: &str,
) -> Option<&'static str> {
    ai_provider_stream_event_api_format_for_provider_type(provider_type)
}

pub(crate) fn insert_provider_stream_event_api_format(
    extra_fields: &mut Map<String, Value>,
    provider_type: &str,
) {
    insert_ai_provider_stream_event_api_format(extra_fields, provider_type);
}

pub(crate) fn insert_native_client_envelope_name(
    extra_fields: &mut Map<String, Value>,
    envelope_name: &str,
    request_path: &str,
) {
    if envelope_name.eq_ignore_ascii_case("antigravity:v1internal")
        && request_path == "/v1internal:streamGenerateContent"
    {
        extra_fields.insert(
            "client_envelope_name".to_string(),
            Value::String(envelope_name.to_string()),
        );
    }
}

fn merge_incoming_tls_fingerprint(extra_fields: &mut Map<String, Value>, incoming_tls: Value) {
    let entry = extra_fields
        .entry("tls_fingerprint".to_string())
        .or_insert_with(|| Value::Object(Map::new()));
    if let Value::Object(object) = entry {
        object.insert("incoming".to_string(), incoming_tls);
    }
}

#[cfg(test)]
mod tests;
