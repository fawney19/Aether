use super::{
    provider_query_test_attempt_payload, redacted_provider_query_headers,
    redacted_provider_query_value, ProviderQueryExecutionOutcome, ProviderQueryTestCandidate,
};
use aether_data_contracts::repository::provider_catalog::{
    StoredProviderCatalogEndpoint, StoredProviderCatalogKey,
};
use serde_json::json;
use std::collections::BTreeMap;

#[test]
fn attempt_payload_strips_credentials_and_queries_from_urls() {
    let mut endpoint = StoredProviderCatalogEndpoint::new(
        "endpoint-1".to_string(),
        "provider-1".to_string(),
        "openai:chat".to_string(),
        Some("openai".to_string()),
        Some("chat".to_string()),
        true,
    )
    .expect("endpoint");
    endpoint.base_url =
        "https://base-user:base-password@api.example.test/v1?base-secret=1#fragment".to_string();
    let candidate = ProviderQueryTestCandidate {
        endpoint,
        key: StoredProviderCatalogKey::new(
            "key-1".to_string(),
            "provider-1".to_string(),
            "key".to_string(),
            "api_key".to_string(),
            None,
            true,
        )
        .expect("key"),
        effective_model: "gpt-test".to_string(),
        scheduler_skip_reason: None,
    };
    let execution = ProviderQueryExecutionOutcome {
            status: "success",
            skip_reason: None,
            error_message: None,
            status_code: Some(200),
            latency_ms: Some(1),
            request_url:
                "https://request-user:request-password@api.example.test/v1/chat?key=request-secret#fragment"
                    .to_string(),
            request_headers: BTreeMap::new(),
            request_body: json!({}),
            response_headers: BTreeMap::new(),
            response_body: None,
        };

    let payload = provider_query_test_attempt_payload(0, &candidate, &execution);
    assert_eq!(payload["endpoint_base_url"], "https://api.example.test/v1");
    assert_eq!(payload["request_url"], "https://api.example.test/v1/chat");
    let serialized = payload.to_string();
    for secret in [
        "base-user",
        "base-password",
        "base-secret",
        "request-user",
        "request-password",
        "request-secret",
        "fragment",
    ] {
        assert!(!serialized.contains(secret), "leaked {secret}");
    }
}

#[test]
fn attempt_payload_does_not_reflect_upstream_error_text_or_response_secrets() {
    let candidate = ProviderQueryTestCandidate {
        endpoint: StoredProviderCatalogEndpoint::new(
            "endpoint-1".to_string(),
            "provider-1".to_string(),
            "openai:chat".to_string(),
            Some("openai".to_string()),
            Some("chat".to_string()),
            true,
        )
        .expect("endpoint"),
        key: StoredProviderCatalogKey::new(
            "key-1".to_string(),
            "provider-1".to_string(),
            "key".to_string(),
            "api_key".to_string(),
            None,
            true,
        )
        .expect("key"),
        effective_model: "gpt-test".to_string(),
        scheduler_skip_reason: None,
    };
    let mut execution = ProviderQueryExecutionOutcome {
        status: "failed",
        skip_reason: None,
        error_message: Some(
            "authorization=Bearer upstream-secret https://user:pass@example.test?q=secret"
                .to_string(),
        ),
        status_code: Some(502),
        latency_ms: Some(1),
        request_url: "https://api.example.test/v1/chat".to_string(),
        request_headers: BTreeMap::new(),
        request_body: json!({}),
        response_headers: BTreeMap::new(),
        response_body: Some(json!({
            "error": {"message": "authorization=Bearer response-message-secret"},
            "content": "password=response-content-secret",
            "access_token": "response-secret",
            "nested": {"password": "private-password"}
        })),
    };

    let payload = provider_query_test_attempt_payload(0, &candidate, &execution);
    assert_eq!(payload["error_message"], json!("HTTP 502"));
    assert!(payload["response_body"].is_null());
    let serialized = payload.to_string();
    for secret in [
        "upstream-secret",
        "response-message-secret",
        "response-content-secret",
        "response-secret",
        "private-password",
        "user:pass",
    ] {
        assert!(!serialized.contains(secret), "leaked {secret}");
    }

    execution.status_code = None;
    let network_failure_payload = provider_query_test_attempt_payload(0, &candidate, &execution);
    assert_eq!(
        network_failure_payload["error_message"],
        json!("Provider request failed")
    );
    assert!(network_failure_payload["response_body"].is_null());
}

