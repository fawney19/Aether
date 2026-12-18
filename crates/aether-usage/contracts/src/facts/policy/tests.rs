use serde_json::json;

use super::{
    sanitize_usage_capture_controls_for_persistence, sanitize_usage_error_category,
    sanitize_usage_for_persistence, usage_error_category_for_status_code,
    usage_lifecycle_update_allowed,
};
use crate::facts::{UpsertUsageRecord, UsageBodyCaptureState};

fn usage_with_http_capture() -> UpsertUsageRecord {
    UpsertUsageRecord {
        capture_retention: Default::default(),
        request_id: "req-sensitive-capture".to_string(),
        user_id: Some("user-1".to_string()),
        api_key_id: Some("key-1".to_string()),
        username: Some("alice".to_string()),
        api_key_name: Some("primary".to_string()),
        provider_name: "OpenAI".to_string(),
        model: "gpt-5".to_string(),
        target_model: None,
        provider_id: Some("provider-1".to_string()),
        provider_endpoint_id: None,
        provider_api_key_id: None,
        request_type: Some("chat".to_string()),
        api_format: Some("openai:chat".to_string()),
        api_family: Some("openai".to_string()),
        endpoint_kind: Some("chat".to_string()),
        endpoint_api_format: Some("openai:chat".to_string()),
        provider_api_family: Some("openai".to_string()),
        provider_endpoint_kind: Some("chat".to_string()),
        has_format_conversion: Some(false),
        is_stream: Some(false),
        input_tokens: Some(1),
        output_tokens: Some(2),
        total_tokens: Some(3),
        cache_creation_input_tokens: None,
        cache_creation_ephemeral_5m_input_tokens: None,
        cache_creation_ephemeral_1h_input_tokens: None,
        cache_read_input_tokens: None,
        cache_creation_cost_usd: None,
        cache_read_cost_usd: None,
        output_price_per_1m: None,
        total_cost_usd: Some(0.01),
        actual_total_cost_usd: Some(0.01),
        status_code: Some(200),
        error_message: Some("Bearer secret".to_string()),
        error_category: Some("provider_error".to_string()),
        response_time_ms: Some(10),
        first_byte_time_ms: Some(5),
        status: "completed".to_string(),
        billing_status: "settled".to_string(),
        request_headers: Some(json!({"authorization": "Bearer secret"})),
        request_body: Some(json!({"prompt": "private"})),
        request_body_ref: Some("usage://request/body".to_string()),
        request_body_state: Some(UsageBodyCaptureState::Reference),
        provider_request_headers: Some(json!({"x-api-key": "secret"})),
        provider_request_body: Some(json!({"prompt": "private"})),
        provider_request_body_ref: Some("usage://provider/body".to_string()),
        provider_request_body_state: Some(UsageBodyCaptureState::Inline),
        response_headers: Some(json!({"set-cookie": "secret"})),
        response_body: Some(json!({"output": "private"})),
        response_body_ref: Some("usage://response/body".to_string()),
        response_body_state: Some(UsageBodyCaptureState::Truncated),
        client_response_headers: Some(json!({"x-private": "secret"})),
        client_response_body: Some(json!({"output": "private"})),
        client_response_body_ref: Some("usage://client/body".to_string()),
        client_response_body_state: Some(UsageBodyCaptureState::Disabled),
        candidate_id: Some("candidate-1".to_string()),
        candidate_index: Some(0),
        key_name: None,
        planner_kind: None,
        route_family: None,
        route_kind: None,
        execution_path: None,
        local_execution_runtime_miss_reason: None,
        request_metadata: Some(json!({"client_ip": "203.0.113.8"})),
        finalized_at_unix_secs: Some(2),
        created_at_unix_ms: Some(1_000),
        updated_at_unix_secs: 2,
    }
}

#[test]
fn usage_error_categories_are_bounded_to_controlled_values() {
    assert_eq!(
        sanitize_usage_error_category(Some(" Server_Error ".to_string())).as_deref(),
        Some("server_error")
    );
    assert_eq!(
        sanitize_usage_error_category(Some("Authorization: Bearer secret".to_string())).as_deref(),
        Some("other_error")
    );
    assert_eq!(sanitize_usage_error_category(Some("  ".to_string())), None);
}

#[test]
fn status_codes_map_to_bounded_error_categories() {
    assert_eq!(usage_error_category_for_status_code(599), "server_error");
    assert_eq!(usage_error_category_for_status_code(400), "client_error");
    assert_eq!(usage_error_category_for_status_code(302), "redirect");
    assert_eq!(
        usage_error_category_for_status_code(200),
        "non_success_status"
    );
}

