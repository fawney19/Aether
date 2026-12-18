use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};

use aether_crypto::DEVELOPMENT_ENCRYPTION_KEY;
use aether_data_runtime::repository::oauth_providers::{
    EncryptedSecretUpdate, InMemoryOAuthProviderRepository, OAuthProviderReadRepository,
    OAuthProviderWriteRepository, StoredOAuthProviderConfig, UpsertOAuthProviderConfigRecord,
};

use super::{
    decrypt_or_migrate_identity_oauth_provider_client_secret,
    decrypt_or_migrate_identity_oauth_provider_client_secret_with_before_compare,
    open_identity_oauth_provider_client_secret, seal_identity_oauth_provider_client_secret,
    IDENTITY_OAUTH_CLIENT_SECRET_ENVELOPE_V3,
};
use crate::api::handlers::shared::{
    encrypt_catalog_secret_with_fallbacks, seal_runtime_secret_payload,
};
use crate::{data::GatewayDataState, AppState};

fn state_with_encryption_key() -> AppState {
    AppState::new()
        .expect("test state should build")
        .with_data_state_for_tests(
            GatewayDataState::disabled().with_encryption_key_for_tests(DEVELOPMENT_ENCRYPTION_KEY),
        )
}

fn sample_provider(provider_type: &str, encrypted: &str) -> StoredOAuthProviderConfig {
    let normalized_provider_type = provider_type.trim().to_ascii_lowercase();
    StoredOAuthProviderConfig::new(
        provider_type.to_string(),
        format!("{normalized_provider_type} display"),
        format!("{normalized_provider_type}-client"),
        format!("https://{normalized_provider_type}.example.com/redirect"),
        "https://frontend.example.com/auth/callback".to_string(),
    )
    .expect("provider should build")
    .with_config_fields(
        Some(encrypted.to_string()),
        Some("https://connect.linux.do/oauth2/authorize".to_string()),
        Some("https://connect.linux.do/oauth2/token".to_string()),
        None,
        Some(vec!["openid".to_string()]),
        None,
        None,
        None,
        true,
    )
    .with_timestamps(Some(10), Some(20))
}

fn sample_upsert(
    provider_type: &str,
    encrypted: EncryptedSecretUpdate,
    display_name: &str,
) -> UpsertOAuthProviderConfigRecord {
    UpsertOAuthProviderConfigRecord {
        provider_type: provider_type.to_string(),
        display_name: display_name.to_string(),
        client_id: format!("{provider_type}-client"),
        client_secret_encrypted: encrypted,
        authorization_url_override: Some("https://connect.linux.do/oauth2/authorize".to_string()),
        token_url_override: Some("https://connect.linux.do/oauth2/token".to_string()),
        userinfo_url_override: None,
        scopes: Some(vec!["openid".to_string()]),
        redirect_uri: format!("https://{provider_type}.example.com/redirect"),
        frontend_callback_url: "https://frontend.example.com/auth/callback".to_string(),
        attribute_mapping: None,
        extra_config: None,
        icon_url: None,
        is_enabled: true,
    }
}

fn sample_binding_upsert() -> UpsertOAuthProviderConfigRecord {
    sample_upsert("linuxdo", EncryptedSecretUpdate::Preserve, "Linux.do")
}

#[test]
fn v2_round_trip_binds_normalized_provider_and_rejects_tampering() {
    let state = state_with_encryption_key();
    let record = sample_binding_upsert();
    let sealed = seal_identity_oauth_provider_client_secret(&state, &record, "client-secret")
        .expect("client secret should seal");
    assert!(sealed.starts_with(IDENTITY_OAUTH_CLIENT_SECRET_ENVELOPE_V3));
    let provider = sample_provider(" LinuxDo ", &sealed);
    assert_eq!(
        open_identity_oauth_provider_client_secret(&state, &provider, &sealed)
            .expect("matching provider should open")
            .plaintext,
        "client-secret"
    );
    let wrong_provider = sample_provider("github", &sealed);
    assert!(open_identity_oauth_provider_client_secret(&state, &wrong_provider, &sealed).is_err());

    let mut tampered = sealed.into_bytes();
    let last = tampered
        .last_mut()
        .expect("sealed value should not be empty");
    *last = if *last == b'A' { b'B' } else { b'A' };
    let tampered = String::from_utf8(tampered).expect("ciphertext should remain UTF-8");
    assert!(open_identity_oauth_provider_client_secret(&state, &provider, &tampered).is_err());
}