#[test]
fn successful_attempt_keeps_diagnostics_but_redacts_embedded_credentials() {
    let candidate = ProviderQueryTestCandidate {
        endpoint: StoredProviderCatalogEndpoint::new(
            "endpoint-1".to_string(),
            "provider-1".to_string(),
            "openai:chat".to_string(),
            Some("openai".to_string()),
            Some("chat".to_string()),
            true,
        )
        .expect("endpoint"),
        key: StoredProviderCatalogKey::new(
            "key-1".to_string(),
            "provider-1".to_string(),
            "key".to_string(),
            "api_key".to_string(),
            None,
            true,
        )
        .expect("key"),
        effective_model: "gpt-test".to_string(),
        scheduler_skip_reason: None,
    };
    let execution = ProviderQueryExecutionOutcome {
        status: "success",
        skip_reason: None,
        error_message: None,
        status_code: Some(200),
        latency_ms: Some(1),
        request_url: "https://api.example.test/v1/chat?key=query-credential-token-9012".to_string(),
        request_headers: BTreeMap::from([(
            "authorization".to_string(),
            "Bearer request-credential-token-1234".to_string(),
        )]),
        request_body: json!({
            "metadata": {"apiKey": "body-credential-token-5678"}
        }),
        response_headers: BTreeMap::new(),
        response_body: Some(json!({
            "choices": [
                {"message": {"content": "request-credential-token-1234"}},
                {"message": {"content": "Normal model response"}}
            ],
            "echoed_body": "body-credential-token-5678",
            "echoed_query": "query-credential-token-9012",
            "warning": {"message": "password=upstream-private-password"},
            "notice": {"content": "authorization: Bearer upstream-auth-secret"},
            "api_key_warning": {"message": "api_key=upstream-api-key-secret"},
            "token_warning": {"content": "access_token=upstream-access-token"},
            "api_key": "direct-response-secret",
            "usage": {"input_tokens": 3, "output_tokens": 2}
        })),
    };

    let payload = provider_query_test_attempt_payload(0, &candidate, &execution);
    assert_eq!(
        payload.pointer("/response_body/choices/0/message/content"),
        Some(&json!("[REDACTED]"))
    );
    assert_eq!(
        payload.pointer("/response_body/choices/1/message/content"),
        Some(&json!("Normal model response"))
    );
    assert_eq!(
        payload.pointer("/response_body/usage/input_tokens"),
        Some(&json!(3))
    );
    assert_eq!(
        payload.pointer("/response_body/usage/output_tokens"),
        Some(&json!(2))
    );
    let serialized = payload.to_string();
    for secret in [
        "request-credential-token-1234",
        "body-credential-token-5678",
        "query-credential-token-9012",
        "upstream-private-password",
        "upstream-auth-secret",
        "upstream-api-key-secret",
        "upstream-access-token",
        "direct-response-secret",
    ] {
        assert!(!serialized.contains(secret), "leaked {secret}");
    }
}

#[test]
fn redacts_sensitive_provider_query_headers() {
    let headers = BTreeMap::from([
        ("cookie".to_string(), "sso=secret".to_string()),
        (
            "authorization".to_string(),
            "Bearer secret-token".to_string(),
        ),
        ("x-goog-api-key".to_string(), "secret".to_string()),
        ("content-type".to_string(), "application/json".to_string()),
        (
            "x-codeium-csrf-token".to_string(),
            "csrf-secret".to_string(),
        ),
    ]);

    let redacted = redacted_provider_query_headers(&headers);

    assert_eq!(
        redacted.get("cookie").map(String::as_str),
        Some("[REDACTED]")
    );
    assert_eq!(
        redacted.get("authorization").map(String::as_str),
        Some("[REDACTED]")
    );
    assert_eq!(
        redacted.get("x-goog-api-key").map(String::as_str),
        Some("[REDACTED]")
    );
    assert_eq!(
        redacted.get("x-codeium-csrf-token").map(String::as_str),
        Some("[REDACTED]")
    );
    assert_eq!(
        redacted.get("content-type").map(String::as_str),
        Some("application/json")
    );
}

#[test]
fn redacts_sensitive_provider_query_request_body_fields() {
    let body = json!({
        "metadata": {
            "apiKey": "devin-session-token$secret",
            "ideName": "windsurf"
        },
        "messages": [{"role": "user", "content": "hello"}],
        "stream": true
    });

    let redacted = redacted_provider_query_value(&body);

    assert_eq!(
        redacted.pointer("/metadata/apiKey"),
        Some(&json!("[REDACTED]"))
    );
    assert_eq!(
        redacted.pointer("/metadata/ideName"),
        Some(&json!("windsurf"))
    );
    assert_eq!(redacted.pointer("/stream"), Some(&json!(true)));
}

#[test]
fn keeps_non_secret_token_count_fields_visible() {
    let body = json!({
        "maxTokens": 64,
        "usage": {
            "inputTokens": 10,
            "outputTokens": 2,
            "accessToken": "secret"
        }
    });

    let redacted = redacted_provider_query_value(&body);

    assert_eq!(redacted.pointer("/maxTokens"), Some(&json!(64)));
    assert_eq!(redacted.pointer("/usage/inputTokens"), Some(&json!(10)));
    assert_eq!(redacted.pointer("/usage/outputTokens"), Some(&json!(2)));
    assert_eq!(
        redacted.pointer("/usage/accessToken"),
        Some(&json!("[REDACTED]"))
    );
}
