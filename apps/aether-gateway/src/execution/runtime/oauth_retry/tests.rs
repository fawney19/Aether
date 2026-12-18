use super::{
    refresh_oauth_plan_auth_for_retry, status_may_be_oauth_invalid,
    status_proves_access_token_invalid,
};
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use aether_contracts::{ExecutionPlan, RequestBody};
use aether_crypto::{encrypt_python_fernet_plaintext, DEVELOPMENT_ENCRYPTION_KEY};
use aether_data_contracts::repository::provider_catalog::{
    ProviderCatalogKeyAdminCasUpdate, ProviderCatalogKeyOAuthCredentialFence,
    ProviderCatalogReadRepository, ProviderCatalogWriteRepository, StoredProviderCatalogEndpoint,
    StoredProviderCatalogKey, StoredProviderCatalogProvider,
};
use aether_data_runtime::repository::provider_catalog::InMemoryProviderCatalogReadRepository;
use axum::routing::post;
use axum::{extract::Request, Json, Router};
use http::StatusCode;
use serde_json::json;
use tokio::task::JoinHandle;

#[test]
fn recognizes_oauth_invalid_statuses() {
    assert!(status_may_be_oauth_invalid(401, None));
    assert!(status_may_be_oauth_invalid(
        403,
        Some("The security token included in the request is expired")
    ));
    assert!(status_may_be_oauth_invalid(
        403,
        Some("oauth_token_invalid")
    ));
    assert!(!status_may_be_oauth_invalid(403, None));
    assert!(!status_may_be_oauth_invalid(
        403,
        Some(
            r#"{"type":"error","error":{"type":"permission_error","message":"this token is not authorized for the workspace"}}"#
        )
    ));
    assert!(!status_may_be_oauth_invalid(
        403,
        Some(
            r#"{"error":{"type":"permission_error","message":"the authentication token has been invalidated for this workspace"}}"#
        )
    ));
    assert!(status_may_be_oauth_invalid(
        403,
        Some(
            r#"{"type":"error","error":{"type":"authentication_error","message":"credential expired"}}"#
        )
    ));
    assert!(status_may_be_oauth_invalid(
        403,
        Some(r#"{"error":{"type":"oauth_token_invalid","message":"sign in again"}}"#)
    ));
    assert!(status_may_be_oauth_invalid(
        403,
        Some(
            r#"{"error":{"code":"biscuit_baker_service_auth_credential_error_status","message":"Personal access token owner is inactive."}}"#
        )
    ));
    assert!(!status_may_be_oauth_invalid(
        403,
        Some(
            r#"{"error":{"type":"invalid_request_error","message":"Your authentication token has been invalidated. Please try signing in again."}}"#
        )
    ));
    assert!(!status_may_be_oauth_invalid(
        403,
        Some(
            r#"{"error":{"type":"invalid_request_error","message":"invalid request: token budget is invalid"}}"#
        )
    ));
    assert!(!status_may_be_oauth_invalid(403, Some("quota exceeded")));
    assert!(!status_may_be_oauth_invalid(
        403,
        Some("invalid request: max token budget is invalid")
    ));
    assert!(!status_may_be_oauth_invalid(
        403,
        Some("invalid_token_budget")
    ));
    assert!(!status_may_be_oauth_invalid(403, Some("not authorized")));
    assert!(!status_may_be_oauth_invalid(
        403,
        Some("authorization denied")
    ));
    assert!(!status_may_be_oauth_invalid(429, Some("token bucket")));
}

#[test]
fn oauth_retry_failure_log_uses_redacted_error_debug() {
    let error = crate::provider_transport::LocalOAuthRefreshError::TransportMessage {
            provider_type: "kiro",
            message: "request failed for https://user:password@example.test/token?refresh_token=oauth-retry-canary"
                .to_string(),
        };

    // The retry path logs this error with `?error` (Debug), whose contract
    // is to omit dynamic transport details. Keep the assertion here so a
    // future change back to `%error` cannot silently reintroduce leakage.
    let debug = format!("{error:?}");
    assert!(!debug.contains("oauth-retry-canary"));
    assert!(!debug.contains("password"));
    assert!(debug.contains("TransportMessage"));
}

#[test]
fn separates_retry_candidate_from_access_token_invalid_proof() {
    assert!(status_proves_access_token_invalid(401, None));
    assert!(status_proves_access_token_invalid(
        403,
        Some("The security token included in the request is expired")
    ));
    assert!(status_proves_access_token_invalid(
        403,
        Some(
            r#"{"error":{"code":"biscuit_baker_service_auth_credential_error_status","message":"Personal access token owner is inactive."}}"#
        )
    ));
    assert!(!status_proves_access_token_invalid(403, None));
    assert!(!status_proves_access_token_invalid(
        403,
        Some("quota exceeded")
    ));
    assert!(!status_proves_access_token_invalid(
        429,
        Some("token bucket")
    ));
}

#[tokio::test]
async fn retains_codex_key_after_request_proven_terminal_refresh_failure() {
    let token_hits = Arc::new(Mutex::new(0usize));
    let token_hits_clone = Arc::clone(&token_hits);
    let token_server = Router::new().route(
            "/oauth/token",
            post(move |_request: Request| {
                let token_hits_inner = Arc::clone(&token_hits_clone);
                async move {
                    *token_hits_inner.lock().expect("mutex should lock") += 1;
                    (
                        StatusCode::UNAUTHORIZED,
                        Json(json!({
                            "error": {
                                "message": "Your refresh token has already been used to generate a new access token. Please try signing in again.",
                                "type": "invalid_request_error",
                                "code": "refresh_token_reused"
                            }
                        })),
                    )
                }
            }),
        );

    let mut provider = StoredProviderCatalogProvider::new(
        "provider-codex".to_string(),
        "codex".to_string(),
        Some("https://example.com".to_string()),
        "codex".to_string(),
    )
    .expect("provider should build")
    .with_routing_fields(10);
    provider.config = Some(json!({
        "pool_advanced": {
            "auto_remove_banned_keys": true
        }
    }));

    let endpoint = StoredProviderCatalogEndpoint::new(
        "endpoint-codex-cli".to_string(),
        "provider-codex".to_string(),
        "openai:responses".to_string(),
        None,
        None,
        true,
    )
    .expect("endpoint should build")
    .with_transport_fields(
        "https://chatgpt.com/backend-api/codex".to_string(),
        None,
        None,
        None,
        None,
        None,
        None,
        None,
    )
    .expect("endpoint transport should build");

    let encrypted_api_key =
        encrypt_python_fernet_plaintext(DEVELOPMENT_ENCRYPTION_KEY, "stale-codex-token")
            .expect("api key ciphertext should build");
    let mut key = StoredProviderCatalogKey::new(
        "key-codex-oauth-retry".to_string(),
        "provider-codex".to_string(),
        "default".to_string(),
        "oauth".to_string(),
        None,
        true,
    )
    .expect("key should build")
    .with_transport_fields(
        Some(json!(["openai:responses"])),
        encrypted_api_key,
        None,
        None,
        None,
        None,
        None,
        None,
        None,
    )
    .expect("key transport should build");
    key.expires_at_unix_secs = Some(4_102_444_800);
    key.encrypted_auth_config = Some(
            encrypt_python_fernet_plaintext(
                DEVELOPMENT_ENCRYPTION_KEY,
                r#"{"provider_type":"codex","refresh_token":"used-refresh-token","email":"alice@example.com","account_id":"acct-codex-123","plan_type":"plus","expires_at":4102444800}"#,
            )
            .expect("auth config ciphertext should build"),
        );

    let provider_catalog_repository = Arc::new(InMemoryProviderCatalogReadRepository::seed(
        vec![provider],
        vec![endpoint],
        vec![key],
    ));

    let (token_url, token_handle) = start_test_server(token_server).await;
    let oauth_refresh =
        crate::provider_transport::LocalOAuthRefreshCoordinator::with_adapters_for_tests(vec![
            Arc::new(
                crate::provider_transport::oauth_refresh::GenericOAuthRefreshAdapter::default()
                    .with_token_url_for_tests("codex", format!("{token_url}/oauth/token")),
            ),
        ]);
    let state = crate::AppState::new()
        .expect("state should build")
        .with_data_state_for_tests(
            crate::data::GatewayDataState::with_provider_catalog_repository_for_tests(
                provider_catalog_repository.clone(),
            )
            .with_encryption_key_for_tests(DEVELOPMENT_ENCRYPTION_KEY),
        )
        .with_oauth_refresh_coordinator_for_tests(oauth_refresh);

    let mut plan = ExecutionPlan {
        target: Default::default(),
        request_id: "req-oauth-retry".to_string(),
        candidate_id: None,
        provider_name: Some("codex".to_string()),
        provider_id: "provider-codex".to_string(),
        endpoint_id: "endpoint-codex-cli".to_string(),
        key_id: "key-codex-oauth-retry".to_string(),
        method: "POST".to_string(),
        url: "https://chatgpt.com/backend-api/codex/responses".to_string(),
        headers: BTreeMap::from([(
            "authorization".to_string(),
            "Bearer stale-codex-token".to_string(),
        )]),
        content_type: Some("application/json".to_string()),
        content_encoding: None,
        body: RequestBody::from_json(json!({"model": "gpt-5"})),
        stream: false,
        client_api_format: "openai:responses".to_string(),
        provider_api_format: "openai:responses".to_string(),
        model_name: Some("gpt-5".to_string()),
        proxy: None,
        transport_profile: None,
        timeouts: None,
    };

    let retried = refresh_oauth_plan_auth_for_retry(
        &state,
        &mut plan,
        401,
        Some(r#"{"error":"oauth_token_invalid"}"#),
        "trace-oauth-retry",
        None,
        Some(1_000),
        Some("01900000-0000-7000-8000-000000000010"),
    )
    .await;

    assert!(!retried);
    assert_eq!(*token_hits.lock().expect("mutex should lock"), 1);
    let stored_key = provider_catalog_repository
        .list_keys_by_ids(&["key-codex-oauth-retry".to_string()])
        .await
        .expect("keys should read")
        .into_iter()
        .next()
        .expect("request-scoped refresh failure should retain the key");
    let invalid_reason = stored_key
        .oauth_invalid_reason
        .as_deref()
        .expect("combined invalid reason should persist");
    assert!(invalid_reason.contains("[OAUTH_EXPIRED]"));
    assert!(invalid_reason.contains("[REFRESH_FAILED]"));
    assert_eq!(
        stored_key
            .upstream_metadata
            .as_ref()
            .and_then(|metadata| metadata.pointer("/codex/oauth_state_request_id")),
        Some(&json!("01900000-0000-7000-8000-000000000010"))
    );

    token_handle.abort();
}

#[tokio::test]
async fn stale_claude_code_request_reuses_rotated_access_token_without_second_refresh() {
    let refresh_hits = Arc::new(AtomicUsize::new(0));
    let refresh_hits_for_server = Arc::clone(&refresh_hits);
    let token_server = Router::new().route(
        "/oauth/token",
        post(move |_request: Request| {
            let hits = Arc::clone(&refresh_hits_for_server);
            async move {
                hits.fetch_add(1, Ordering::SeqCst);
                Json(json!({
                    "access_token": "fresh-claude-access-token",
                    "refresh_token": "fresh-claude-refresh-token",
                    "expires_in": 3600,
                    "token_type": "Bearer"
                }))
            }
        }),
    );

    let provider = StoredProviderCatalogProvider::new(
        "provider-claude-code".to_string(),
        "Claude Code".to_string(),
        Some("https://api.anthropic.com".to_string()),
        "claude_code".to_string(),
    )
    .expect("provider should build");
    let endpoint = StoredProviderCatalogEndpoint::new(
        "endpoint-claude-code".to_string(),
        "provider-claude-code".to_string(),
        "claude:messages".to_string(),
        None,
        None,
        true,
    )
    .expect("endpoint should build")
    .with_transport_fields(
        "https://api.anthropic.com".to_string(),
        None,
        None,
        None,
        None,
        None,
        None,
        None,
    )
    .expect("endpoint transport should build");
    let encrypted_api_key =
        encrypt_python_fernet_plaintext(DEVELOPMENT_ENCRYPTION_KEY, "stale-claude-access-token")
            .expect("api key ciphertext should build");
    let encrypted_auth_config = encrypt_python_fernet_plaintext(
            DEVELOPMENT_ENCRYPTION_KEY,
            r#"{"provider_type":"claude_code","access_token":"stale-claude-access-token","refresh_token":"stale-claude-refresh-token","expires_at":4102444800}"#,
        )
        .expect("auth config ciphertext should build");
    let mut key = StoredProviderCatalogKey::new(
        "key-claude-code".to_string(),
        "provider-claude-code".to_string(),
        "Claude OAuth".to_string(),
        "oauth".to_string(),
        None,
        true,
    )
    .expect("key should build")
    .with_transport_fields(
        Some(json!(["claude:messages"])),
        encrypted_api_key,
        Some(encrypted_auth_config),
        None,
        None,
        None,
        None,
        None,
        None,
    )
    .expect("key transport should build");
    key.expires_at_unix_secs = Some(4_102_444_800);

    let provider_catalog_repository = Arc::new(InMemoryProviderCatalogReadRepository::seed(
        vec![provider],
        vec![endpoint],
        vec![key],
    ));
    let (token_url, token_handle) = start_test_server(token_server).await;
    let oauth_refresh =
        crate::provider_transport::LocalOAuthRefreshCoordinator::with_adapters_for_tests(vec![
            Arc::new(
                crate::provider_transport::oauth_refresh::GenericOAuthRefreshAdapter::default()
                    .with_token_url_for_tests("claude_code", format!("{token_url}/oauth/token")),
            ),
        ]);
    let state = crate::AppState::new()
        .expect("state should build")
        .with_data_state_for_tests(
            crate::data::GatewayDataState::with_provider_catalog_repository_for_tests(
                provider_catalog_repository.clone(),
            )
            .with_encryption_key_for_tests(DEVELOPMENT_ENCRYPTION_KEY),
        )
        .with_oauth_refresh_coordinator_for_tests(oauth_refresh);
    let stale_transport = state
        .read_provider_transport_snapshot(
            "provider-claude-code",
            "endpoint-claude-code",
            "key-claude-code",
        )
        .await
        .expect("stale transport should load")
        .expect("stale transport should exist");
    let stale_plan = ExecutionPlan {
        target: Default::default(),
        request_id: "req-claude-oauth-fence".to_string(),
        candidate_id: None,
        provider_name: Some("claude_code".to_string()),
        provider_id: "provider-claude-code".to_string(),
        endpoint_id: "endpoint-claude-code".to_string(),
        key_id: "key-claude-code".to_string(),
        method: "POST".to_string(),
        url: "https://api.anthropic.com/v1/messages".to_string(),
        headers: BTreeMap::from([(
            "authorization".to_string(),
            "Bearer stale-claude-access-token".to_string(),
        )]),
        content_type: Some("application/json".to_string()),
        content_encoding: None,
        body: RequestBody::from_json(json!({"model": "claude-sonnet-4-5"})),
        stream: false,
        client_api_format: "claude:messages".to_string(),
        provider_api_format: "claude:messages".to_string(),
        model_name: Some("claude-sonnet-4-5".to_string()),
        proxy: None,
        transport_profile: None,
        timeouts: None,
    };

    let mut first_plan = stale_plan.clone();
    assert!(
        refresh_oauth_plan_auth_for_retry(
            &state,
            &mut first_plan,
            401,
            Some(r#"{"error":"invalid_token"}"#),
            "trace-claude-oauth-fence-first",
            None,
            None,
            None,
        )
        .await
    );
    assert_eq!(
        first_plan.headers.get("authorization").map(String::as_str),
        Some("Bearer fresh-claude-access-token")
    );
    assert_eq!(refresh_hits.load(Ordering::SeqCst), 1);

    let stale_force_result = state
        .force_local_oauth_refresh_entry(&stale_transport)
        .await
        .expect("stale force should reuse the persisted winner")
        .expect("stale force should return the winner entry");
    assert_eq!(
        stale_force_result.auth_header_value,
        "Bearer fresh-claude-access-token"
    );
    assert_eq!(refresh_hits.load(Ordering::SeqCst), 1);

    let mut stale_in_flight_plan = stale_plan;
    assert!(
        refresh_oauth_plan_auth_for_retry(
            &state,
            &mut stale_in_flight_plan,
            401,
            Some(r#"{"error":"invalid_token"}"#),
            "trace-claude-oauth-fence-stale",
            None,
            None,
            None,
        )
        .await
    );
    assert_eq!(
        stale_in_flight_plan
            .headers
            .get("authorization")
            .map(String::as_str),
        Some("Bearer fresh-claude-access-token")
    );
    assert_eq!(refresh_hits.load(Ordering::SeqCst), 1);

    let mut admin_replacement = provider_catalog_repository
        .list_keys_by_ids(&["key-claude-code".to_string()])
        .await
        .expect("Claude key should load")
        .pop()
        .expect("Claude key should exist");
    let expected_admin_replacement = admin_replacement.clone();
    admin_replacement.encrypted_api_key = Some(
        encrypt_python_fernet_plaintext(DEVELOPMENT_ENCRYPTION_KEY, "admin-claude-access-token")
            .expect("admin access token should encrypt"),
    );
    admin_replacement.expires_at_unix_secs = Some(4_102_444_800);
    assert!(provider_catalog_repository
        .compare_and_update_key_admin_state(&ProviderCatalogKeyAdminCasUpdate {
            expected_encrypted_auth_config: expected_admin_replacement
                .encrypted_auth_config
                .clone(),
            expected_credential: ProviderCatalogKeyOAuthCredentialFence {
                encrypted_api_key: expected_admin_replacement.encrypted_api_key.clone(),
                auth_type: expected_admin_replacement.auth_type.clone(),
                provider_id: expected_admin_replacement.provider_id.clone(),
                provider_type: "claude_code".to_string(),
            },
            key: admin_replacement,
            codex_rotation: None,
            reset_oauth_runtime: true,
        })
        .await
        .expect("admin replacement CAS should run"));

    let admin_result = state
        .force_local_oauth_refresh_entry(&stale_transport)
        .await
        .expect("stale force should reuse the admin replacement")
        .expect("admin replacement should resolve");
    assert_eq!(
        admin_result.auth_header_value,
        "Bearer admin-claude-access-token"
    );
    assert_eq!(refresh_hits.load(Ordering::SeqCst), 1);

    token_handle.abort();
}

async fn start_test_server(router: Router) -> (String, JoinHandle<()>) {
    let listener = crate::tests::support::bind_loopback_listener()
        .await
        .expect("test server should bind");
    let addr = listener
        .local_addr()
        .expect("test server address should resolve");
    let handle = tokio::spawn(async move {
        axum::serve(listener, router)
            .await
            .expect("test server should serve");
    });
    (format!("http://{addr}"), handle)
}
