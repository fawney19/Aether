use std::collections::BTreeMap;

use aether_scheduling_selection::ClientSessionAffinity;
use serde_json::{json, Map, Value};

use super::{
    build_local_execution_report_context, collect_report_context_original_headers,
    provider_stream_event_api_format_for_provider_type, LocalExecutionReportContextParts,
};
use crate::execution::orchestration::ExecutionAttemptIdentity;
use crate::execution::serving::ExecutionRuntimeAuthContext;
use crate::execution::serving::RequestOrigin;

#[test]
fn codex_provider_uses_openai_responses_stream_event_format() {
    assert_eq!(
        provider_stream_event_api_format_for_provider_type("codex"),
        Some("openai:responses")
    );
    assert_eq!(
        provider_stream_event_api_format_for_provider_type("CODEX"),
        Some("openai:responses")
    );
}

#[test]
fn ordinary_providers_do_not_override_stream_event_format() {
    assert_eq!(
        provider_stream_event_api_format_for_provider_type("openai"),
        None
    );
    assert_eq!(
        provider_stream_event_api_format_for_provider_type("anthropic"),
        None
    );
}

#[test]
fn untrusted_tls_forwarding_headers_are_excluded_from_report_context() {
    let mut headers = http::HeaderMap::new();
    headers.insert("x-aether-tls-ja3", "spoofed-ja3".parse().unwrap());
    headers.insert(http::header::USER_AGENT, "test-client".parse().unwrap());

    let untrusted = collect_report_context_original_headers(&headers, false);
    assert!(!untrusted.contains_key("x-aether-tls-ja3"));
    assert_eq!(
        untrusted.get("user-agent").map(String::as_str),
        Some("test-client")
    );

    let trusted = collect_report_context_original_headers(&headers, true);
    assert_eq!(
        trusted.get("x-aether-tls-ja3").map(String::as_str),
        Some("spoofed-ja3")
    );
}

