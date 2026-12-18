use super::{
    apply_runtime_miss_usage_routing, beautify_local_execution_client_error_message,
    insert_runtime_miss_candidate_usage_metadata, request_candidate_represents_provider_execution,
    runtime_miss_client_error_body, runtime_miss_original_headers_json,
    select_last_runtime_miss_executed_candidate, select_last_runtime_miss_routing_candidate,
    LocalExecutionRuntimeMissContext, RuntimeMissCandidateContext,
};
use crate::api::constants::EXECUTION_PATH_LOCAL_EXECUTION_RUNTIME_MISS;
use crate::state::LocalExecutionRuntimeMissDiagnostic;
use aether_data_contracts::repository::candidates::{
    RequestCandidateStatus, StoredRequestCandidate,
};
use aether_usage_runtime::UsageEventData;
use serde_json::{json, Map, Value};

#[test]
fn local_execution_client_error_message_is_client_friendly() {
    assert_eq!(
            beautify_local_execution_client_error_message(
                "没有可用提供商支持模型 gpt-5.4 的同步请求。请检查模型映射、端点启用状态和 API Key 权限（原因代码: candidate_list_empty）",
            ),
            "没有可用提供商支持模型 gpt-5.4 的同步请求"
        );
    assert_eq!(
            beautify_local_execution_client_error_message(
                "请求缺少 model 字段，无法选择上游提供商（openai/chat，原因代码: missing_requested_model）",
            ),
            "请求缺少 model 字段，无法选择上游提供商"
        );
    assert_eq!(
            beautify_local_execution_client_error_message(
                "找到 1 个支持模型 gpt-5.4 的候选提供商，但本次流式请求全部不可用：provider_quota_blocked 2 次（原因代码: all_candidates_skipped）",
            ),
            "没有可用提供商支持模型 gpt-5.4 的流式请求"
        );
}

#[test]
fn runtime_miss_usage_preserves_original_request_headers() {
    let expected = json!({
        "authorization": "Bearer original-client-token",
        "x-api-key": "short",
        "api-key": "original-api-key",
        "x-goog-api-key": "original-google-key",
        "cookie": "session=original-client",
        "proxy-authorization": "Basic original-proxy-token",
        "originator": "codex-cli",
        "session-id": "original-session",
        "x-codex-turn-metadata": "{\"turn_id\":\"original-turn\"}"
    });
    let mut headers = http::HeaderMap::new();
    for (name, value) in expected.as_object().unwrap() {
        headers.insert(
            http::HeaderName::from_bytes(name.as_bytes()).unwrap(),
            http::HeaderValue::from_str(value.as_str().unwrap()).unwrap(),
        );
    }

    assert_eq!(runtime_miss_original_headers_json(&headers), expected);
}

#[test]
fn runtime_miss_usage_body_matches_claude_client_envelope() {
    let claude = runtime_miss_client_error_body(Some("claude:messages"), "busy");
    assert_eq!(claude["type"], "error");
    assert_eq!(claude["error"]["type"], "overloaded_error");

    let openai = runtime_miss_client_error_body(Some("openai:chat"), "busy");
    assert_eq!(openai["error"]["type"], "http_error");
    assert!(openai.get("type").is_none());
}

#[test]
fn runtime_miss_routing_moves_to_typed_usage_fields_and_keeps_metadata_lightweight() {
    let mut data = UsageEventData::default();
    let mut request_metadata =
        Map::from_iter([("trace_id".to_string(), Value::String("trace-1".to_string()))]);

    apply_runtime_miss_usage_routing(
        &mut data,
        &mut request_metadata,
        EXECUTION_PATH_LOCAL_EXECUTION_RUNTIME_MISS,
        Some("cand-1"),
        Some(2),
        Some("primary"),
        Some(&LocalExecutionRuntimeMissDiagnostic {
            reason: "all_candidates_skipped".to_string(),
            route_family: Some("claude".to_string()),
            route_kind: Some("cli".to_string()),
            plan_kind: Some("claude_cli_sync".to_string()),
            ..LocalExecutionRuntimeMissDiagnostic::default()
        }),
        None,
        None,
    );

    assert_eq!(data.candidate_id.as_deref(), Some("cand-1"));
    assert_eq!(data.candidate_index, Some(2));
    assert_eq!(data.key_name.as_deref(), Some("primary"));
    assert_eq!(data.planner_kind.as_deref(), Some("claude_cli_sync"));
    assert_eq!(data.route_family.as_deref(), Some("claude"));
    assert_eq!(data.route_kind.as_deref(), Some("cli"));
    assert_eq!(
        data.execution_path.as_deref(),
        Some(EXECUTION_PATH_LOCAL_EXECUTION_RUNTIME_MISS)
    );
    assert_eq!(
        data.local_execution_runtime_miss_reason.as_deref(),
        Some("all_candidates_skipped")
    );
    assert_eq!(
        Value::Object(request_metadata),
        json!({
            "trace_id": "trace-1"
        })
    );
}

