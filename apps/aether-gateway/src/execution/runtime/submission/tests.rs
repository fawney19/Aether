#[test]
fn success_http_status_does_not_misclassify_explicit_server_errors_as_bad_requests() {
    for error_type in ["server_error", "internal_error", "api_error"] {
        let body = serde_json::json!({ "error": { "type": error_type, "message": "failed" } });
        assert_eq!(super::resolve_local_sync_error_status_code(200, &body), 500);
    }
}
use axum::body::to_bytes;
use serde_json::json;

use super::{maybe_build_local_core_error_response, submit_local_core_error_or_sync_finalize};
use crate::api::control::GatewayControlDecision;
use crate::usage::GatewaySyncReportRequest;
use crate::AppState;

fn test_decision() -> GatewayControlDecision {
    GatewayControlDecision::synthetic(
        "/v1/chat/completions",
        Some("ai_public".to_string()),
        Some("openai".to_string()),
        Some("chat".to_string()),
        Some("openai:chat".to_string()),
    )
    .with_execution_runtime_candidate(true)
}

fn core_finalize_payload(
    report_kind: &str,
    client_api_format: &str,
    provider_api_format: &str,
    status_code: u16,
    body_json: serde_json::Value,
) -> GatewaySyncReportRequest {
    GatewaySyncReportRequest {
        trace_id: "trace-core-error-status-123".to_string(),
        report_kind: report_kind.to_string(),
        report_context: Some(json!({
            "client_api_format": client_api_format,
            "provider_api_format": provider_api_format,
        })),
        status_code,
        headers: Default::default(),
        body_json: Some(body_json),
        client_body_json: None,
        body_base64: None,
        telemetry: None,
    }
}

