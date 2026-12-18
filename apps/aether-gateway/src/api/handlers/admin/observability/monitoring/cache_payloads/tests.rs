use super::{
    admin_monitoring_masked_provider_key_prefix, admin_monitoring_masked_user_api_key_prefix,
};
use crate::api::handlers::admin::request::AdminAppState;
use crate::AppState;
use aether_crypto::{encrypt_python_fernet_plaintext, DEVELOPMENT_ENCRYPTION_KEY};
use aether_data_contracts::repository::provider_catalog::StoredProviderCatalogKey;
use sha2::{Digest, Sha256};

#[test]
fn monitoring_labels_agent_identity_instead_of_oauth_token() {
    let app = AppState::new().expect("gateway should build");
    let state = AdminAppState::new(&app);
    let encrypted_placeholder =
        encrypt_python_fernet_plaintext(DEVELOPMENT_ENCRYPTION_KEY, "__placeholder__")
            .expect("placeholder should encrypt");
    let encrypted_auth_config = encrypt_python_fernet_plaintext(
            DEVELOPMENT_ENCRYPTION_KEY,
            r#"{"auth_mode":"agentIdentity","agent_runtime_id":"runtime-1","agent_private_key":"base64-private-key","task_id":"task-1"}"#,
        )
        .expect("auth config should encrypt");
    let key = StoredProviderCatalogKey::new(
        "key-agent".to_string(),
        "provider-codex".to_string(),
        "agent".to_string(),
        "oauth".to_string(),
        None,
        true,
    )
    .expect("key should build")
    .with_transport_fields(
        None,
        encrypted_placeholder,
        Some(encrypted_auth_config),
        None,
        None,
        None,
        None,
        None,
        None,
    )
    .expect("transport should build");

    assert_eq!(
        admin_monitoring_masked_provider_key_prefix(&state, &key, "codex").as_deref(),
        Some("[Agent Identity]")
    );
}

#[test]
fn monitoring_never_exposes_complete_short_credentials() {
    let app = AppState::new().expect("gateway should build");
    let state = AdminAppState::new(&app);
    let plaintext = "short-key";
    let ciphertext = encrypt_python_fernet_plaintext(DEVELOPMENT_ENCRYPTION_KEY, plaintext)
        .expect("secret should encrypt");
    let mut hasher = Sha256::new();
    hasher.update(plaintext.as_bytes());
    let record = aether_data_runtime::repository::auth::StoredAuthApiKeyExportRecord::new(
        "owner-1".to_string(),
        "key-1".to_string(),
        format!("{:x}", hasher.finalize()),
        Some(ciphertext),
        None,
        None,
        None,
        None,
        None,
        None,
        None,
        true,
        None,
        false,
        0,
        0,
        0.0,
        false,
    )
    .expect("API-key record should build");

    let masked = admin_monitoring_masked_user_api_key_prefix(&state, &record)
        .expect("secret should decrypt");
    assert_ne!(masked, plaintext);
    assert!(!masked.contains(plaintext));
}
