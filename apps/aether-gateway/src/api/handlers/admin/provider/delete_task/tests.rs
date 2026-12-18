use super::mapping_preview_masked_catalog_api_key;
use crate::api::handlers::admin::request::AdminAppState;
use crate::AppState;
use aether_crypto::{encrypt_python_fernet_plaintext, DEVELOPMENT_ENCRYPTION_KEY};
use aether_data_contracts::repository::provider_catalog::StoredProviderCatalogKey;

#[test]
fn delete_preview_never_masks_internal_agent_identity_placeholder() {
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
        mapping_preview_masked_catalog_api_key(&state, &key, "codex"),
        "[Agent Identity]"
    );
}