#[test]
fn runtime_miss_executed_candidate_selection_ignores_skipped_only_histories() {
    let mut skipped_candidate = StoredRequestCandidate::new(
        "cand-skipped".to_string(),
        "req-1".to_string(),
        Some("user-1".to_string()),
        Some("api-key-1".to_string()),
        Some("alice".to_string()),
        Some("default".to_string()),
        0,
        0,
        Some("provider-1".to_string()),
        Some("endpoint-1".to_string()),
        Some("provider-key-1".to_string()),
        RequestCandidateStatus::Skipped,
        Some("api_key_concurrency_limit_reached".to_string()),
        false,
        None,
        None,
        None,
        None,
        None,
        None,
        None,
        100,
        None,
        None,
    )
    .expect("candidate should build");
    skipped_candidate.skip_reason = Some("provider_request_body_build_failed".to_string());
    skipped_candidate.extra_data = Some(json!({
        "failure_diagnostic": {
            "kind": "request_body_build",
            "path": "$.reasoning.summary",
            "message": "invalid reasoning summary",
            "safe_to_show": true
        }
    }));

    let mut request_metadata = Map::new();
    insert_runtime_miss_candidate_usage_metadata(&mut request_metadata, &skipped_candidate);
    assert_eq!(
        request_metadata["routing_candidate_skip_reason"],
        "provider_request_body_build_failed"
    );
    assert!(request_metadata.get("routing_failure_diagnostic").is_none());
    assert!(!Value::Object(request_metadata.clone())
        .to_string()
        .contains("invalid reasoning summary"));

    assert!(!request_candidate_represents_provider_execution(
        &skipped_candidate
    ));

    let contexts = vec![RuntimeMissCandidateContext {
        candidate: skipped_candidate,
        provider_name: Some("openai".to_string()),
        key_name: Some("prod".to_string()),
        client_api_format: Some("openai:responses".to_string()),
        provider_api_format: Some("openai:responses".to_string()),
        global_model_name: Some("gpt-5".to_string()),
        selected_provider_model_name: Some("gpt-5-upstream".to_string()),
        endpoint_url: Some("https://api.openai.example/v1/responses".to_string()),
    }];

    assert!(select_last_runtime_miss_executed_candidate(&contexts).is_none());
    assert_eq!(
        select_last_runtime_miss_routing_candidate(&contexts)
            .map(|candidate| candidate.candidate.id.as_str()),
        Some("cand-skipped")
    );
}

#[test]
fn runtime_miss_context_uses_fixed_request_body_build_failure_detail() {
    let skipped_candidate = StoredRequestCandidate::new(
            "cand-skipped".to_string(),
            "req-1".to_string(),
            Some("user-1".to_string()),
            Some("api-key-1".to_string()),
            Some("alice".to_string()),
            Some("default".to_string()),
            0,
            0,
            Some("provider-1".to_string()),
            Some("endpoint-1".to_string()),
            Some("provider-key-1".to_string()),
            RequestCandidateStatus::Skipped,
            Some("provider_request_body_build_failed".to_string()),
            false,
            None,
            None,
            None,
            None,
            None,
            Some(json!({
                "failure_diagnostic": {
                    "kind": "request_conversion",
                    "path": "$.n",
                    "message": "openai:chat 字段 n 不能无损转换到 openai:responses：OpenAI Responses request has no canonical equivalent for this Chat field",
                    "safe_to_show": true
                },
                "request_conversion_error": {
                    "path": "$.n",
                    "message": "compat"
                }
            })),
            None,
            100,
            None,
            None,
        )
        .expect("candidate should build");

    let context = LocalExecutionRuntimeMissContext {
        candidate_contexts: vec![RuntimeMissCandidateContext {
            candidate: skipped_candidate,
            provider_name: Some("openai".to_string()),
            key_name: Some("prod".to_string()),
            client_api_format: Some("openai:chat".to_string()),
            provider_api_format: Some("openai:responses".to_string()),
            global_model_name: Some("gpt-5".to_string()),
            selected_provider_model_name: Some("gpt-5-upstream".to_string()),
            endpoint_url: Some("https://api.openai.example/v1/responses".to_string()),
        }],
        ..LocalExecutionRuntimeMissContext::default()
    };

    let detail = context
        .all_provider_request_body_build_failures_detail()
        .expect("detail should identify the fixed failure category");

    assert!(!detail.contains("字段 n"));
    assert!(!detail.contains("字段路径"));
    assert!(!detail.contains("OpenAI Responses"));
    assert!(detail.contains("provider_request_body_build_failed"));
}