#[test]
fn persistence_derives_missing_failed_category_from_status_code() {
    let mut usage = usage_with_http_capture();
    usage.status = "failed".to_string();
    usage.status_code = Some(429);
    usage.error_category = None;

    let usage = sanitize_usage_for_persistence(usage);
    assert_eq!(usage.error_category.as_deref(), Some("client_error"));
}

#[test]
fn persistence_boundary_drops_all_http_capture_material() {
    let usage = sanitize_usage_for_persistence(usage_with_http_capture());

    assert!(usage.username.is_none());
    assert!(usage.api_key_name.is_none());
    assert!(usage.error_message.is_none());
    assert!(usage.request_headers.is_none());
    assert!(usage.request_body.is_none());
    assert!(usage.request_body_ref.is_none());
    assert!(usage.request_body_state.is_none());
    assert!(usage.provider_request_headers.is_none());
    assert!(usage.provider_request_body.is_none());
    assert!(usage.provider_request_body_ref.is_none());
    assert!(usage.provider_request_body_state.is_none());
    assert!(usage.response_headers.is_none());
    assert!(usage.response_body.is_none());
    assert!(usage.response_body_ref.is_none());
    assert!(usage.response_body_state.is_none());
    assert!(usage.client_response_headers.is_none());
    assert!(usage.client_response_body.is_none());
    assert!(usage.client_response_body_ref.is_none());
    assert!(usage.client_response_body_state.is_none());
    assert_eq!(usage.error_category.as_deref(), Some("provider_error"));
    assert_eq!(usage.candidate_id.as_deref(), Some("candidate-1"));
    assert_eq!(
        usage.request_metadata,
        Some(json!({"client_ip": "203.0.113.8"}))
    );
}

#[test]
fn header_capture_preserves_original_values() {
    let headers = json!({
        "Authorization": "Bearer original-token",
        "originator": "codex-cli",
        "user-agent": "codex-tui/test",
        "session-id": "session-original",
        "thread-id": "thread-original",
        "x-client-request-id": "client-request-original",
        "x-codex-beta-features": "feature-original",
        "x-codex-parent-thread-id": "parent-thread-original",
        "x-codex-turn-metadata": "{\"turn_id\":\"turn-original\"}",
        "x-codex-turn-state": "turn-state-original",
        "x-codex-window-id": "window-original",
        "x-openai-internal-codex-responses-lite": "true",
        "x-openai-subagent": "reviewer",
        "set-cookie": ["session=original", "preference=original"],
        "x-custom-header": "original-value",
        "x-null": null
    });
    assert_eq!(
        super::sanitize_usage_headers_for_persistence(Some(headers.clone())),
        Some(headers)
    );
    for invalid in [json!(null), json!("headers"), json!(["headers"])] {
        assert!(super::sanitize_usage_headers_for_persistence(Some(invalid)).is_none());
    }
}

#[test]
fn auxiliary_capture_projection_preserves_captures_and_honors_disabled_states() {
    let mut input = usage_with_http_capture();
    input.request_body_state = Some(UsageBodyCaptureState::None);
    input.response_body_state = Some(UsageBodyCaptureState::Disabled);

    let usage = sanitize_usage_capture_controls_for_persistence(input);

    assert_eq!(
        usage.request_headers,
        Some(json!({"authorization": "Bearer secret"}))
    );
    assert!(usage.request_body.is_none());
    assert!(usage.request_body_ref.is_none());
    assert_eq!(usage.request_body_state, Some(UsageBodyCaptureState::None));
    assert_eq!(
        usage.provider_request_body,
        Some(json!({"prompt": "private"}))
    );
    assert_eq!(
        usage.provider_request_body_state,
        Some(UsageBodyCaptureState::Inline)
    );
    assert!(usage.response_body.is_none());
    assert!(usage.response_body_ref.is_none());
    assert_eq!(
        usage.response_body_state,
        Some(UsageBodyCaptureState::Disabled)
    );
    assert!(usage.client_response_body.is_none());
    assert_eq!(
        usage.client_response_body_state,
        Some(UsageBodyCaptureState::Disabled)
    );
}

