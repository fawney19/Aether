use aether_crypto::DEVELOPMENT_ENCRYPTION_KEY;

use super::{open_auth_api_key_secret, seal_auth_api_key_secret, sha256_hex};
use crate::api::handlers::shared::encrypt_catalog_secret_with_fallbacks;
use crate::{data::GatewayDataState, AppState};

fn state_with_encryption_key() -> AppState {
    AppState::new()
        .expect("test state should build")
        .with_data_state_for_tests(
            GatewayDataState::disabled().with_encryption_key_for_tests(DEVELOPMENT_ENCRYPTION_KEY),
        )
}

fn record(
    plaintext: &str,
    user_id: &str,
    api_key_id: &str,
    is_standalone: bool,
    key_encrypted: Option<String>,
) -> aether_data_runtime::repository::auth::StoredAuthApiKeyExportRecord {
    aether_data_runtime::repository::auth::StoredAuthApiKeyExportRecord {
        user_id: user_id.to_string(),
        api_key_id: api_key_id.to_string(),
        key_hash: sha256_hex(plaintext),
        key_encrypted,
        name: None,
        allowed_providers: None,
        allowed_api_formats: None,
        allowed_models: None,
        ip_rules: None,
        rate_limit: None,
        concurrent_limit: None,
        force_capabilities: None,
        feature_settings: None,
        is_active: true,
        expires_at_unix_secs: None,
        auto_delete_on_expiry: false,
        total_requests: 0,
        total_tokens: 0,
        total_cost_usd: 0.0,
        last_used_at_unix_secs: None,
        created_at_unix_secs: None,
        updated_at_unix_secs: None,
        is_standalone,
    }
}

#[test]
fn v2_ciphertext_is_bound_to_owner_record_scope_and_hash() {
    let state = state_with_encryption_key();
    let plaintext = "sk-record-bound-secret";
    let key_hash = sha256_hex(plaintext);
    let ciphertext =
        seal_auth_api_key_secret(&state, "owner-a", "key-a", &key_hash, false, plaintext)
            .expect("API-key secret should seal");
    let source = record(
        plaintext,
        "owner-a",
        "key-a",
        false,
        Some(ciphertext.clone()),
    );
    assert_eq!(
        open_auth_api_key_secret(&state, &source)
            .expect("source record should open")
            .plaintext,
        plaintext
    );

    for mut copied in [
        record(
            plaintext,
            "owner-b",
            "key-a",
            false,
            Some(ciphertext.clone()),
        ),
        record(
            plaintext,
            "owner-a",
            "key-b",
            false,
            Some(ciphertext.clone()),
        ),
        record(
            plaintext,
            "owner-a",
            "key-a",
            true,
            Some(ciphertext.clone()),
        ),
    ] {
        assert!(open_auth_api_key_secret(&state, &copied).is_err());
        copied.key_hash = sha256_hex("different-secret");
        assert!(open_auth_api_key_secret(&state, &copied).is_err());
    }
}

#[test]
fn legacy_ciphertext_requires_matching_record_hash_before_migration() {
    let state = state_with_encryption_key();
    let plaintext = "sk-legacy-record-secret";
    let ciphertext = encrypt_catalog_secret_with_fallbacks(&state, plaintext)
        .expect("legacy secret should encrypt");
    let source = record(
        plaintext,
        "owner-a",
        "key-a",
        false,
        Some(ciphertext.clone()),
    );
    let projection = open_auth_api_key_secret(&state, &source).expect("legacy secret should open");
    assert_eq!(projection.plaintext, plaintext);
    assert!(projection.migration_required);
    assert!(projection
        .protected
        .starts_with("aether-auth-api-key-secret-v2:"));

    let copied = record(
        "another-record-secret",
        "owner-b",
        "key-b",
        false,
        Some(ciphertext),
    );
    assert!(open_auth_api_key_secret(&state, &copied).is_err());
}

#[test]
fn foreign_and_unknown_envelopes_never_fall_back_to_legacy_decryption() {
    let state = state_with_encryption_key();
    for ciphertext in [
        "aether-auth-api-key-secret-v3:unknown",
        "aether-system-config-secret-v2:unknown",
        "plaintext-secret",
    ] {
        let record = record(
            "plaintext-secret",
            "owner-a",
            "key-a",
            false,
            Some(ciphertext.to_string()),
        );
        assert!(open_auth_api_key_secret(&state, &record).is_err());
    }
}
