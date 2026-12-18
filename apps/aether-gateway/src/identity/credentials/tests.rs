use super::{
    build_auth_context_cache_key, extract_request_credentials, extract_requested_model,
    GatewayCredentialCarrier, GatewayPrimaryCredential, GatewayTrustedAdminHeaders,
    GatewayTrustedAuthHeaders,
};
use crate::api::control::GatewayControlDecision;
use axum::body::Bytes;
use axum::http::{self, Uri};

fn uri(path: &str) -> Uri {
    path.parse().expect("uri should parse")
}

#[test]
fn extract_requested_model_reads_zstd_encoded_json_body() {
    let decision = GatewayControlDecision::synthetic(
        "/v1/responses",
        Some("ai_public".to_string()),
        Some("openai".to_string()),
        Some("responses".to_string()),
        Some("openai:responses".to_string()),
    );
    let mut headers = http::HeaderMap::new();
    headers.insert(
        http::header::CONTENT_TYPE,
        http::HeaderValue::from_static("application/json"),
    );
    headers.insert(
        http::header::CONTENT_ENCODING,
        http::HeaderValue::from_static("zstd"),
    );
    let encoded = zstd::stream::encode_all(br#"{"model":"gpt-5.4","input":"hello"}"#.as_slice(), 0)
        .expect("zstd body should encode");

    let requested_model = extract_requested_model(
        &decision,
        &uri("/v1/responses"),
        &headers,
        &Bytes::from(encoded),
    );

    assert_eq!(requested_model.as_deref(), Some("gpt-5.4"));
}

#[test]
fn extract_requested_model_handles_gemini_generation_and_operation_paths() {
    let generation_decision = GatewayControlDecision::synthetic(
        "/v1beta/models/gemini-2.5-pro:generateContent",
        Some("ai_public".to_string()),
        Some("gemini".to_string()),
        Some("generate_content".to_string()),
        Some("gemini:generate_content".to_string()),
    );
    let operation_decision = GatewayControlDecision::synthetic(
        "/v1beta/models/veo-3/operations/task-123:cancel",
        Some("ai_public".to_string()),
        Some("gemini".to_string()),
        Some("video".to_string()),
        Some("gemini:video".to_string()),
    );
    let headers = http::HeaderMap::new();

    assert_eq!(
        extract_requested_model(
            &generation_decision,
            &uri("/v1beta/models/gemini-2.5-pro:generateContent"),
            &headers,
            &Bytes::new(),
        )
        .as_deref(),
        Some("gemini-2.5-pro")
    );
    assert_eq!(
        extract_requested_model(
            &operation_decision,
            &uri("/v1beta/models/veo-3/operations/task-123:cancel"),
            &headers,
            &Bytes::new(),
        )
        .as_deref(),
        Some("veo-3")
    );
}

#[test]
fn selects_openai_bearer_as_provider_api_key() {
    let mut headers = http::HeaderMap::new();
    headers.insert(
        http::header::AUTHORIZATION,
        "Bearer sk-openai".parse().unwrap(),
    );

    let extracted =
        extract_request_credentials(&headers, &uri("/v1/chat/completions"), "openai:chat");
    assert_eq!(
        extracted.primary,
        Some(GatewayPrimaryCredential::ProviderApiKey {
            raw: "sk-openai".to_string(),
            carrier: GatewayCredentialCarrier::AuthorizationBearer,
        })
    );
}

#[test]
fn rejects_duplicate_or_combined_authorization_credentials() {
    let mut duplicate = http::HeaderMap::new();
    duplicate.append(
        http::header::AUTHORIZATION,
        "Bearer first-token".parse().unwrap(),
    );
    duplicate.append(
        http::header::AUTHORIZATION,
        "Bearer second-token".parse().unwrap(),
    );
    let extracted =
        extract_request_credentials(&duplicate, &uri("/api/admin/system"), "admin:operational");
    assert!(extracted.bundle.authorization_bearer.is_none());
    assert!(extracted.primary.is_none());

    let mut combined = http::HeaderMap::new();
    combined.insert(
        http::header::AUTHORIZATION,
        "Bearer first-token, Bearer second-token".parse().unwrap(),
    );
    let extracted =
        extract_request_credentials(&combined, &uri("/api/admin/system"), "admin:operational");
    assert!(extracted.bundle.authorization_bearer.is_none());
    assert!(extracted.primary.is_none());
}

#[test]
fn selects_codex_live_bearer_as_provider_api_key() {
    let mut headers = http::HeaderMap::new();
    headers.insert(
        http::header::AUTHORIZATION,
        "Bearer sk-codex-live".parse().unwrap(),
    );

    let extracted =
        extract_request_credentials(&headers, &uri("/v1/live?model=gpt-live"), "codex:live");
    assert_eq!(
        extracted.primary,
        Some(GatewayPrimaryCredential::ProviderApiKey {
            raw: "sk-codex-live".to_string(),
            carrier: GatewayCredentialCarrier::AuthorizationBearer,
        })
    );
}

#[test]
fn prefers_claude_chat_x_api_key_over_bearer() {
    let mut headers = http::HeaderMap::new();
    headers.insert(
        http::header::AUTHORIZATION,
        "Bearer cli-token".parse().unwrap(),
    );
    headers.insert("x-api-key", "claude-key".parse().unwrap());

    let extracted = extract_request_credentials(&headers, &uri("/v1/messages"), "claude:messages");
    assert_eq!(
        extracted.primary,
        Some(GatewayPrimaryCredential::ProviderApiKey {
            raw: "claude-key".to_string(),
            carrier: GatewayCredentialCarrier::XApiKey,
        })
    );
}

#[test]
fn selects_claude_cli_bearer_as_provider_api_key() {
    let mut headers = http::HeaderMap::new();
    headers.insert(
        http::header::AUTHORIZATION,
        "Bearer cli-token".parse().unwrap(),
    );

    let extracted = extract_request_credentials(&headers, &uri("/v1/messages"), "claude:messages");
    assert_eq!(
        extracted.primary,
        Some(GatewayPrimaryCredential::ProviderApiKey {
            raw: "cli-token".to_string(),
            carrier: GatewayCredentialCarrier::AuthorizationBearer,
        })
    );
}

#[test]
fn prefers_antigravity_aether_api_key_over_google_bearer() {
    let mut headers = http::HeaderMap::new();
    headers.insert(
        http::header::AUTHORIZATION,
        "Bearer google-oauth-access-token".parse().unwrap(),
    );
    headers.insert("x-api-key", "sk-aether-antigravity".parse().unwrap());

    let extracted = extract_request_credentials(
        &headers,
        &uri("/v1internal:streamGenerateContent?alt=sse"),
        "antigravity:v1internal",
    );
    assert_eq!(
        extracted.primary,
        Some(GatewayPrimaryCredential::ProviderApiKey {
            raw: "sk-aether-antigravity".to_string(),
            carrier: GatewayCredentialCarrier::XApiKey,
        })
    );
}

#[test]
fn prefers_gemini_query_key_over_header_key() {
    let mut headers = http::HeaderMap::new();
    headers.insert("x-goog-api-key", "gemini-header".parse().unwrap());

    let extracted = extract_request_credentials(
        &headers,
        &uri("/v1beta/models?key=gemini-query"),
        "gemini:generate_content",
    );
    assert_eq!(
        extracted.primary,
        Some(GatewayPrimaryCredential::ProviderApiKey {
            raw: "gemini-query".to_string(),
            carrier: GatewayCredentialCarrier::QueryKey,
        })
    );
}

#[test]
fn extracts_cookie_as_fallback_credential() {
    let mut headers = http::HeaderMap::new();
    headers.insert(http::header::COOKIE, "session=abc123".parse().unwrap());

    let extracted =
        extract_request_credentials(&headers, &uri("/v1/chat/completions"), "internal:session");
    assert_eq!(
        extracted.primary,
        Some(GatewayPrimaryCredential::CookieHeader {
            raw: "session=abc123".to_string(),
            carrier: GatewayCredentialCarrier::CookieHeader,
        })
    );
}

#[test]
fn cache_key_hashes_cookie_header_instead_of_retaining_session_secret() {
    let mut headers = http::HeaderMap::new();
    headers.insert(http::header::COOKIE, "session=abc123".parse().unwrap());

    let cache_key =
        build_auth_context_cache_key(&headers, &uri("/v1/chat/completions"), "internal:session")
            .expect("cache key should exist");
    assert!(cache_key.starts_with("auth-context:sha256:"));
    assert!(!cache_key.contains("session=abc123"));
}

#[test]
fn cache_key_includes_trusted_auth_headers() {
    let mut first_headers = http::HeaderMap::new();
    first_headers.insert(
        crate::api::constants::GATEWAY_HEADER,
        "rust-phase3b".parse().unwrap(),
    );
    first_headers.insert(
        crate::api::constants::TRUSTED_AUTH_USER_ID_HEADER,
        "user-1".parse().unwrap(),
    );
    first_headers.insert(
        crate::api::constants::TRUSTED_AUTH_API_KEY_ID_HEADER,
        "key-1".parse().unwrap(),
    );
    first_headers.insert(
        crate::api::constants::TRUSTED_AUTH_BALANCE_HEADER,
        "1.5".parse().unwrap(),
    );
    first_headers.insert(
        crate::api::constants::TRUSTED_AUTH_ACCESS_ALLOWED_HEADER,
        "true".parse().unwrap(),
    );

    let mut second_headers = first_headers.clone();
    second_headers.insert(
        crate::api::constants::TRUSTED_AUTH_USER_ID_HEADER,
        "user-2".parse().unwrap(),
    );
    second_headers.insert(
        crate::api::constants::TRUSTED_AUTH_ACCESS_ALLOWED_HEADER,
        "false".parse().unwrap(),
    );

    let first =
        build_auth_context_cache_key(&first_headers, &uri("/v1/chat/completions"), "openai:chat")
            .expect("trusted cache key should exist");
    let second =
        build_auth_context_cache_key(&second_headers, &uri("/v1/chat/completions"), "openai:chat")
            .expect("trusted cache key should exist");

    assert_ne!(first, second);
    for raw_identity in ["user-1", "key-1", "1.5", "user-2"] {
        assert!(!first.contains(raw_identity));
        assert!(!second.contains(raw_identity));
    }
}

#[test]
fn cache_key_ignores_untrusted_auth_identity_headers() {
    let mut trusted_headers = http::HeaderMap::new();
    trusted_headers.insert(
        crate::api::constants::GATEWAY_HEADER,
        "rust-phase3b".parse().unwrap(),
    );
    trusted_headers.insert(
        crate::api::constants::TRUSTED_AUTH_USER_ID_HEADER,
        "user-1".parse().unwrap(),
    );
    trusted_headers.insert(
        crate::api::constants::TRUSTED_AUTH_API_KEY_ID_HEADER,
        "key-1".parse().unwrap(),
    );

    let mut untrusted_headers = http::HeaderMap::new();
    untrusted_headers.insert(
        crate::api::constants::TRUSTED_AUTH_USER_ID_HEADER,
        "user-1".parse().unwrap(),
    );
    untrusted_headers.insert(
        crate::api::constants::TRUSTED_AUTH_API_KEY_ID_HEADER,
        "key-1".parse().unwrap(),
    );

    let trusted = build_auth_context_cache_key(
        &trusted_headers,
        &uri("/v1/chat/completions"),
        "openai:chat",
    );
    let untrusted = build_auth_context_cache_key(
        &untrusted_headers,
        &uri("/v1/chat/completions"),
        "openai:chat",
    );

    assert!(trusted.is_some());
    assert_eq!(untrusted, None);
}

#[test]
fn extracts_trusted_auth_headers() {
    let mut headers = http::HeaderMap::new();
    headers.insert(
        crate::api::constants::GATEWAY_HEADER,
        "rust-phase3b".parse().unwrap(),
    );
    headers.insert(
        crate::api::constants::TRUSTED_AUTH_USER_ID_HEADER,
        "user-1".parse().unwrap(),
    );
    headers.insert(
        crate::api::constants::TRUSTED_AUTH_API_KEY_ID_HEADER,
        "key-1".parse().unwrap(),
    );
    headers.insert(
        crate::api::constants::TRUSTED_AUTH_BALANCE_HEADER,
        "1.5".parse().unwrap(),
    );
    headers.insert(
        crate::api::constants::TRUSTED_AUTH_ACCESS_ALLOWED_HEADER,
        "true".parse().unwrap(),
    );

    let extracted =
        extract_request_credentials(&headers, &uri("/v1/chat/completions"), "openai:chat");
    assert_eq!(
        extracted.trusted_headers,
        Some(GatewayTrustedAuthHeaders {
            user_id: "user-1".to_string(),
            api_key_id: "key-1".to_string(),
            balance_remaining: Some(1.5),
            access_allowed: Some(true),
        })
    );
    assert_eq!(extracted.trusted_admin_headers, None);
}

#[test]
fn ignores_trusted_auth_headers_without_gateway_marker() {
    let mut headers = http::HeaderMap::new();
    headers.insert(
        crate::api::constants::TRUSTED_AUTH_USER_ID_HEADER,
        "user-1".parse().unwrap(),
    );
    headers.insert(
        crate::api::constants::TRUSTED_AUTH_API_KEY_ID_HEADER,
        "key-1".parse().unwrap(),
    );

    let extracted =
        extract_request_credentials(&headers, &uri("/v1/chat/completions"), "openai:chat");
    assert_eq!(extracted.trusted_headers, None);
}

#[test]
fn extracts_trusted_admin_headers() {
    let mut headers = http::HeaderMap::new();
    headers.insert(
        crate::api::constants::GATEWAY_HEADER,
        "rust-phase3b".parse().unwrap(),
    );
    headers.insert(
        crate::api::constants::TRUSTED_ADMIN_USER_ID_HEADER,
        "admin-user-1".parse().unwrap(),
    );
    headers.insert(
        crate::api::constants::TRUSTED_ADMIN_USER_ROLE_HEADER,
        "admin".parse().unwrap(),
    );
    headers.insert(
        crate::api::constants::TRUSTED_ADMIN_SESSION_ID_HEADER,
        "sess-1".parse().unwrap(),
    );

    let extracted = extract_request_credentials(
        &headers,
        &uri("/api/admin/endpoints/health/api-formats"),
        "admin:endpoints_health",
    );
    assert_eq!(
        extracted.trusted_admin_headers,
        Some(GatewayTrustedAdminHeaders {
            user_id: "admin-user-1".to_string(),
            user_role: "admin".to_string(),
            session_id: Some("sess-1".to_string()),
            management_token_id: None,
        })
    );
}

#[test]
fn extracts_trusted_audit_admin_headers() {
    let mut headers = http::HeaderMap::new();
    headers.insert(
        crate::api::constants::GATEWAY_HEADER,
        "rust-phase3b".parse().unwrap(),
    );
    headers.insert(
        crate::api::constants::TRUSTED_ADMIN_USER_ID_HEADER,
        "audit-admin-1".parse().unwrap(),
    );
    headers.insert(
        crate::api::constants::TRUSTED_ADMIN_USER_ROLE_HEADER,
        "audit_admin".parse().unwrap(),
    );
    headers.insert(
        crate::api::constants::TRUSTED_ADMIN_SESSION_ID_HEADER,
        "sess-audit-1".parse().unwrap(),
    );

    let extracted = extract_request_credentials(
        &headers,
        &uri("/api/admin/endpoints/health/api-formats"),
        "admin:endpoints_health",
    );
    assert_eq!(
        extracted.trusted_admin_headers,
        Some(GatewayTrustedAdminHeaders {
            user_id: "audit-admin-1".to_string(),
            user_role: "audit_admin".to_string(),
            session_id: Some("sess-audit-1".to_string()),
            management_token_id: None,
        })
    );
}

#[test]
fn ignores_trusted_admin_headers_without_gateway_marker() {
    let mut headers = http::HeaderMap::new();
    headers.insert(
        crate::api::constants::TRUSTED_ADMIN_USER_ID_HEADER,
        "admin-user-1".parse().unwrap(),
    );
    headers.insert(
        crate::api::constants::TRUSTED_ADMIN_USER_ROLE_HEADER,
        "admin".parse().unwrap(),
    );
    headers.insert(
        crate::api::constants::TRUSTED_ADMIN_SESSION_ID_HEADER,
        "sess-1".parse().unwrap(),
    );

    let extracted = extract_request_credentials(
        &headers,
        &uri("/api/admin/endpoints/health/api-formats"),
        "admin:endpoints_health",
    );
    assert_eq!(extracted.trusted_admin_headers, None);
}