#[test]
fn auxiliary_capture_projection_preserves_all_body_directions_and_scopes_references() {
    let mut input = usage_with_http_capture();
    input.request_headers =
        Some(json!({"Content-Type": "application/json", "Authorization": "Bearer secret"}));
    input.request_body_state = Some(UsageBodyCaptureState::Inline);
    input.client_response_body_state = Some(UsageBodyCaptureState::Inline);
    input.request_body_ref = Some(super::super::usage_body_ref(
        &input.request_id,
        super::super::UsageBodyField::RequestBody,
    ));
    input.provider_request_body_ref = input.request_body_ref.clone();
    input.response_body_ref = Some(super::super::usage_body_ref(
        "another-request",
        super::super::UsageBodyField::ResponseBody,
    ));
    let captured = sanitize_usage_capture_controls_for_persistence(input.clone());
    assert_eq!(captured.request_body, input.request_body);
    assert_eq!(captured.provider_request_body, input.provider_request_body);
    assert_eq!(captured.response_body, input.response_body);
    assert_eq!(captured.client_response_body, input.client_response_body);
    assert_eq!(captured.request_body_ref, input.request_body_ref);
    assert!(captured.provider_request_body_ref.is_none());
    assert!(captured.response_body_ref.is_none());
    assert!(captured.client_response_body_ref.is_none());
    assert_eq!(
        captured.request_headers,
        Some(json!({"Content-Type": "application/json", "Authorization": "Bearer secret"}))
    );
    assert_eq!(
        captured.provider_request_headers,
        Some(json!({"x-api-key": "secret"}))
    );
    assert_eq!(
        captured.response_headers,
        Some(json!({"set-cookie": "secret"}))
    );
    assert_eq!(
        captured.client_response_headers,
        input.client_response_headers
    );
    assert!(captured.error_message.is_none());
}

#[test]
fn auxiliary_projection_promotes_only_bounded_routing_metadata() {
    let mut input = usage_with_http_capture();
    input.candidate_id = None;
    input.candidate_index = None;
    input.key_name = None;
    input.planner_kind = None;
    input.route_family = None;
    input.route_kind = None;
    input.execution_path = None;
    input.local_execution_runtime_miss_reason = None;
    input.request_metadata = Some(json!({
        "trace_id": "trace",
        "candidate_id": "candidate-from-metadata",
        "candidate_index": 7,
        "key_name": "primary key",
        "planner_kind": "fallback",
        "route_family": "chat",
        "route_kind": "remote",
        "execution_path": "execution_runtime_stream",
        "local_execution_runtime_miss_reason": "runtime_busy",
        "authorization": "Bearer should-not-persist",
    }));

    let usage = sanitize_usage_capture_controls_for_persistence(input);

    assert_eq!(
        usage.candidate_id.as_deref(),
        Some("candidate-from-metadata")
    );
    assert_eq!(usage.candidate_index, Some(7));
    assert_eq!(usage.key_name.as_deref(), Some("primary key"));
    assert_eq!(usage.planner_kind.as_deref(), Some("fallback"));
    assert_eq!(usage.route_family.as_deref(), Some("chat"));
    assert_eq!(usage.route_kind.as_deref(), Some("remote"));
    assert_eq!(
        usage.execution_path.as_deref(),
        Some("execution_runtime_stream")
    );
    assert_eq!(
        usage.local_execution_runtime_miss_reason.as_deref(),
        Some("runtime_busy")
    );
    assert_eq!(usage.request_metadata, Some(json!({"trace_id": "trace"})));
}

#[test]
fn routing_projection_rejects_unbounded_or_control_character_values() {
    let mut input = usage_with_http_capture();
    input.candidate_id = Some("candidate\nforged".to_string());
    input.candidate_index = Some(u64::MAX);
    input.key_name = Some("key\0name".to_string());
    input.planner_kind = Some("p".repeat(65));
    input.route_family = Some("route\tname".to_string());
    input.route_kind = Some("route-kind".to_string());
    input.execution_path = Some("execution-path".to_string());
    input.local_execution_runtime_miss_reason = Some("m".repeat(121));

    let usage = sanitize_usage_for_persistence(input);

    assert!(usage.candidate_id.is_none());
    assert!(usage.candidate_index.is_none());
    assert!(usage.key_name.is_none());
    assert!(usage.planner_kind.is_none());
    assert!(usage.route_family.is_none());
    assert_eq!(usage.route_kind.as_deref(), Some("route-kind"));
    assert_eq!(usage.execution_path.as_deref(), Some("execution-path"));
    assert!(usage.local_execution_runtime_miss_reason.is_none());
}

