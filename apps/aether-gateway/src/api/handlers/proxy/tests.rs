use std::sync::Arc;
use std::time::Duration;

use super::{
    api_key_remote_ip_allowed, buffer_and_normalize_request_body,
    diagnostic_is_auth_api_key_concurrency_limited, diagnostic_is_provider_key_capacity_limited,
    local_execution_runtime_miss_detail, local_execution_runtime_miss_status,
    owner_forward_request_is_stream, restore_redacted_stream_execution_response,
    restore_redacted_sync_execution_response, routing_overlay_allows_affinity_target,
    GatewayControlDecision, LocalExecutionRuntimeMissDiagnostic, RequestBodyBufferError,
    RequestBodyBufferPolicy,
};
use axum::body::{to_bytes, Body, Bytes};
use axum::http::{header, HeaderMap, HeaderValue, Method, Response, StatusCode};
use flate2::{write::GzEncoder, Compression};
use serde_json::json;
use std::io::Write;
use tokio::sync::Semaphore;

#[test]
fn routing_overlay_blocks_disallowed_tunnel_affinity_target() {
    let target = aether_scheduling_selection::SchedulerAffinityTarget {
        provider_id: "provider-allowed".to_string(),
        endpoint_id: "endpoint-1".to_string(),
        key_id: "key-allowed".to_string(),
    };
    let matching = aether_scheduling_routing::RankingOverlay {
        allowed_providers: vec!["provider-allowed".to_string()],
        allowed_keys: vec!["key-allowed".to_string()],
        ..aether_scheduling_routing::RankingOverlay::default()
    };
    let wrong_provider = aether_scheduling_routing::RankingOverlay {
        allowed_providers: vec!["provider-other".to_string()],
        ..matching.clone()
    };
    let wrong_key = aether_scheduling_routing::RankingOverlay {
        allowed_keys: vec!["key-other".to_string()],
        ..matching.clone()
    };
    let disabled_provider = aether_scheduling_routing::RankingOverlay {
        disabled_providers: vec!["provider-allowed".to_string()],
        ..matching.clone()
    };

    assert!(routing_overlay_allows_affinity_target(None, &target));
    assert!(routing_overlay_allows_affinity_target(
        Some(&matching),
        &target
    ));
    assert!(!routing_overlay_allows_affinity_target(
        Some(&wrong_provider),
        &target
    ));
    assert!(!routing_overlay_allows_affinity_target(
        Some(&wrong_key),
        &target
    ));
    assert!(!routing_overlay_allows_affinity_target(
        Some(&disabled_provider),
        &target
    ));
}

