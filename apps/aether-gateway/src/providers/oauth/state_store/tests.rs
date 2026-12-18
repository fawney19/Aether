use super::{
    decode_identity_oauth_state, identity_oauth_state_secret_purpose, StoredIdentityOAuthState,
};
use crate::{data::GatewayDataState, AppState};
use aether_crypto::DEVELOPMENT_ENCRYPTION_KEY;

fn state_with_encryption_key() -> AppState {
    AppState::new()
        .expect("test state should build")
        .with_data_state_for_tests(
            GatewayDataState::disabled().with_encryption_key_for_tests(DEVELOPMENT_ENCRYPTION_KEY),
        )
}

#[test]
fn identity_oauth_state_ciphertext_is_bound_to_its_nonce() {
    let state = state_with_encryption_key();
    let record = StoredIdentityOAuthState::login(
        "linuxdo",
        "device-1",
        Some("pkce-verifier".to_string()),
        Some("a".repeat(64)),
    );
    let plaintext = serde_json::to_string(&record).expect("state should serialize");
    let sealed = crate::api::handlers::shared::seal_runtime_secret_payload(
        &state,
        &identity_oauth_state_secret_purpose(&record.nonce),
        &plaintext,
    )
    .expect("state should seal");

    assert_eq!(
        decode_identity_oauth_state(&state, &record.nonce, &sealed)
            .expect("matching state should open"),
        record
    );
    assert!(decode_identity_oauth_state(&state, &"b".repeat(64), &sealed).is_err());
}

#[test]
fn identity_oauth_state_debug_redacts_authorization_material() {
    let record = StoredIdentityOAuthState::login(
        "linuxdo",
        "debug-secret-device",
        Some("debug-secret-pkce".to_string()),
        Some("debug-secret-binding-hash".to_string()),
    );
    let nonce = record.nonce.clone();
    let rendered = format!("{record:?}");

    for secret in [
        nonce.as_str(),
        "debug-secret-device",
        "debug-secret-pkce",
        "debug-secret-binding-hash",
    ] {
        assert!(!rendered.contains(secret), "Debug output leaked {secret}");
    }
    assert!(rendered.contains("[REDACTED]"));
    assert!(rendered.contains("linuxdo"));
}

#[test]
fn identity_oauth_state_accepts_valid_legacy_ciphertext_during_ttl_window() {
    let state = state_with_encryption_key();
    let record = StoredIdentityOAuthState::login(
        "linuxdo",
        "device-1",
        Some("pkce-verifier".to_string()),
        Some("a".repeat(64)),
    );
    let plaintext = serde_json::to_string(&record).expect("state should serialize");
    let sealed = crate::api::handlers::shared::seal_runtime_secret_payload(
        &state,
        super::IDENTITY_OAUTH_STATE_SECRET_PURPOSE,
        &plaintext,
    )
    .expect("legacy state should seal");

    assert_eq!(
        decode_identity_oauth_state(&state, &record.nonce, &sealed)
            .expect("valid legacy state should open"),
        record
    );
    assert!(decode_identity_oauth_state(&state, &"b".repeat(64), &sealed).is_err());
}

#[test]
fn identity_oauth_state_rejects_mode_field_confusion() {
    let state = state_with_encryption_key();
    let mut record = StoredIdentityOAuthState::login(
        "linuxdo",
        "device-1",
        Some("pkce-verifier".to_string()),
        Some("a".repeat(64)),
    );
    record.bind_user_id = Some("unexpected-user".to_string());
    let plaintext = serde_json::to_string(&record).expect("state should serialize");
    let sealed = crate::api::handlers::shared::seal_runtime_secret_payload(
        &state,
        &identity_oauth_state_secret_purpose(&record.nonce),
        &plaintext,
    )
    .expect("state should seal");

    assert!(decode_identity_oauth_state(&state, &record.nonce, &sealed).is_err());
}
