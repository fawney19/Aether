use super::{
    ensure_codex_credential_generation_rotated, grok_oauth_catalog_key_fingerprint,
    provider_oauth_token_payload_expires_at_unix_secs, rotate_codex_credential_generation,
};
use aether_data_contracts::repository::provider_catalog::StoredProviderCatalogKey;
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine as _};
use serde_json::{json, Value};

fn sample_unsigned_jwt(payload: serde_json::Value) -> String {
    let header = URL_SAFE_NO_PAD.encode(r#"{"alg":"none","typ":"JWT"}"#);
    let payload = URL_SAFE_NO_PAD.encode(payload.to_string());
    format!("{header}.{payload}.sig")
}

#[test]
fn token_payload_expiry_uses_relative_expires_in_aliases() {
    let payload = json!({
        "access_token": "opaque-token",
        "expiresIn": 120,
    });

    assert_eq!(
        provider_oauth_token_payload_expires_at_unix_secs(&payload, 1_000),
        Some(1_120)
    );
}

#[test]
fn token_payload_expiry_uses_absolute_expires_at_aliases() {
    let payload = json!({
        "access_token": "opaque-token",
        "expiresAt": 4_102_444_800u64,
    });

    assert_eq!(
        provider_oauth_token_payload_expires_at_unix_secs(&payload, 1_000),
        Some(4_102_444_800)
    );
}

#[test]
fn token_payload_expiry_falls_back_to_access_token_exp_claim() {
    let access_token = sample_unsigned_jwt(json!({
        "exp": 2_000_000_000u64,
    }));
    let payload = json!({
        "access_token": access_token,
    });

    assert_eq!(
        provider_oauth_token_payload_expires_at_unix_secs(&payload, 1_000),
        Some(2_000_000_000)
    );
}

#[test]
fn grok_oauth_catalog_key_fingerprint_uses_browser_wreq_profile() {
    let auth_config = json!({
        "sso_token": "abc",
        "browser_profile": "chrome-137",
    });
    let auth_config = auth_config.as_object().expect("object");

    let fingerprint = grok_oauth_catalog_key_fingerprint("grok", auth_config)
        .expect("fingerprint should resolve");

    assert_eq!(
        fingerprint["transport_profile"]["profile_id"],
        json!("chrome137")
    );
    assert_eq!(
        fingerprint["transport_profile"]["backend"],
        json!("browser_wreq")
    );
    assert_eq!(
        fingerprint["transport_profile"]["extra"]["browser_profile"],
        json!("chrome137")
    );
}

#[test]
fn grok_oauth_catalog_key_fingerprint_infers_profile_from_user_agent() {
    let auth_config = json!({
        "sso_token": "abc",
        "user_agent": "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/137.0.0.0 Safari/537.36",
    });
    let auth_config = auth_config.as_object().expect("object");

    let fingerprint = grok_oauth_catalog_key_fingerprint("grok", auth_config)
        .expect("fingerprint should resolve");

    assert_eq!(
        fingerprint["transport_profile"]["profile_id"],
        json!("chrome137")
    );
    assert_eq!(
        fingerprint["transport_profile"]["extra"]["browser_profile"],
        json!("chrome137")
    );
}

#[test]
fn grok_oauth_catalog_key_fingerprint_ignores_non_grok_providers() {
    let auth_config = json!({
        "browser_profile": "chrome136",
    });
    let auth_config = auth_config.as_object().expect("object");

    assert!(grok_oauth_catalog_key_fingerprint("openai", auth_config).is_none());
}

#[test]
fn codex_credential_rotation_replaces_quota_namespace_and_preserves_unrelated_state() {
    let mut key = StoredProviderCatalogKey::new(
        "key".to_string(),
        "provider".to_string(),
        "Codex".to_string(),
        "oauth".to_string(),
        None,
        true,
    )
    .expect("key should build");
    key.upstream_metadata = Some(json!({
        "codex": {
            "credential_generation": "old-generation",
            "primary_used_percent": 75.0,
        },
        "unrelated": {"preserved": true},
    }));
    key.status_snapshot = Some(json!({
        "oauth": {"status": "valid"},
        "quota": {"used_ratio": 0.75},
    }));

    rotate_codex_credential_generation(&mut key, "codex");

    let codex = key
        .upstream_metadata
        .as_ref()
        .and_then(|metadata| metadata.get("codex"))
        .and_then(Value::as_object)
        .expect("codex namespace should exist");
    assert_eq!(codex.len(), 1);
    assert_ne!(
        codex
            .get(aether_admin::provider::quota::CODEX_CREDENTIAL_GENERATION_KEY)
            .and_then(Value::as_str),
        Some("old-generation")
    );
    assert_eq!(
        key.upstream_metadata
            .as_ref()
            .and_then(|metadata| metadata.pointer("/unrelated/preserved")),
        Some(&json!(true))
    );
    assert_eq!(
        key.status_snapshot
            .as_ref()
            .and_then(|snapshot| snapshot.get("quota")),
        Some(&Value::Null)
    );
    assert_eq!(
        key.status_snapshot
            .as_ref()
            .and_then(|snapshot| snapshot.pointer("/oauth/status")),
        Some(&json!("valid"))
    );
}

#[test]
fn codex_credential_rotation_ensure_does_not_rotate_twice_in_one_write() {
    let mut key = StoredProviderCatalogKey::new(
        "key".to_string(),
        "provider".to_string(),
        "Codex".to_string(),
        "oauth".to_string(),
        None,
        true,
    )
    .expect("key should build");
    key.upstream_metadata = Some(json!({
        "codex": {"credential_generation": "generation-before-write"}
    }));

    rotate_codex_credential_generation(&mut key, "codex");
    let builder_generation = key
        .upstream_metadata
        .as_ref()
        .and_then(|metadata| metadata.pointer("/codex/credential_generation"))
        .and_then(Value::as_str)
        .expect("builder should rotate the generation")
        .to_string();

    ensure_codex_credential_generation_rotated(&mut key, "codex", Some("generation-before-write"));

    assert_eq!(
        key.upstream_metadata
            .as_ref()
            .and_then(|metadata| metadata.pointer("/codex/credential_generation"))
            .and_then(Value::as_str),
        Some(builder_generation.as_str())
    );
}