#[test]
fn reader_rejects_unknown_and_cross_family_aether_envelopes() {
    let state = state_with_encryption_key();
    for stored in [
        "aether-identity-oauth-client-secret-v3:unknown",
        "aether-system-config-secret-v2:foreign",
        "aether-proxy-node-secret-v2:foreign",
        "plaintext-secret",
    ] {
        assert!(
            open_identity_oauth_provider_client_secret(
                &state,
                &sample_provider("linuxdo", stored),
                stored
            )
            .is_err(),
            "unexpectedly accepted {stored}"
        );
    }
    let other_runtime = seal_runtime_secret_payload(&state, "another-purpose", "secret")
        .expect("runtime secret should seal");
    assert!(open_identity_oauth_provider_client_secret(
        &state,
        &sample_provider("linuxdo", &other_runtime),
        &other_runtime,
    )
    .is_err());
    let stripped = other_runtime
        .strip_prefix("aether-runtime-secret-v1:")
        .expect("runtime envelope should contain its Fernet payload");
    assert!(
        open_identity_oauth_provider_client_secret(
            &state,
            &sample_provider("linuxdo", stripped),
            stripped
        )
        .is_err(),
        "stripping a foreign runtime envelope must not turn it into a legacy secret",
    );
}

#[tokio::test]
async fn legacy_fernet_is_migrated_to_record_bound_v2() {
    let bootstrap = state_with_encryption_key();
    let legacy = encrypt_catalog_secret_with_fallbacks(&bootstrap, "legacy-secret")
        .expect("legacy secret should encrypt");
    let provider = sample_provider("linuxdo", &legacy);
    let repository = Arc::new(InMemoryOAuthProviderRepository::seed([provider.clone()]));
    let state = AppState::new()
        .expect("test state should build")
        .with_data_state_for_tests(
            GatewayDataState::with_oauth_provider_repository_for_tests(Arc::clone(&repository))
                .with_encryption_key_for_tests(DEVELOPMENT_ENCRYPTION_KEY),
        );

    assert_eq!(
        decrypt_or_migrate_identity_oauth_provider_client_secret(&state, &provider)
            .await
            .expect("legacy secret should migrate")
            .as_deref(),
        Some("legacy-secret")
    );
    let stored = repository
        .get_oauth_provider_config("linuxdo")
        .await
        .expect("provider should read")
        .expect("provider should exist")
        .client_secret_encrypted
        .expect("secret should remain configured");
    assert!(stored.starts_with(IDENTITY_OAUTH_CLIENT_SECRET_ENVELOPE_V3));
}

#[tokio::test]
async fn migration_cas_miss_rereads_and_preserves_concurrent_non_secret_update() {
    let bootstrap = state_with_encryption_key();
    let legacy_before = encrypt_catalog_secret_with_fallbacks(&bootstrap, "before")
        .expect("legacy secret should encrypt");
    let legacy_after = encrypt_catalog_secret_with_fallbacks(&bootstrap, "after")
        .expect("rotated legacy secret should encrypt");
    let provider = sample_provider("linuxdo", &legacy_before);
    let repository = Arc::new(InMemoryOAuthProviderRepository::seed([provider.clone()]));
    let state = AppState::new()
        .expect("test state should build")
        .with_data_state_for_tests(
            GatewayDataState::with_oauth_provider_repository_for_tests(Arc::clone(&repository))
                .with_encryption_key_for_tests(DEVELOPMENT_ENCRYPTION_KEY),
        );
    let first_compare = Arc::new(AtomicBool::new(true));
    let repository_for_race = Arc::clone(&repository);
    let legacy_after_for_race = legacy_after.clone();

    let plaintext = decrypt_or_migrate_identity_oauth_provider_client_secret_with_before_compare(
        &state,
        &provider,
        move || {
            let first_compare = Arc::clone(&first_compare);
            let repository = Arc::clone(&repository_for_race);
            let legacy_after = legacy_after_for_race.clone();
            async move {
                if first_compare.swap(false, Ordering::SeqCst) {
                    repository
                        .upsert_oauth_provider_config(&sample_upsert(
                            "linuxdo",
                            EncryptedSecretUpdate::Set(legacy_after),
                            "concurrent display",
                        ))
                        .await
                        .expect("concurrent provider update should persist");
                }
            }
        },
    )
    .await
    .expect("migration should retry after CAS miss")
    .expect("secret should remain configured");
    assert_eq!(plaintext, "after");

    let current = repository
        .get_oauth_provider_config("linuxdo")
        .await
        .expect("provider should read")
        .expect("provider should exist");
    assert_eq!(current.display_name, "concurrent display");
    let stored = current
        .client_secret_encrypted
        .expect("secret should remain configured");
    assert!(stored.starts_with(IDENTITY_OAUTH_CLIENT_SECRET_ENVELOPE_V3));
    assert_eq!(
        open_identity_oauth_provider_client_secret(
            &state,
            &repository
                .get_oauth_provider_config("linuxdo")
                .await
                .unwrap()
                .unwrap(),
            &stored
        )
        .expect("migrated secret should open")
        .plaintext,
        "after"
    );
}