#[test]
fn invalid_typed_routing_values_do_not_fall_back_to_metadata() {
    let mut input = usage_with_http_capture();
    input.candidate_id = Some("candidate\nforged".to_string());
    input.candidate_index = Some(u64::MAX);
    input.key_name = Some("key\0name".to_string());
    input.planner_kind = Some("p".repeat(65));
    input.route_family = Some("route\tname".to_string());
    input.route_kind = Some("route\nkind".to_string());
    input.execution_path = Some("execution\npath".to_string());
    input.local_execution_runtime_miss_reason = Some("m".repeat(121));
    input.request_metadata = Some(json!({
        "candidate_id": "metadata-candidate",
        "candidate_index": 7,
        "key_name": "metadata key",
        "planner_kind": "metadata-planner",
        "route_family": "metadata-family",
        "route_kind": "metadata-kind",
        "execution_path": "metadata-path",
        "local_execution_runtime_miss_reason": "metadata-reason",
    }));

    let usage = sanitize_usage_capture_controls_for_persistence(input);

    assert!(usage.candidate_id.is_none());
    assert!(usage.candidate_index.is_none());
    assert!(usage.key_name.is_none());
    assert!(usage.planner_kind.is_none());
    assert!(usage.route_family.is_none());
    assert!(usage.route_kind.is_none());
    assert!(usage.execution_path.is_none());
    assert!(usage.local_execution_runtime_miss_reason.is_none());
}

#[test]
fn lifecycle_order_rejects_stale_and_equal_conflicting_terminal_events() {
    assert!(!usage_lifecycle_update_allowed(
        "completed",
        "pending",
        20,
        Some(20),
        "failed",
        "void",
        19,
        Some(19),
    ));
    assert!(!usage_lifecycle_update_allowed(
        "completed",
        "pending",
        20,
        Some(20),
        "failed",
        "void",
        20,
        Some(20),
    ));
    assert!(!usage_lifecycle_update_allowed(
        "completed",
        "pending",
        20,
        Some(20),
        "completed",
        "settled",
        20,
        Some(20),
    ));
    assert!(usage_lifecycle_update_allowed(
        "completed",
        "pending",
        20,
        Some(20),
        "failed",
        "void",
        21,
        Some(21),
    ));
}

#[test]
fn lifecycle_order_allows_same_second_progress_and_fresh_void_recovery() {
    assert!(usage_lifecycle_update_allowed(
        "pending",
        "pending",
        20,
        None,
        "streaming",
        "pending",
        20,
        None,
    ));
    assert!(usage_lifecycle_update_allowed(
        "streaming",
        "pending",
        20,
        None,
        "completed",
        "pending",
        20,
        Some(20),
    ));
    assert!(usage_lifecycle_update_allowed(
        "failed",
        "void",
        20,
        Some(20),
        "completed",
        "pending",
        20,
        Some(20),
    ));
    assert!(!usage_lifecycle_update_allowed(
        "failed",
        "void",
        20,
        Some(21),
        "completed",
        "pending",
        20,
        Some(20),
    ));
}

use super::{api_key_usage_contribution, provider_api_key_usage_contribution};
use crate::facts::StoredRequestUsageAudit;

fn authoritative_unpriced_usage() -> StoredRequestUsageAudit {
    let mut usage = StoredRequestUsageAudit::new(
        "usage-realtime".to_string(),
        "request-realtime".to_string(),
        None,
        Some("downstream-key".to_string()),
        None,
        None,
        "OpenAI".to_string(),
        "gpt-realtime".to_string(),
        None,
        Some("provider-realtime".to_string()),
        Some("endpoint-realtime".to_string()),
        Some("provider-key-realtime".to_string()),
        Some("realtime".to_string()),
        Some("openai:realtime".to_string()),
        Some("openai".to_string()),
        Some("realtime".to_string()),
        Some("openai:realtime".to_string()),
        Some("openai".to_string()),
        Some("realtime".to_string()),
        false,
        true,
        120,
        40,
        160,
        9.75,
        11.25,
        Some(200),
        None,
        None,
        Some(250),
        Some(30),
        "completed".to_string(),
        "void".to_string(),
        100,
        101,
        Some(102),
    )
    .expect("usage should build");
    usage.request_metadata = Some(json!({
        "usage_available": true,
        "usage_pricing_available": false,
        "realtime_session": {
            "input_audio_tokens": 20,
            "output_audio_tokens": 10,
        }
    }));
    usage
}

#[test]
fn authoritative_unpriced_usage_contributes_tokens_but_never_cost() {
    let usage = authoritative_unpriced_usage();

    let provider = provider_api_key_usage_contribution(&usage)
        .expect("provider key contribution should exist");
    assert_eq!(provider.request_count, 1);
    assert_eq!(provider.success_count, 1);
    assert_eq!(provider.total_tokens, 160);
    assert_eq!(provider.total_cost_usd, 0.0);

    let downstream = api_key_usage_contribution(&usage).expect("API key contribution should exist");
    assert_eq!(downstream.total_requests, 1);
    assert_eq!(downstream.total_tokens, 160);
    assert_eq!(downstream.total_cost_usd, 0.0);
}