#[tokio::test]
async fn maybe_build_local_core_error_response_infers_status_from_semantic_error_type() {
    let payload = core_finalize_payload(
        "openai_chat_sync_finalize",
        "openai:chat",
        "claude:messages",
        200,
        json!({
            "type": "error",
            "error": {
                "type": "rate_limit_error",
                "message": "slow down"
            }
        }),
    );

    let response =
        maybe_build_local_core_error_response("trace-sync-status-type", &test_decision(), &payload)
            .expect("response build should not error")
            .expect("response should exist");

    assert_eq!(response.status(), http::StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(
        serde_json::from_slice::<serde_json::Value>(
            &to_bytes(response.into_body(), usize::MAX)
                .await
                .expect("body should read"),
        )
        .expect("body should decode"),
        json!({
            "error": {
                "message": "slow down",
                "type": "rate_limit_error"
            }
        })
    );
}

#[tokio::test]
async fn maybe_build_local_core_error_response_infers_status_from_gemini_status_text() {
    let payload = core_finalize_payload(
        "gemini_chat_sync_finalize",
        "gemini:generate_content",
        "gemini:generate_content",
        200,
        json!({
            "error": {
                "message": "quota reached",
                "status": "RESOURCE_EXHAUSTED"
            }
        }),
    );

    let response = maybe_build_local_core_error_response(
        "trace-sync-status-gemini",
        &test_decision(),
        &payload,
    )
    .expect("response build should not error")
    .expect("response should exist");

    assert_eq!(response.status(), http::StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(
        serde_json::from_slice::<serde_json::Value>(
            &to_bytes(response.into_body(), usize::MAX)
                .await
                .expect("body should read"),
        )
        .expect("body should decode"),
        json!({
            "error": {
                "message": "quota reached",
                "status": "RESOURCE_EXHAUSTED"
            }
        })
    );
}

#[tokio::test]
async fn local_core_error_maps_request_too_large_without_changing_openai_shape() {
    let claude_payload = core_finalize_payload(
        "claude_chat_sync_finalize",
        "claude:messages",
        "openai:chat",
        413,
        json!({
            "error": {
                "type": "invalid_request_error",
                "message": "request body is too large"
            }
        }),
    );
    let claude_response = maybe_build_local_core_error_response(
        "trace-sync-claude-too-large",
        &test_decision(),
        &claude_payload,
    )
    .expect("response build should not error")
    .expect("response should exist");
    assert_eq!(
        claude_response.status(),
        http::StatusCode::PAYLOAD_TOO_LARGE
    );
    let claude_body: serde_json::Value = serde_json::from_slice(
        &to_bytes(claude_response.into_body(), usize::MAX)
            .await
            .expect("body should read"),
    )
    .expect("body should decode");
    assert_eq!(claude_body["type"], "error");
    assert_eq!(claude_body["error"]["type"], "request_too_large");

    let openai_payload = core_finalize_payload(
        "openai_chat_sync_finalize",
        "openai:chat",
        "claude:messages",
        200,
        json!({
            "type": "error",
            "error": {
                "type": "request_too_large",
                "message": "request body is too large"
            }
        }),
    );
    let openai_response = maybe_build_local_core_error_response(
        "trace-sync-openai-too-large",
        &test_decision(),
        &openai_payload,
    )
    .expect("response build should not error")
    .expect("response should exist");
    assert_eq!(
        openai_response.status(),
        http::StatusCode::PAYLOAD_TOO_LARGE
    );
    let openai_body: serde_json::Value = serde_json::from_slice(
        &to_bytes(openai_response.into_body(), usize::MAX)
            .await
            .expect("body should read"),
    )
    .expect("body should decode");
    assert_eq!(
        openai_body["error"]["type"], "context_length_exceeded",
        "OpenAI compatibility shape should remain unchanged"
    );
}

#[tokio::test]
async fn local_core_sync_finalize_rejects_gemini_http_200_without_visible_output() {
    let mut payload = core_finalize_payload(
        "openai_chat_sync_finalize",
        "openai:chat",
        "gemini:generate_content",
        200,
        json!({
            "candidates": [{
                "content": {"role": "model"},
                "finishReason": "MAX_TOKENS"
            }],
            "usageMetadata": {
                "promptTokenCount": 8,
                "candidatesTokenCount": 1,
                "thoughtsTokenCount": 25,
                "totalTokenCount": 34
            },
            "modelVersion": "gemini-3-flash-preview",
            "responseId": "resp-empty"
        }),
    );
    payload.report_context = Some(json!({
        "client_api_format": "openai:chat",
        "provider_api_format": "gemini:generate_content",
        "needs_conversion": true,
        "has_envelope": false
    }));

    let state = AppState::new().expect("state should build");
    let response = submit_local_core_error_or_sync_finalize(
        &state,
        "trace-invalid-gemini-200",
        &test_decision(),
        payload,
    )
    .await
    .expect("response should build");

    assert_eq!(response.status(), http::StatusCode::BAD_GATEWAY);
    let body: serde_json::Value = serde_json::from_slice(
        &to_bytes(response.into_body(), usize::MAX)
            .await
            .expect("body should read"),
    )
    .expect("body should decode");
    let message = body["error"]["message"]
        .as_str()
        .expect("error message should exist");
    assert!(
        message.contains("visible model output"),
        "unexpected message: {message}"
    );
}

#[tokio::test]
async fn local_core_sync_finalize_converts_forced_responses_stream_for_gemini_client() {
    use base64::Engine as _;

    // Forced-stream xAI shape: the terminal response echoes request
    // metadata and encrypted reasoning next to the real answer.
    let raw_sse = concat!(
            "event: response.created\n",
            "data: {\"type\":\"response.created\",\"sequence_number\":0,\"response\":{\"id\":\"resp_xai_123\",\"object\":\"response\",\"status\":\"in_progress\",\"model\":\"grok-4.7-build\",\"output\":[],\"parallel_tool_calls\":true,\"tools\":[]}}\n\n",
            "event: response.output_item.done\n",
            "data: {\"type\":\"response.output_item.done\",\"sequence_number\":1,\"output_index\":0,\"item\":{\"id\":\"rs_xai_123\",\"type\":\"reasoning\",\"status\":\"completed\",\"summary\":[],\"encrypted_content\":\"opaque-xai-reasoning\"}}\n\n",
            "event: response.output_text.delta\n",
            "data: {\"type\":\"response.output_text.delta\",\"sequence_number\":2,\"item_id\":\"msg_xai_123\",\"output_index\":1,\"content_index\":0,\"delta\":\"Hi there, friend\"}\n\n",
            "event: response.output_item.done\n",
            "data: {\"type\":\"response.output_item.done\",\"sequence_number\":3,\"output_index\":1,\"item\":{\"id\":\"msg_xai_123\",\"type\":\"message\",\"status\":\"completed\",\"role\":\"assistant\",\"content\":[{\"type\":\"output_text\",\"text\":\"Hi there, friend\",\"annotations\":[]}]}}\n\n",
            "event: response.completed\n",
            "data: {\"type\":\"response.completed\",\"sequence_number\":4,\"response\":{\"id\":\"resp_xai_123\",\"object\":\"response\",\"status\":\"completed\",\"model\":\"grok-4.7-build\",\"output\":[],\"parallel_tool_calls\":true,\"tool_choice\":\"auto\",\"tools\":[],\"text\":{\"format\":{\"type\":\"text\"}},\"temperature\":0.7,\"store\":false,\"usage\":{\"input_tokens\":1249,\"output_tokens\":12,\"total_tokens\":1261}}}\n\n",
        );
    let mut payload = core_finalize_payload(
        "gemini_chat_sync_finalize",
        "gemini:generate_content",
        "openai:responses",
        200,
        json!(null),
    );
    payload.body_json = None;
    payload.body_base64 = Some(base64::engine::general_purpose::STANDARD.encode(raw_sse));
    payload.report_context = Some(json!({
        "client_api_format": "gemini:generate_content",
        "provider_api_format": "openai:responses",
        "provider_stream_event_api_format": "openai:responses",
        "model": "grok-4.7",
        "mapped_model": "grok-4.7",
        "needs_conversion": true,
    }));

    let state = AppState::new().expect("state should build");
    let response = submit_local_core_error_or_sync_finalize(
        &state,
        "trace-forced-responses-gemini",
        &test_decision(),
        payload,
    )
    .await
    .expect("finalize should build a response");

    assert_eq!(response.status(), http::StatusCode::OK);
    let body_bytes = to_bytes(response.into_body(), usize::MAX)
        .await
        .expect("body should read");
    let body =
        serde_json::from_slice::<serde_json::Value>(&body_bytes).expect("body should decode");
    assert!(body.get("error").is_none(), "unexpected error body: {body}");
    let parts = body["candidates"][0]["content"]["parts"]
        .as_array()
        .expect("gemini parts");
    assert!(parts.iter().any(|part| part["text"] == "Hi there, friend"));
    let text = String::from_utf8_lossy(&body_bytes);
    assert!(!text.contains("opaque-xai-reasoning") && !text.contains("response.created"));
}

#[tokio::test]
async fn local_core_sync_finalize_never_wraps_unconvertible_success_sse_as_client_error() {
    use base64::Engine as _;

    // A complete stream whose output the Gemini client cannot represent.
    let raw_sse = concat!(
            "event: response.output_item.done\n",
            "data: {\"type\":\"response.output_item.done\",\"output_index\":0,\"item\":{\"id\":\"future_item_123\",\"type\":\"future_output\",\"payload\":\"must-not-drop\"}}\n\n",
            "event: response.completed\n",
            "data: {\"type\":\"response.completed\",\"response\":{\"id\":\"resp_raw_123\",\"object\":\"response\",\"status\":\"completed\",\"model\":\"grok-4.7\",\"output\":[]}}\n\n",
        );
    let mut payload = core_finalize_payload(
        "gemini_chat_sync_finalize",
        "gemini:generate_content",
        "openai:responses",
        200,
        json!(null),
    );
    payload.body_json = None;
    payload.body_base64 = Some(base64::engine::general_purpose::STANDARD.encode(raw_sse));
    payload.report_context = Some(json!({
        "client_api_format": "gemini:generate_content",
        "provider_api_format": "openai:responses",
        "provider_stream_event_api_format": "openai:responses",
        "needs_conversion": true,
    }));

    assert!(maybe_build_local_core_error_response(
        "trace-raw-success-sse",
        &test_decision(),
        &payload,
    )
    .expect("response build should not error")
    .is_none());

    let state = AppState::new().expect("state should build");
    // The default policy accepts future provider output. The strict policy
    // must still report an unrepresentable success as a gateway error.
    let permissive = submit_local_core_error_or_sync_finalize(
        &state,
        "trace-raw-success-permissive",
        &test_decision(),
        payload.clone(),
    )
    .await
    .expect("permissive finalize should build a response");
    assert_eq!(permissive.status(), http::StatusCode::OK);
    payload.report_context.as_mut().unwrap()["routing_execution_policy"] =
        json!({"strict_format_conversion": true});
    let response = submit_local_core_error_or_sync_finalize(
        &state,
        "trace-raw-success-sse",
        &test_decision(),
        payload,
    )
    .await
    .expect("finalize should build a response");

    assert_eq!(response.status(), http::StatusCode::BAD_GATEWAY);
    let body = serde_json::from_slice::<serde_json::Value>(
        &to_bytes(response.into_body(), usize::MAX)
            .await
            .expect("body should read"),
    )
    .expect("body should decode");
    let message = body["error"]["message"]
        .as_str()
        .expect("error message should exist");
    assert!(
        message.contains("could not be converted") && !message.contains("must-not-drop"),
        "unexpected message: {message}"
    );
}

#[tokio::test]
async fn submit_local_core_finalize_keeps_http_200_for_success_image_body() {
    let payload = core_finalize_payload(
        "openai_image_sync_finalize",
        "openai:image",
        "openai:image",
        200,
        json!({
            "created": 1779273523,
            "data": [{
                "b64_json": "aGVsbG8="
            }]
        }),
    );

    let state = AppState::new().expect("state should build");
    let response = submit_local_core_error_or_sync_finalize(
        &state,
        "trace-image-success-200",
        &test_decision(),
        payload,
    )
    .await
    .expect("response should build");

    assert_eq!(response.status(), http::StatusCode::OK);
    let body: serde_json::Value = serde_json::from_slice(
        &to_bytes(response.into_body(), usize::MAX)
            .await
            .expect("body should read"),
    )
    .expect("body should decode");
    assert_eq!(body["data"][0]["b64_json"], "aGVsbG8=");
}