#[test]
fn owner_forward_uses_search_protocol_timeout_semantics() {
    let request = http::Request::builder()
        .method(Method::POST)
        .uri("/v1/alpha/search")
        .header(header::CONTENT_TYPE, "application/json")
        .body(())
        .expect("request should build");
    let (parts, _) = request.into_parts();
    let decision = GatewayControlDecision::synthetic(
        "/v1/alpha/search",
        Some("ai_public".to_string()),
        Some("openai".to_string()),
        Some("search".to_string()),
        Some("openai:search".to_string()),
    );
    let body = Bytes::from_static(br#"{"model":"gpt-5.6-sol","input":"find docs","stream":true}"#);
    let is_stream = owner_forward_request_is_stream(&parts, &decision, &body);
    let timeouts = aether_contracts::ExecutionTimeouts {
        total_ms: Some(aether_contracts::MAX_EXECUTION_REQUEST_TIMEOUT_MS),
        first_byte_ms: Some(10),
        ..aether_contracts::ExecutionTimeouts::default()
    };

    assert!(!is_stream);
    assert_eq!(
        crate::execution::runtime::transport::resolve_non_stream_total_timeout_for_request(
            is_stream,
            "openai:search",
            Some(&timeouts),
        ),
        Some(Duration::from_millis(
            aether_contracts::MAX_EXECUTION_REQUEST_TIMEOUT_MS
        ))
    );
    assert_eq!(
        crate::execution::runtime::transport::resolve_stream_first_byte_timeout_for_request(
            is_stream,
            Some(&timeouts),
        ),
        None
    );
}

#[test]
fn owner_forward_keeps_streaming_for_stream_capable_protocols() {
    let chat_request = http::Request::builder()
        .method(Method::POST)
        .uri("/v1/chat/completions")
        .header(header::CONTENT_TYPE, "application/json")
        .body(())
        .expect("request should build");
    let (chat_parts, _) = chat_request.into_parts();
    let chat_decision = GatewayControlDecision::synthetic(
        "/v1/chat/completions",
        Some("ai_public".to_string()),
        Some("openai".to_string()),
        Some("chat".to_string()),
        Some("openai:chat".to_string()),
    );

    assert!(owner_forward_request_is_stream(
        &chat_parts,
        &chat_decision,
        &Bytes::from_static(br#"{"model":"gpt-5.6-sol","stream":true}"#),
    ));
    assert!(!owner_forward_request_is_stream(
        &chat_parts,
        &chat_decision,
        &Bytes::from_static(br#"{"model":"gpt-5.6-sol","stream":false}"#),
    ));

    let image_request = http::Request::builder()
        .method(Method::POST)
        .uri("/v1/images/generations")
        .header(header::CONTENT_TYPE, "application/json")
        .body(())
        .expect("request should build");
    let (image_parts, _) = image_request.into_parts();
    let image_decision = GatewayControlDecision::synthetic(
        "/v1/images/generations",
        Some("ai_public".to_string()),
        Some("openai".to_string()),
        Some("image".to_string()),
        Some("openai:image".to_string()),
    );
    assert!(owner_forward_request_is_stream(
        &image_parts,
        &image_decision,
        &Bytes::from_static(br#"{"model":"gpt-image-1","stream":true}"#),
    ));

    let compact_request = http::Request::builder()
        .method(Method::POST)
        .uri("/v1/responses/compact")
        .header(header::CONTENT_TYPE, "application/json")
        .body(())
        .expect("request should build");
    let (compact_parts, _) = compact_request.into_parts();
    let compact_decision = GatewayControlDecision::synthetic(
        "/v1/responses/compact",
        Some("ai_public".to_string()),
        Some("openai".to_string()),
        Some("responses:compact".to_string()),
        Some("openai:responses:compact".to_string()),
    );
    assert!(!owner_forward_request_is_stream(
        &compact_parts,
        &compact_decision,
        &Bytes::from_static(br#"{"model":"gpt-5.6-sol","stream":true}"#),
    ));
}

#[test]
fn api_key_remote_ip_allows_unrestricted_keys() {
    let remote_ip = "203.0.113.10".parse().expect("valid ip");
    assert!(api_key_remote_ip_allowed(None, remote_ip));
}

#[test]
fn api_key_remote_ip_applies_ip_rules() {
    let ip_rules = vec![
        "198.51.100.1".to_string(),
        "203.0.113.*".to_string(),
        "!203.0.113.13".to_string(),
    ];

    assert!(api_key_remote_ip_allowed(
        Some(&ip_rules),
        "198.51.100.1".parse().expect("valid ip"),
    ));
    assert!(api_key_remote_ip_allowed(
        Some(&ip_rules),
        "203.0.113.42".parse().expect("valid ip"),
    ));
    assert!(!api_key_remote_ip_allowed(
        Some(&ip_rules),
        "203.0.113.13".parse().expect("valid ip"),
    ));
}

fn redaction_slot_for_email() -> (crate::privacy::RedactionSessionSlot, String) {
    let masked = crate::privacy::mask_chat_request_json(
        br#"{"messages":[{"role":"user","content":"Email alice@example.com"}]}"#,
        crate::privacy::RedactionSessionConfig::new(b"proxy-wrapper-test-key".to_vec(), 300, 600),
    );
    let sentinel = masked
        .session
        .sentinel_for_original("alice@example.com")
        .expect("email sentinel should exist")
        .to_string();
    let slot = crate::privacy::RedactionSessionSlot::default();
    slot.put(masked.session);
    (slot, sentinel)
}

#[tokio::test]
async fn proxy_pii_redaction_sync_response_wrapper_restores_current_request_sentinel() {
    let (slot, sentinel) = redaction_slot_for_email();
    let body = serde_json::to_vec(&json!({
        "choices": [{"message": {"role": "assistant", "content": format!("hello {sentinel}")}}]
    }))
    .expect("response should serialize");
    let response = Response::builder()
        .header(header::CONTENT_TYPE, "application/json")
        .header(header::CONTENT_LENGTH, body.len().to_string())
        .body(Body::from(body))
        .expect("response should build");

    let restored = restore_redacted_sync_execution_response(response, &slot)
        .await
        .expect("sync wrapper should restore");
    let restored_content_length = restored
        .headers()
        .get(header::CONTENT_LENGTH)
        .and_then(|value| value.to_str().ok())
        .map(ToOwned::to_owned);
    let body = to_bytes(restored.into_body(), usize::MAX)
        .await
        .expect("body should read");
    let value: serde_json::Value = serde_json::from_slice(&body).expect("body should parse");

    assert_eq!(restored_content_length, Some(body.len().to_string()));
    assert_eq!(
        value["choices"][0]["message"]["content"],
        "hello alice@example.com"
    );
}

#[tokio::test]
async fn proxy_pii_redaction_sync_wrapper_strips_all_connection_declared_headers() {
    let (slot, sentinel) = redaction_slot_for_email();
    let body = serde_json::to_vec(&json!({
        "choices": [{"message": {"role": "assistant", "content": sentinel}}]
    }))
    .expect("response should serialize");
    let mut response = Response::builder()
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(body))
        .expect("response should build");
    response
        .headers_mut()
        .append(header::CONNECTION, HeaderValue::from_static("x-first-hop"));
    response
        .headers_mut()
        .append(header::CONNECTION, HeaderValue::from_static("x-second-hop"));
    response
        .headers_mut()
        .insert("x-first-hop", HeaderValue::from_static("first-secret"));
    response
        .headers_mut()
        .insert("x-second-hop", HeaderValue::from_static("second-secret"));

    let restored = restore_redacted_sync_execution_response(response, &slot)
        .await
        .expect("sync wrapper should restore");

    assert!(restored.headers().get(header::CONNECTION).is_none());
    assert!(restored.headers().get("x-first-hop").is_none());
    assert!(restored.headers().get("x-second-hop").is_none());
}

#[tokio::test]
async fn proxy_pii_redaction_stream_response_wrapper_restores_current_request_sentinel() {
    let (slot, sentinel) = redaction_slot_for_email();
    let mut response = Response::builder()
        .header(header::CONTENT_TYPE, "text/event-stream")
        .header(header::CONTENT_LENGTH, "999")
        .body(Body::from(format!(
            "data: {{\"choices\":[{{\"delta\":{{\"content\":\"hello {sentinel}\"}}}}]}}\n\n"
        )))
        .expect("response should build");
    response
        .headers_mut()
        .append(header::CONNECTION, HeaderValue::from_static("x-first-hop"));
    response
        .headers_mut()
        .append(header::CONNECTION, HeaderValue::from_static("x-second-hop"));
    response
        .headers_mut()
        .insert("x-first-hop", HeaderValue::from_static("first-secret"));
    response
        .headers_mut()
        .insert("x-second-hop", HeaderValue::from_static("second-secret"));

    let restored = restore_redacted_stream_execution_response(response, &slot)
        .expect("stream wrapper should restore");
    assert!(restored.headers().get(header::CONTENT_LENGTH).is_none());
    assert!(restored.headers().get(header::CONNECTION).is_none());
    assert!(restored.headers().get("x-first-hop").is_none());
    assert!(restored.headers().get("x-second-hop").is_none());
    let body = to_bytes(restored.into_body(), usize::MAX)
        .await
        .expect("body should read");
    let text = String::from_utf8(body.to_vec()).expect("body should be utf8");

    assert!(text.contains("hello alice@example.com"));
    assert!(!text.contains(&sentinel));
}

#[tokio::test]
async fn proxy_pii_redaction_compressed_response_safe_error() {
    let (slot, sentinel) = redaction_slot_for_email();
    let response = Response::builder()
        .header(header::CONTENT_TYPE, "application/json")
        .header(header::CONTENT_ENCODING, "gzip")
        .header(header::CONTENT_LENGTH, "999")
        .body(Body::from(format!(
            "{{\"choices\":[{{\"message\":{{\"content\":\"hello {sentinel}\"}}}}]}}"
        )))
        .expect("response should build");

    let err = restore_redacted_sync_execution_response(response, &slot)
        .await
        .expect_err("compressed active redaction should fail safely");
    let message = format!("{err:?}");

    assert!(message.contains("encoded response bodies"));
    assert!(!message.contains("alice@example.com"));
    assert!(!message.contains(&sentinel));
}

#[tokio::test]
async fn request_body_buffer_rejects_chunked_body_when_limit_is_exceeded() {
    let mut body = Some(Body::from(Bytes::from_static(b"abcdef")));
    let mut headers = HeaderMap::new();

    let err = buffer_and_normalize_request_body(
        &mut body,
        &mut headers,
        "test owns body",
        "trace-body-large",
        &Method::POST,
        "/v1/responses",
        "test",
        RequestBodyBufferPolicy::for_tests(5, Duration::from_secs(1)),
    )
    .await
    .expect_err("body exceeding the ingress limit should fail");

    assert!(matches!(
        err,
        RequestBodyBufferError::TooLarge { limit_bytes: 5 }
    ));
}

#[tokio::test]
async fn request_body_buffer_caps_decompressed_body_at_shared_budget() {
    let mut encoder = GzEncoder::new(Vec::new(), Compression::default());
    encoder
        .write_all(&[b'a'; 128])
        .expect("test gzip body should encode");
    let encoded = encoder.finish().expect("test gzip body should finish");
    assert!(
        encoded.len() <= 64,
        "fixture must fit the compressed budget"
    );

    let mut body = Some(Body::from(encoded));
    let mut headers = HeaderMap::new();
    headers.insert(header::CONTENT_ENCODING, HeaderValue::from_static("gzip"));
    let err = buffer_and_normalize_request_body(
        &mut body,
        &mut headers,
        "test owns body",
        "trace-body-decompression-budget",
        &Method::POST,
        "/v1/responses",
        "test",
        RequestBodyBufferPolicy::for_tests_with_budget(
            1024,
            Duration::from_secs(1),
            Duration::from_secs(1),
            64,
            Arc::new(Semaphore::new(1)),
        ),
    )
    .await
    .expect_err("decoded body above the shared budget must fail closed");

    assert!(matches!(
        err,
        RequestBodyBufferError::Normalization(
            crate::api::headers::RequestBodyNormalizationError::DecompressedBodyTooLarge {
                limit_bytes: 64,
                ..
            }
        )
    ));
}

#[tokio::test]
async fn request_body_buffer_allows_parallel_compressed_uploads() {
    let mut encoder = GzEncoder::new(Vec::new(), Compression::default());
    encoder.write_all(br#"{"model":"test"}"#).unwrap();
    let encoded = Bytes::from(encoder.finish().unwrap());
    let budget_bytes = 2 * crate::state::REQUEST_BODY_BUFFER_PERMIT_BYTES;
    let budget = Arc::new(Semaphore::new(2));
    let policy = RequestBodyBufferPolicy::for_tests_with_budget(
        budget_bytes as u64,
        Duration::from_secs(1),
        Duration::from_millis(50),
        budget_bytes,
        Arc::clone(&budget),
    );
    let mut headers = HeaderMap::new();
    headers.insert(header::CONTENT_ENCODING, HeaderValue::from_static("gzip"));
    headers.insert(header::CONTENT_LENGTH, HeaderValue::from(encoded.len()));
    let (started_tx, started_rx) = tokio::sync::oneshot::channel();
    let (finish_tx, finish_rx) = tokio::sync::oneshot::channel();
    let first_policy = policy.clone();
    let mut first_headers = headers.clone();
    let first_encoded = encoded.clone();
    let first = async move {
        let stream = async_stream::stream! {
            let middle = first_encoded.len() / 2;
            yield Ok::<_, std::io::Error>(first_encoded.slice(..middle));
            let _ = started_tx.send(());
            let _ = finish_rx.await;
            yield Ok(first_encoded.slice(middle..));
        };
        buffer_and_normalize_request_body(
            &mut Some(Body::from_stream(stream)),
            &mut first_headers,
            "test owns body",
            "trace-compressed-first",
            &Method::POST,
            "/v1/responses",
            "test",
            first_policy,
        )
        .await
    };
    let second = async move {
        started_rx.await.unwrap();
        let result = buffer_and_normalize_request_body(
            &mut Some(Body::from(encoded)),
            &mut headers,
            "test owns body",
            "trace-compressed-second",
            &Method::POST,
            "/v1/responses",
            "test",
            policy,
        )
        .await;
        let _ = finish_tx.send(());
        result
    };
    let (first, second) = tokio::time::timeout(Duration::from_secs(2), async {
        tokio::join!(first, second)
    })
    .await
    .expect("concurrent compressed requests should finish");
    assert_eq!(first.unwrap().as_ref(), br#"{"model":"test"}"#);
    assert_eq!(second.unwrap().as_ref(), br#"{"model":"test"}"#);
    assert_eq!(budget.available_permits(), 2);
}

#[tokio::test]
async fn request_body_buffer_rejects_decompression_growth_when_budget_is_busy() {
    let mut encoder = GzEncoder::new(Vec::new(), Compression::default());
    encoder.write_all(&vec![b'a'; 100_000]).unwrap();
    let encoded = encoder.finish().unwrap();
    let budget_bytes = 2 * crate::state::REQUEST_BODY_BUFFER_PERMIT_BYTES;
    let budget = Arc::new(Semaphore::new(2));
    let held = Arc::clone(&budget).acquire_owned().await.unwrap();
    let mut headers = HeaderMap::new();
    headers.insert(header::CONTENT_ENCODING, HeaderValue::from_static("gzip"));
    headers.insert(header::CONTENT_LENGTH, HeaderValue::from(encoded.len()));
    let result = buffer_and_normalize_request_body(
        &mut Some(Body::from(encoded)),
        &mut headers,
        "test owns body",
        "trace-decompression-overload",
        &Method::POST,
        "/v1/responses",
        "test",
        RequestBodyBufferPolicy::for_tests_with_budget(
            budget_bytes as u64,
            Duration::from_secs(1),
            Duration::from_secs(1),
            budget_bytes,
            Arc::clone(&budget),
        ),
    )
    .await
    .unwrap_err();
    assert!(matches!(
        result,
        RequestBodyBufferError::Overloaded { timeout_ms: 0, .. }
    ));
    assert_eq!(result.http_status(), http::StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(budget.available_permits(), 1);
    drop(held);
    assert_eq!(budget.available_permits(), 2);
}

#[tokio::test]
async fn request_body_buffer_times_out_instead_of_waiting_forever() {
    let stream = async_stream::stream! {
        yield Ok::<Bytes, std::io::Error>(Bytes::from_static(b"{"));
        std::future::pending::<()>().await;
    };
    let mut body = Some(Body::from_stream(stream));
    let mut headers = HeaderMap::new();

    let err = buffer_and_normalize_request_body(
        &mut body,
        &mut headers,
        "test owns body",
        "trace-body-timeout",
        &Method::POST,
        "/v1/responses",
        "test",
        RequestBodyBufferPolicy::for_tests(1024, Duration::from_millis(5)),
    )
    .await
    .expect_err("body buffering should time out");

    assert!(matches!(
        err,
        RequestBodyBufferError::Timeout { timeout_ms: 5 }
    ));
}

#[tokio::test]
async fn request_body_buffer_without_read_timeout_allows_slow_body_to_complete() {
    let stream = async_stream::stream! {
        yield Ok::<Bytes, std::io::Error>(Bytes::from_static(b"{"));
        tokio::time::sleep(Duration::from_millis(20)).await;
        yield Ok::<Bytes, std::io::Error>(Bytes::from_static(b"}"));
    };
    let mut body = Some(Body::from_stream(stream));
    let mut headers = HeaderMap::new();

    let buffered = tokio::time::timeout(
        Duration::from_secs(1),
        buffer_and_normalize_request_body(
            &mut body,
            &mut headers,
            "test owns body",
            "trace-body-no-timeout",
            &Method::POST,
            "/v1/responses",
            "test",
            RequestBodyBufferPolicy::for_tests_without_read_timeout(1024),
        ),
    )
    .await
    .expect("test body should finish")
    .expect("disabled read timeout should allow a slow body");

    assert_eq!(buffered.as_ref(), b"{}");
}

#[tokio::test]
async fn request_body_buffer_rejects_when_weighted_budget_is_exhausted() {
    let budget = Arc::new(Semaphore::new(1));
    let _held = Arc::clone(&budget)
        .acquire_owned()
        .await
        .expect("test budget should be open");
    let mut body = Some(Body::from(Bytes::from_static(b"{}")));
    let mut headers = HeaderMap::new();
    headers.insert(header::CONTENT_LENGTH, HeaderValue::from_static("2"));

    let err = buffer_and_normalize_request_body(
        &mut body,
        &mut headers,
        "test owns body",
        "trace-body-budget",
        &Method::POST,
        "/v1/responses",
        "test",
        RequestBodyBufferPolicy::for_tests_with_budget(
            1024,
            Duration::from_secs(1),
            Duration::from_millis(5),
            crate::state::REQUEST_BODY_BUFFER_PERMIT_BYTES,
            budget,
        ),
    )
    .await
    .expect_err("exhausted body budget should reject quickly");

    assert!(matches!(
        err,
        RequestBodyBufferError::Overloaded {
            requested_bytes: 2,
            ..
        }
    ));
}

#[test]
fn runtime_miss_detail_returns_model_specific_stream_message_when_candidates_are_unavailable() {
    let decision = GatewayControlDecision::synthetic(
        "/v1/chat/completions",
        Some("ai_public".to_string()),
        Some("openai".to_string()),
        Some("chat".to_string()),
        Some("openai:chat".to_string()),
    );
    let diagnostic = LocalExecutionRuntimeMissDiagnostic {
        reason: "candidate_list_empty".to_string(),
        requested_model: Some("gpt-5.4".to_string()),
        ..LocalExecutionRuntimeMissDiagnostic::default()
    };

    let detail =
        local_execution_runtime_miss_detail(Some(&decision), Some(&diagnostic), false, true);

    assert_eq!(
            detail.as_deref(),
            Some(
                "没有可用提供商支持模型 gpt-5.4 的流式请求。请检查模型映射、端点启用状态和 API Key 权限（原因代码: candidate_list_empty）"
            )
        );
}

#[test]
fn runtime_miss_detail_returns_auth_context_message_when_auth_context_is_missing() {
    let decision = GatewayControlDecision::synthetic(
        "/v1/messages",
        Some("ai_public".to_string()),
        Some("claude".to_string()),
        Some("messages".to_string()),
        Some("claude:messages".to_string()),
    );
    let diagnostic = LocalExecutionRuntimeMissDiagnostic {
        reason: "missing_auth_context".to_string(),
        requested_model: Some("claude-sonnet-4-5".to_string()),
        ..LocalExecutionRuntimeMissDiagnostic::default()
    };

    let detail =
        local_execution_runtime_miss_detail(Some(&decision), Some(&diagnostic), false, false);

    assert_eq!(
            detail.as_deref(),
            Some(
                "请求缺少有效的用户或 API Key 认证上下文，无法选择上游提供商（Claude Messages，原因代码: missing_auth_context）"
            )
        );
}

#[test]
fn runtime_miss_detail_returns_api_key_concurrency_message_for_exact_all_skipped_limit_case() {
    let decision = GatewayControlDecision::synthetic(
        "/v1/responses",
        Some("ai_public".to_string()),
        Some("openai".to_string()),
        Some("responses".to_string()),
        Some("openai:responses".to_string()),
    );
    let diagnostic = LocalExecutionRuntimeMissDiagnostic {
        reason: "all_candidates_skipped".to_string(),
        skip_reasons: std::collections::BTreeMap::from([(
            "auth_api_key_concurrency_limit_reached".to_string(),
            1,
        )]),
        requested_model: Some("gpt-5.4".to_string()),
        ..LocalExecutionRuntimeMissDiagnostic::default()
    };

    let detail =
        local_execution_runtime_miss_detail(Some(&decision), Some(&diagnostic), false, false);

    assert_eq!(
        detail.as_deref(),
        Some("当前调用方 API Key 并发请求数已达上限，请稍后重试")
    );
    assert!(diagnostic_is_auth_api_key_concurrency_limited(Some(
        &diagnostic
    )));
}

#[test]
fn runtime_miss_detail_prefers_api_key_concurrency_message_when_classified_from_context() {
    let decision = GatewayControlDecision::synthetic(
        "/v1/responses",
        Some("ai_public".to_string()),
        Some("openai".to_string()),
        Some("responses".to_string()),
        Some("openai:responses".to_string()),
    );
    let diagnostic = LocalExecutionRuntimeMissDiagnostic {
        reason: "all_candidates_skipped".to_string(),
        skip_reasons: std::collections::BTreeMap::from([(
            "format_conversion_disabled".to_string(),
            1,
        )]),
        requested_model: Some("gpt-5.4".to_string()),
        ..LocalExecutionRuntimeMissDiagnostic::default()
    };

    let detail =
        local_execution_runtime_miss_detail(Some(&decision), Some(&diagnostic), true, false);

    assert_eq!(
        detail.as_deref(),
        Some("当前调用方 API Key 并发请求数已达上限，请稍后重试")
    );
}

#[test]
fn provider_key_capacity_requires_every_skip_reason_to_be_capacity_related() {
    let capacity_limited = LocalExecutionRuntimeMissDiagnostic {
        reason: "candidate_evaluation_incomplete".to_string(),
        candidate_count: Some(2),
        skipped_candidate_count: Some(2),
        skip_reasons: std::collections::BTreeMap::from([
            ("provider_key_concurrency_limit_reached".to_string(), 1),
            ("key_rpm_exhausted".to_string(), 1),
        ]),
        ..LocalExecutionRuntimeMissDiagnostic::default()
    };
    let mixed_failure = LocalExecutionRuntimeMissDiagnostic {
        reason: "all_candidates_skipped".to_string(),
        candidate_count: Some(2),
        skipped_candidate_count: Some(2),
        skip_reasons: std::collections::BTreeMap::from([
            ("provider_key_concurrency_limit_reached".to_string(), 1),
            ("account_quota_exhausted".to_string(), 1),
        ]),
        ..LocalExecutionRuntimeMissDiagnostic::default()
    };

    assert!(diagnostic_is_provider_key_capacity_limited(Some(
        &capacity_limited
    )));
    assert!(!diagnostic_is_provider_key_capacity_limited(Some(
        &mixed_failure
    )));
    assert_eq!(
        local_execution_runtime_miss_status(true),
        StatusCode::TOO_MANY_REQUESTS
    );
    assert_eq!(
        local_execution_runtime_miss_status(false),
        StatusCode::SERVICE_UNAVAILABLE
    );
}