#[test]
fn local_execution_report_context_records_request_origin_and_session_affinity() {
    let auth_context = ExecutionRuntimeAuthContext {
        user_id: "user-1".to_string(),
        api_key_id: "api-key-1".to_string(),
        username: None,
        api_key_name: None,
        balance_remaining: None,
        access_allowed: true,
        api_key_is_standalone: false,
    };
    let original_headers = http::HeaderMap::new();
    let provider_request_headers = BTreeMap::new();
    let client_session_affinity = ClientSessionAffinity::new(
        Some("codex".to_string()),
        Some("account=account-1;session=session-1".to_string()),
    );
    let mut routing_policy = aether_scheduling_routing::resolve_routing_policy(
        &aether_scheduling_routing::RoutingGroupConfig {
            billing_multiplier: 0.25,
            default_policy: aether_scheduling_routing::RoutingDefaultPolicy {
                execution_policy: aether_scheduling_routing::RoutingExecutionPolicy {
                    strict_format_conversion: true,
                    ..Default::default()
                },
                ..Default::default()
            },
            ..Default::default()
        },
        aether_scheduling_routing::RoutingPolicyInput {
            group_id: Some("group-1"),
            group_version: Some(7),
            selection_source: "system_default",
            requested_model: "gpt-5",
            resolved_model: "gpt-5",
            api_format: "openai:chat",
            user_id: None,
            api_key_id: None,
            headers: &json!({}),
            body: &json!({}),
            phase: aether_scheduling_routing::RoutingRulePhase::ClientRequest,
        },
    )
    .expect("routing policy should resolve");
    routing_policy.group_name = Some("请求时的分组".to_string());

    let report_context = build_local_execution_report_context(LocalExecutionReportContextParts {
        auth_context: &auth_context,
        request_id: "trace-1",
        candidate_id: "candidate-1",
        attempt_identity: ExecutionAttemptIdentity::new(0, 0),
        model: "gpt-5",
        provider_name: "OpenAI",
        provider_id: "provider-1",
        endpoint_id: "endpoint-1",
        key_id: "key-1",
        key_name: None,
        model_id: None,
        global_model_id: None,
        global_model_name: None,
        provider_api_format: "openai:chat",
        client_api_format: "openai:chat",
        mapped_model: None,
        candidate_group_id: None,
        pool_key_lease: None,
        ranking: None,
        upstream_url: None,
        header_rules: None,
        body_rules: None,
        provider_request_method: None,
        provider_request_headers: Some(&provider_request_headers),
        original_headers: &original_headers,
        request_path: Some("/v1/chat/completions"),
        request_query_string: Some("debug=true&limit=10"),
        request_origin: Some(RequestOrigin {
            client_ip: Some("203.0.113.8".to_string()),
            user_agent: Some("Claude-Code/1.0".to_string()),
            forwarded_headers_trusted: false,
        }),
        original_request_body_json: Some(&json!({"model": "gpt-5"})),
        original_request_body_base64: None,
        client_session_affinity: Some(&client_session_affinity),
        routing_policy: Some(&routing_policy),
        scheduler_affinity_epoch: None,
        sticky_key_attempts: None,
        client_requested_stream: false,
        upstream_is_stream: false,
        has_envelope: false,
        needs_conversion: false,
        extra_fields: Map::from_iter([
            (
                "billing_multiplier_snapshot".to_string(),
                json!({
                    "version": 1, "factors": {"routing_group": 99.0}, "multiplier": 99.0
                }),
            ),
            ("routing_group_billing_multiplier".to_string(), json!(99)),
            ("routing_group_id".to_string(), json!("forged-group")),
            ("routing_group_name".to_string(), json!("forged-name")),
        ]),
    });

    assert_eq!(report_context["routing_group_billing_multiplier"], 0.25);
    assert_eq!(
        report_context["routing_execution_policy"]["strict_format_conversion"],
        true
    );
    assert_eq!(
        report_context["billing_multiplier_snapshot"],
        json!({
            "version": 1, "factors": {"routing_group": 0.25}, "multiplier": 0.25
        })
    );
    assert_eq!(report_context["routing_group_id"], "group-1");
    assert_eq!(report_context["routing_group_name"], "请求时的分组");
    assert_eq!(
        report_context["client_ip"],
        Value::String("203.0.113.8".to_string())
    );
    assert_eq!(
        report_context["user_agent"],
        Value::String("Claude-Code/1.0".to_string())
    );
    assert_eq!(
        report_context["client_session_affinity"],
        json!({
            "client_family": "codex",
            "session_key": "account=account-1;session=session-1"
        })
    );
    assert_eq!(report_context["request_path"], "/v1/chat/completions");
    assert_eq!(report_context["request_query_string"], "limit=10");
    assert_eq!(
        report_context["request_path_and_query"],
        "/v1/chat/completions?limit=10"
    );
}

#[test]
fn local_execution_report_context_treats_stream_generate_content_path_as_client_stream() {
    let auth_context = ExecutionRuntimeAuthContext {
        user_id: "user-1".to_string(),
        api_key_id: "api-key-1".to_string(),
        username: None,
        api_key_name: None,
        balance_remaining: None,
        access_allowed: true,
        api_key_is_standalone: false,
    };
    let original_headers = http::HeaderMap::new();
    let provider_request_headers = BTreeMap::new();

    let report_context = build_local_execution_report_context(LocalExecutionReportContextParts {
        auth_context: &auth_context,
        request_id: "trace-1",
        candidate_id: "candidate-1",
        attempt_identity: ExecutionAttemptIdentity::new(0, 0),
        model: "gemini-3.1-flash-image-preview",
        provider_name: "Gemini",
        provider_id: "provider-1",
        endpoint_id: "endpoint-1",
        key_id: "key-1",
        key_name: None,
        model_id: None,
        global_model_id: None,
        global_model_name: None,
        provider_api_format: "gemini:generate_content",
        client_api_format: "gemini:generate_content",
        mapped_model: None,
        candidate_group_id: None,
        pool_key_lease: None,
        ranking: None,
        upstream_url: None,
        header_rules: None,
        body_rules: None,
        provider_request_method: None,
        provider_request_headers: Some(&provider_request_headers),
        original_headers: &original_headers,
        request_path: Some("/v1beta/models/gemini-3.1-flash-image-preview:streamGenerateContent"),
        request_query_string: Some("key=secret&alt=sse"),
        request_origin: None,
        original_request_body_json: Some(&json!({
            "contents": [{"role": "user", "parts": [{"text": "hi"}]}]
        })),
        original_request_body_base64: None,
        client_session_affinity: None,
        routing_policy: None,
        scheduler_affinity_epoch: None,
        sticky_key_attempts: None,
        client_requested_stream: false,
        upstream_is_stream: true,
        has_envelope: false,
        needs_conversion: false,
        extra_fields: Map::new(),
    });

    assert_eq!(report_context["client_requested_stream"], true);
    assert_eq!(report_context["request_query_string"], "alt=sse");
    assert_eq!(
        report_context["request_path_and_query"],
        "/v1beta/models/gemini-3.1-flash-image-preview:streamGenerateContent?alt=sse"
    );
}

