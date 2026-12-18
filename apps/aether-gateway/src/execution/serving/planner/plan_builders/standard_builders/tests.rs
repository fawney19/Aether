use aether_contracts::{ExecutionResponseBodyMode, EXECUTION_RESPONSE_BODY_MODE_HEADER};
use serde_json::json;

use super::{
    build_standard_stream_plan_from_decision, build_standard_sync_plan_from_decision,
    AiExecutionDecision,
};

fn decision_with_raw_body(upstream_is_stream: bool) -> AiExecutionDecision {
    serde_json::from_value(json!({
            "action": if upstream_is_stream { "stream" } else { "sync" },
            "request_id": "req-raw",
            "provider_id": "provider-raw",
            "endpoint_id": "endpoint-raw",
            "key_id": "key-raw",
            "upstream_url": "https://api.anthropic.test/v1/messages",
            "provider_api_format": "claude:messages",
            "client_api_format": "claude:messages",
            "provider_request_headers": {
                "content-type": "application/json",
                (EXECUTION_RESPONSE_BODY_MODE_HEADER): ExecutionResponseBodyMode::PreserveBytes.as_str()
            },
            "provider_request_body": {
                "model": "claude-sonnet-4",
                "messages": []
            },
            "provider_request_body_base64": "eyAibW9kZWwiOiAiY2xhdWRlLXNvbm5ldC00IiwgIm1lc3NhZ2VzIjogW10gfQ==",
            "content_type": "application/json",
            "upstream_is_stream": upstream_is_stream
        }))
        .expect("decision should deserialize")
}

fn request_parts() -> http::request::Parts {
    http::Request::builder()
        .uri("http://localhost/v1/messages")
        .body(())
        .expect("request should build")
        .into_parts()
        .0
}

#[test]
fn standard_sync_plan_prefers_exact_request_body_bytes() {
    let built = build_standard_sync_plan_from_decision(
        &request_parts(),
        &json!({}),
        decision_with_raw_body(false),
    )
    .expect("plan should build")
    .expect("plan should exist");

    assert!(built.plan.body.json_body.is_none());
    assert_eq!(
        built.plan.body.body_bytes_b64.as_deref(),
        Some("eyAibW9kZWwiOiAiY2xhdWRlLXNvbm5ldC00IiwgIm1lc3NhZ2VzIjogW10gfQ==")
    );
    assert_eq!(
        built
            .plan
            .headers
            .get(EXECUTION_RESPONSE_BODY_MODE_HEADER)
            .map(String::as_str),
        Some(ExecutionResponseBodyMode::PreserveBytes.as_str())
    );
}

#[test]
fn standard_stream_plan_prefers_exact_request_body_bytes() {
    let built = build_standard_stream_plan_from_decision(
        &request_parts(),
        &json!({}),
        decision_with_raw_body(true),
        false,
    )
    .expect("plan should build")
    .expect("plan should exist");

    assert!(built.plan.body.json_body.is_none());
    assert!(built.plan.body.body_bytes_b64.is_some());
}
