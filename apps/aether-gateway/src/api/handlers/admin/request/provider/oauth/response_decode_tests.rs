use std::io::Cursor;

use super::{
    admin_provider_oauth_state_secret_purpose, decode_admin_provider_oauth_batch_task,
    decode_admin_provider_oauth_device_session, decode_admin_provider_oauth_state,
    project_kiro_device_oidc_response, read_admin_provider_oauth_decoder_with_limit,
};
use crate::{data::GatewayDataState, AppState};
use aether_crypto::DEVELOPMENT_ENCRYPTION_KEY;
use aether_data_runtime::repository::provider_oauth::{
    provider_oauth_batch_task_secret_purpose, provider_oauth_device_session_secret_purpose,
    StoredAdminProviderOAuthDeviceSession, StoredAdminProviderOAuthState,
};
use axum::http::StatusCode;
use serde_json::json;

#[test]
fn admin_oauth_decoder_accepts_exact_limit_and_rejects_limit_plus_one() {
    let mut exact = Cursor::new(vec![b'x'; 8]);
    assert_eq!(
        read_admin_provider_oauth_decoder_with_limit(&mut exact, 8),
        Some(vec![b'x'; 8])
    );

    let mut oversized = Cursor::new(vec![b'x'; 9]);
    assert!(read_admin_provider_oauth_decoder_with_limit(&mut oversized, 8).is_none());
}

#[test]
fn admin_provider_oauth_state_ciphertext_is_bound_to_its_nonce() {
    let app = AppState::new()
        .expect("test state should build")
        .with_data_state_for_tests(
            GatewayDataState::disabled().with_encryption_key_for_tests(DEVELOPMENT_ENCRYPTION_KEY),
        );
    let admin = super::AdminAppState::new(&app);
    let record = StoredAdminProviderOAuthState {
        nonce: "a".repeat(64),
        key_id: "key-1".to_string(),
        provider_id: "provider-1".to_string(),
        provider_type: "codex".to_string(),
        pkce_verifier: Some("verifier".to_string()),
        expected_encrypted_auth_config: None,
        initiated_by_user_id: "admin-1".to_string(),
        initiated_by_session_id: Some("session-1".to_string()),
        initiated_by_management_token_id: None,
        created_at: aether_admin::provider::state::current_unix_secs(),
    };
    let plaintext = serde_json::to_string(&record).expect("state should serialize");
    let sealed = crate::api::handlers::shared::seal_runtime_secret_payload(
        &app,
        &admin_provider_oauth_state_secret_purpose(&record.nonce),
        &plaintext,
    )
    .expect("state should seal");

    assert_eq!(
        decode_admin_provider_oauth_state(&admin, &record.nonce, &sealed)
            .expect("matching state should open"),
        record
    );
    assert!(matches!(
        decode_admin_provider_oauth_state(&admin, &"b".repeat(64), &sealed),
        Err(crate::GatewayError::Client {
            status: StatusCode::BAD_REQUEST,
            ..
        })
    ));
    assert!(matches!(
        decode_admin_provider_oauth_state(&admin, &record.nonce, "damaged-ciphertext"),
        Err(crate::GatewayError::Client {
            status: StatusCode::BAD_REQUEST,
            ..
        })
    ));
}

