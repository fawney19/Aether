use std::collections::BTreeMap;

use aether_contracts::{ExecutionPlan, RequestBody};
use serde_json::json;

use super::{
    build_mcp_headers_from_plan, build_web_search_sse_body, detect_kiro_web_search_request,
    execution_result_body_json, generate_search_summary, kiro_mcp_failure_body,
    kiro_mcp_url_build_error, parse_mcp_search_results, strip_search_query_prefix,
    KiroPromptCacheUsage, WebSearchResult, WebSearchResults,
};

fn sample_plan(body: serde_json::Value) -> ExecutionPlan {
    ExecutionPlan {
        target: Default::default(),
        request_id: "req-1".to_string(),
        candidate_id: Some("cand-1".to_string()),
        provider_name: Some("Kiro".to_string()),
        provider_id: "provider-1".to_string(),
        endpoint_id: "endpoint-1".to_string(),
        key_id: "key-1".to_string(),
        method: "POST".to_string(),
        url: "https://q.us-east-1.amazonaws.com/generateAssistantResponse?beta=true".to_string(),
        headers: BTreeMap::from([
            ("authorization".to_string(), "Bearer token".to_string()),
            (
                "accept".to_string(),
                "application/vnd.amazon.eventstream".to_string(),
            ),
            ("x-amzn-kiro-agent-mode".to_string(), "vibe".to_string()),
        ]),
        content_type: Some("application/json".to_string()),
        content_encoding: None,
        body: RequestBody::from_json(body),
        stream: true,
        client_api_format: "claude:messages".to_string(),
        provider_api_format: "claude:messages".to_string(),
        model_name: Some("claude-sonnet-4.6".to_string()),
        proxy: None,
        transport_profile: None,
        timeouts: None,
    }
}

#[test]
fn strips_web_search_query_prefix() {
    assert_eq!(
        strip_search_query_prefix("Perform a web search for the query: Shanghai weather")
            .as_deref(),
        Some("Shanghai weather")
    );
    assert_eq!(
        strip_search_query_prefix("Shanghai weather").as_deref(),
        Some("Shanghai weather")
    );
}

#[test]
fn detects_builtin_web_search_from_original_report_context() {
    let plan = sample_plan(json!({"conversationState": {}}));
    let report_context = json!({
        "envelope_name": "kiro:generateAssistantResponse",
        "client_api_format": "claude:messages",
        "original_request_body": {
            "model": "claude-haiku-4-5-20251001",
            "messages": [
                {
                    "role": "user",
                    "content": [{
                        "type": "text",
                        "text": "Perform a web search for the query: Old query"
                    }]
                },
                {
                    "role": "assistant",
                    "content": "Earlier answer"
                },
                {
                    "role": "user",
                    "content": [{
                        "type": "text",
                        "text": "Perform a web search for the query: Shanghai weather today"
                    }]
                }
            ],
            "tools": [{
                "type": "web_search_20250305",
                "name": "web_search",
                "max_uses": 8
            }]
        }
    });

    let detected = detect_kiro_web_search_request(&plan, Some(&report_context))
        .expect("web_search should be detected");
    assert_eq!(detected.query, "Shanghai weather today");
    assert_eq!(detected.model, "claude-haiku-4-5-20251001");
}

#[test]
fn detects_builtin_web_search_from_kiro_envelope_fallback() {
    let plan = sample_plan(json!({
        "conversationState": {
            "currentMessage": {
                "userInputMessage": {
                    "content": "Perform a web search for the query: Rust 2026",
                    "modelId": "claude-sonnet-4.6",
                    "userInputMessageContext": {
                        "tools": [{
                            "toolSpecification": {
                                "name": "web_search",
                                "description": "",
                                "inputSchema": {"json": {"type": "object", "properties": {}}}
                            }
                        }]
                    }
                }
            }
        }
    }));
    let report_context = json!({
        "envelope_name": "kiro:generateAssistantResponse",
        "client_api_format": "claude:messages"
    });

    let detected = detect_kiro_web_search_request(&plan, Some(&report_context))
        .expect("web_search should be detected");
    assert_eq!(detected.query, "Rust 2026");
    assert_eq!(detected.model, "claude-sonnet-4.6");
}

#[test]
fn builds_mcp_headers_for_profile_and_external_idp_modes() {
    let headers = BTreeMap::from([
        ("authorization".to_string(), "Bearer token".to_string()),
        (
            "accept".to_string(),
            "application/vnd.amazon.eventstream".to_string(),
        ),
        ("host".to_string(), "q.us-east-1.amazonaws.com".to_string()),
        ("x-amzn-kiro-agent-mode".to_string(), "vibe".to_string()),
    ]);
    let social = build_mcp_headers_from_plan(&headers, Some("arn:profile"));
    assert_eq!(
        social.headers.get("accept").map(String::as_str),
        Some("application/json")
    );
    assert_eq!(
        social
            .headers
            .get(aether_provider_transport::kiro::KIRO_PROFILE_ARN_HEADER)
            .map(String::as_str),
        Some("arn:profile")
    );
    assert!(!social.headers.contains_key("x-amzn-kiro-agent-mode"));
    assert!(social.profile_arn_present);

    let idc = build_mcp_headers_from_plan(&headers, None);
    assert_eq!(
        idc.headers
            .get(aether_provider_transport::kiro::KIRO_TOKEN_TYPE_HEADER),
        None
    );
    assert!(!idc.profile_arn_present);
}