#[test]
fn local_execution_report_context_records_forwarded_tls_fingerprint() {
    let auth_context = ExecutionRuntimeAuthContext {
        user_id: "user-1".to_string(),
        api_key_id: "api-key-1".to_string(),
        username: None,
        api_key_name: None,
        balance_remaining: None,
        access_allowed: true,
        api_key_is_standalone: false,
    };
    let mut original_headers = http::HeaderMap::new();
    original_headers.insert("x-aether-tls-ja3", "ja3-value".parse().unwrap());
    original_headers.insert("x-aether-tls-ja4", "ja4-value".parse().unwrap());
    original_headers.insert("x-aether-tls-protocol", "TLSv1.3".parse().unwrap());
    let provider_request_headers = BTreeMap::new();

    let report_context = build_local_execution_report_context(LocalExecutionReportContextParts {
        auth_context: &auth_context,
        request_id: "trace-1",
        candidate_id: "candidate-1",
        attempt_identity: ExecutionAttemptIdentity::new(0, 0),
        model: "gpt-5",
        provider_name: "OpenAI",
        provider_id: "provider-1",
        endpoint_id: "endpoint-1",
        key_id: "key-1",
        key_name: None,
        model_id: None,
        global_model_id: None,
        global_model_name: None,
        provider_api_format: "openai:chat",
        client_api_format: "openai:chat",
        mapped_model: None,
        candidate_group_id: None,
        pool_key_lease: None,
        ranking: None,
        upstream_url: None,
        header_rules: None,
        body_rules: None,
        provider_request_method: None,
        provider_request_headers: Some(&provider_request_headers),
        original_headers: &original_headers,
        request_path: None,
        request_query_string: None,
        request_origin: Some(RequestOrigin {
            client_ip: None,
            user_agent: None,
            forwarded_headers_trusted: true,
        }),
        original_request_body_json: Some(&json!({"model": "gpt-5"})),
        original_request_body_base64: None,
        client_session_affinity: None,
        routing_policy: None,
        scheduler_affinity_epoch: None,
        sticky_key_attempts: None,
        client_requested_stream: false,
        upstream_is_stream: false,
        has_envelope: false,
        needs_conversion: false,
        extra_fields: Map::new(),
    });

    assert_eq!(
        report_context["tls_fingerprint"]["incoming"],
        json!({
            "source": "forwarded_header",
            "ja3": "ja3-value",
            "ja4": "ja4-value",
            "protocol": "TLSv1.3"
        })
    );
}

#[test]
fn marks_chat_pii_redaction_only_when_content_was_replaced() {
    let (parts, _) = http::Request::new(()).into_parts();
    let mut extra_fields = Map::new();
    super::mark_chat_pii_redaction(&mut extra_fields, &parts, false);
    assert!(extra_fields.is_empty(), "未命中不得写入脱敏标记");

    let mut extra_fields = Map::new();
    super::mark_chat_pii_redaction(&mut extra_fields, &parts, true);
    assert_eq!(
        extra_fields.get(super::CHAT_PII_REDACTION_METADATA_KEY),
        Some(&Value::Bool(true))
    );

    // Responses WebSocket 在规划前完成脱敏，事实只能靠扩展带进 planner。
    let (mut ws_parts, _) = http::Request::new(()).into_parts();
    ws_parts
        .extensions
        .insert(crate::privacy::ChatPiiRedactionTurnMarker);
    let mut extra_fields = Map::new();
    super::mark_chat_pii_redaction(&mut extra_fields, &ws_parts, false);
    assert_eq!(
        extra_fields.get(super::CHAT_PII_REDACTION_METADATA_KEY),
        Some(&Value::Bool(true))
    );
}