#[test]
fn admin_provider_oauth_device_session_ciphertext_is_bound_to_session_and_principal() {
    let app = AppState::new()
        .expect("test state should build")
        .with_data_state_for_tests(
            GatewayDataState::disabled().with_encryption_key_for_tests(DEVELOPMENT_ENCRYPTION_KEY),
        );
    let admin = super::AdminAppState::new(&app);
    let now = aether_admin::provider::state::current_unix_secs();
    let record = StoredAdminProviderOAuthDeviceSession {
        session_id: "session-123".to_string(),
        provider_id: "provider-1".to_string(),
        initiated_by_user_id: "admin-1".to_string(),
        initiated_by_session_id: Some("admin-session-1".to_string()),
        initiated_by_management_token_id: None,
        region: "us-east-1".to_string(),
        client_id: "client-1".to_string(),
        client_secret: "secret-1".to_string(),
        device_code: "device-code-1".to_string(),
        auth_type: Some("idc".to_string()),
        social_provider: None,
        code_verifier: None,
        redirect_uri: None,
        machine_id: None,
        interval: 5,
        expires_at_unix_secs: now.saturating_add(600),
        status: "pending".to_string(),
        proxy_node_id: None,
        created_at_unix_ms: now,
        key_id: None,
        email: None,
        replaced: false,
        error_msg: None,
    };
    let plaintext = serde_json::to_string(&record).expect("device session should serialize");
    let sealed = crate::api::handlers::shared::seal_runtime_secret_payload(
        &app,
        &provider_oauth_device_session_secret_purpose(&record.session_id),
        &plaintext,
    )
    .expect("device session should seal");

    let decoded = decode_admin_provider_oauth_device_session(&admin, &record.session_id, &sealed)
        .expect("matching device session should open");
    assert_eq!(decoded.session_id, record.session_id);
    assert_eq!(decoded.initiated_by_user_id, record.initiated_by_user_id);
    assert_eq!(
        decoded.initiated_by_session_id,
        record.initiated_by_session_id
    );
    assert!(matches!(
        decode_admin_provider_oauth_device_session(&admin, "session-456", &sealed),
        Err(crate::GatewayError::Client {
            status: StatusCode::BAD_REQUEST,
            ..
        })
    ));
    assert!(matches!(
        decode_admin_provider_oauth_device_session(
            &admin,
            &record.session_id,
            "damaged-ciphertext"
        ),
        Err(crate::GatewayError::Client {
            status: StatusCode::BAD_REQUEST,
            ..
        })
    ));

    let mut mismatched = record.clone();
    mismatched.session_id = "session-456".to_string();
    let mismatched_plaintext =
        serde_json::to_string(&mismatched).expect("mismatched session should serialize");
    let mismatched_sealed = crate::api::handlers::shared::seal_runtime_secret_payload(
        &app,
        &provider_oauth_device_session_secret_purpose("session-123"),
        &mismatched_plaintext,
    )
    .expect("mismatched session should seal");
    assert!(matches!(
        decode_admin_provider_oauth_device_session(&admin, "session-123", &mismatched_sealed),
        Err(crate::GatewayError::Client {
            status: StatusCode::BAD_REQUEST,
            ..
        })
    ));
}

#[test]
fn admin_provider_oauth_batch_task_ciphertext_is_bound_to_task_id() {
    let app = AppState::new()
        .expect("test state should build")
        .with_data_state_for_tests(
            GatewayDataState::disabled().with_encryption_key_for_tests(DEVELOPMENT_ENCRYPTION_KEY),
        );
    let admin = super::AdminAppState::new(&app);
    let task = json!({
        "task_id": "task-123",
        "provider_id": "provider-1",
        "provider_type": "codex",
        "status": "processing",
    });
    let plaintext = task.to_string();
    let sealed = crate::api::handlers::shared::seal_runtime_secret_payload(
        &app,
        &provider_oauth_batch_task_secret_purpose("task-123"),
        &plaintext,
    )
    .expect("batch task should seal");

    assert_eq!(
        decode_admin_provider_oauth_batch_task(&admin, "task-123", &sealed)
            .expect("matching batch task should open"),
        task
    );
    assert!(decode_admin_provider_oauth_batch_task(&admin, "task-456", &sealed).is_err());

    let mismatched = json!({
        "task_id": "task-456",
        "provider_id": "provider-1",
        "status": "processing",
    });
    let mismatched_sealed = crate::api::handlers::shared::seal_runtime_secret_payload(
        &app,
        &provider_oauth_batch_task_secret_purpose("task-123"),
        &mismatched.to_string(),
    )
    .expect("mismatched batch task should seal");
    assert!(
        decode_admin_provider_oauth_batch_task(&admin, "task-123", &mismatched_sealed).is_err()
    );
}

#[test]
fn kiro_oidc_error_projection_discards_upstream_free_text() {
    let known = project_kiro_device_oidc_response(
        StatusCode::BAD_REQUEST,
        r#"{
                "error": "authorization_pending",
                "error_description": "Bearer upstream-secret at https://internal.test"
            }"#,
    );
    assert_eq!(
        known,
        json!({"_error": true, "error": "authorization_pending"})
    );

    let unknown = project_kiro_device_oidc_response(
        StatusCode::BAD_REQUEST,
        r#"{
                "error": "Bearer-upstream-secret",
                "error_description": "https://user:password@internal.test"
            }"#,
    );
    assert_eq!(unknown, json!({"_error": true, "error": "upstream_error"}));

    let non_json = project_kiro_device_oidc_response(
        StatusCode::BAD_GATEWAY,
        "Bearer upstream-secret at https://internal.test",
    );
    assert_eq!(non_json, json!({"_error": true, "error": "upstream_error"}));

    let exposed = format!("{known}{unknown}{non_json}");
    for secret in ["upstream-secret", "password", "internal.test", "Bearer"] {
        assert!(!exposed.contains(secret));
    }
}