#[test]
fn mcp_plan_header_fallback_does_not_invent_external_idp_token_type() {
    let headers = BTreeMap::from([("authorization".to_string(), "Bearer token".to_string())]);

    let context = build_mcp_headers_from_plan(&headers, None);

    assert_eq!(
        context
            .headers
            .get(aether_provider_transport::kiro::KIRO_TOKEN_TYPE_HEADER),
        None
    );
}

#[test]
fn mcp_plan_header_fallback_preserves_api_key_token_type() {
    let headers = BTreeMap::from([
        ("authorization".to_string(), "Bearer token".to_string()),
        ("tokentype".to_string(), "API_KEY".to_string()),
    ]);

    let context = build_mcp_headers_from_plan(&headers, None);

    assert_eq!(
        context.headers.get("tokentype").map(String::as_str),
        Some("API_KEY")
    );
}

#[test]
fn kiro_mcp_url_build_error_omits_resolved_url() {
    let sensitive_url = "https://token:secret-kiro-url@internal.example.invalid/path";
    let message = kiro_mcp_url_build_error().to_string();

    assert_eq!(
        message,
        "failed to execute upstream request: failed to build Kiro MCP URL"
    );
    assert!(!message.contains(sensitive_url));
}

#[test]
fn kiro_mcp_errors_and_search_warnings_do_not_copy_upstream_secrets() {
    let secret = "authorization=Bearer upstream-secret";
    let failure = kiro_mcp_failure_body(502).to_string();
    let summary = generate_search_summary(
        "test",
        Some(&WebSearchResults {
            results: vec![WebSearchResult {
                title: "Safe result".to_string(),
                url: "https://example.test/result".to_string(),
                snippet: None,
                published_date: None,
            }],
            total_results: Some(1),
            query: None,
            error: Some(secret.to_string()),
        }),
    );

    assert!(failure.contains("Kiro web search request failed"));
    assert!(summary.contains("provider reported an incomplete result"));
    assert!(!failure.contains("upstream-secret"));
    assert!(!summary.contains("upstream-secret"));
}

#[test]
fn parses_mcp_search_result_text_payload() {
    let result = aether_contracts::ExecutionResult {
        request_id: "req-1".to_string(),
        candidate_id: None,
        status_code: 200,
        headers: BTreeMap::new(),
        response_observation: None,
        body: Some(aether_contracts::ResponseBody {
            json_body: Some(json!({
                "jsonrpc": "2.0",
                "id": "web_search_tooluse_1",
                "result": {
                    "isError": false,
                    "content": [{
                        "type": "text",
                        "text": "{\"results\":[{\"title\":\"Example\",\"url\":\"https://example.com\",\"snippet\":\"Snippet\"}],\"totalResults\":1}"
                    }]
                }
            })),
            body_bytes_b64: None,
        }),
        telemetry: None,
        error: None,
    };

    let parsed = parse_mcp_search_results(&result).expect("results should parse");
    assert_eq!(parsed.results.len(), 1);
    assert_eq!(parsed.results[0].title, "Example");
}

#[test]
fn kiro_mcp_result_rejects_oversized_base64_before_decode() {
    let encoded_limit = crate::execution::runtime::transport::maximum_base64_len_for_decoded_limit(
        super::MAX_KIRO_MCP_JSON_BYTES,
    );
    let result = aether_contracts::ExecutionResult {
        request_id: "req-oversized".to_string(),
        candidate_id: None,
        status_code: 200,
        headers: BTreeMap::new(),
        response_observation: None,
        body: Some(aether_contracts::ResponseBody {
            json_body: None,
            body_bytes_b64: Some("A".repeat(encoded_limit + 1)),
        }),
        telemetry: None,
        error: None,
    };

    assert!(execution_result_body_json(&result).is_none());
}

#[test]
fn builds_anthropic_web_search_sse() {
    let sse = build_web_search_sse_body(
        "claude-sonnet-4.6",
        "Shanghai weather",
        "srvtoolu_123",
        None,
        12,
        KiroPromptCacheUsage::default(),
    )
    .expect("sse should encode");
    let text = String::from_utf8(sse).expect("sse should be utf8");
    assert!(text.contains("\"type\":\"server_tool_use\""));
    assert!(text.contains("\"type\":\"web_search_tool_result\""));
    assert!(text.contains("\"web_search_requests\":1"));
}

#[test]
fn web_search_sse_includes_cache_usage_in_start_and_delta() {
    let sse = build_web_search_sse_body(
        "claude-sonnet-4.6",
        "Shanghai weather",
        "srvtoolu_123",
        None,
        30,
        KiroPromptCacheUsage {
            cache_creation_input_tokens: 7,
            cache_read_input_tokens: 9,
        },
    )
    .expect("sse should encode");
    let text = String::from_utf8(sse).expect("sse should be utf8");

    assert_eq!(text.matches("\"cache_creation_input_tokens\":7").count(), 2);
    assert_eq!(text.matches("\"cache_read_input_tokens\":9").count(), 2);
    assert_eq!(text.matches("\"input_tokens\":14").count(), 2);
}
