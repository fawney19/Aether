use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};

use aether_crypto::{encrypt_python_fernet_plaintext, DEVELOPMENT_ENCRYPTION_KEY};
use aether_data_runtime::repository::proxy_nodes::{
    InMemoryProxyNodeRepository, ProxyNodeManualCreateMutation, ProxyNodeManualUpdateMutation,
    ProxyNodeReadRepository, ProxyNodeRegistrationMutation, ProxyNodeWriteRepository,
    StoredProxyNode,
};
use aether_provider_transport::snapshot::{
    GatewayProviderTransportEndpoint, GatewayProviderTransportKey,
    GatewayProviderTransportProvider, GatewayProviderTransportSnapshot,
};
use serde_json::json;
use tokio::sync::Barrier;

use super::{
    decrypt_or_migrate_proxy_tunnel_psk, open_proxy_node_secret_v2_with_encryption_key,
    proxy_node_bound_secret_purpose, proxy_node_secret_is_v2, proxy_url_with_node_auth,
    seal_proxy_node_secret_v2_with_encryption_key, PROXY_NODE_PASSWORD_FIELD,
    PROXY_NODE_PASSWORD_LEGACY_SECRET_PURPOSE, PROXY_NODE_PASSWORD_SCOPE, PROXY_TUNNEL_PSK_FIELD,
    PROXY_TUNNEL_PSK_LEGACY_SECRET_PURPOSE, PROXY_TUNNEL_PSK_SCOPE,
    PROXY_UNAVAILABLE_REASON_EXTRA_KEY,
};
use crate::api::handlers::shared::seal_runtime_secret_payload_with_encryption_key;
use crate::{data::GatewayDataState, AppState};

const VALID_TUNNEL_PSK: &str = "BwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwc=";
const ROTATED_TUNNEL_PSK: &str = "CAgICAgICAgICAgICAgICAgICAgICAgICAgICAgICAg=";

#[test]
fn proxy_node_bound_secret_purpose_has_unambiguous_component_lengths() {
    assert_ne!(
        proxy_node_bound_secret_purpose("a", "bc", "node"),
        proxy_node_bound_secret_purpose("ab", "c", "node"),
    );
    assert_ne!(
        proxy_node_bound_secret_purpose("scope", "field", "a\0b"),
        proxy_node_bound_secret_purpose("scope", "field\0a", "b"),
    );
}

#[test]
fn proxy_url_with_node_auth_omits_empty_password_separator() {
    assert_eq!(
        proxy_url_with_node_auth("socks5://proxy.example:1080", Some("alice"), None).as_deref(),
        Some("socks5://alice@proxy.example:1080")
    );
    assert_eq!(
        proxy_url_with_node_auth("http://proxy.example:8080", None, None).as_deref(),
        Some("http://proxy.example:8080/")
    );
    assert_eq!(
        proxy_url_with_node_auth("http://proxy.example:8080", None, Some("secret")).as_deref(),
        Some("http://:secret@proxy.example:8080/")
    );
}

#[tokio::test]
async fn manual_proxy_credentials_fail_closed_when_url_cannot_accept_auth() {
    let mut malformed = sample_manual_node("manual-malformed-auth-url");
    malformed.proxy_url = Some("not a proxy url".to_string());
    malformed.proxy_username = Some("alice".to_string());

    let mut unsupported = sample_manual_node("manual-unsupported-auth-url");
    unsupported.proxy_url = Some("mailto:proxy@example.com".to_string());
    unsupported.proxy_username = Some("alice".to_string());

    let mut password_only = sample_manual_node("manual-password-only");
    password_only.proxy_username = None;
    password_only.proxy_password = Some("legacy-password".to_string());

    let repository = Arc::new(InMemoryProxyNodeRepository::seed([
        malformed,
        unsupported,
        password_only,
    ]));
    let state = AppState::new()
        .expect("state should build")
        .with_data_state_for_tests(
            GatewayDataState::with_proxy_node_repository_for_tests(repository)
                .with_encryption_key_for_tests(DEVELOPMENT_ENCRYPTION_KEY),
        );

    for node_id in ["manual-malformed-auth-url", "manual-unsupported-auth-url"] {
        assert!(
            state
                .resolve_proxy_node_snapshot(Some(node_id))
                .await
                .is_none(),
            "configured credentials must not fall back to an unauthenticated URL: {node_id}"
        );
    }
    let password_only = state
        .resolve_proxy_node_snapshot(Some("manual-password-only"))
        .await
        .expect("legacy password-only proxy should remain usable");
    assert_eq!(
        password_only.url.as_deref(),
        Some("http://:legacy-password@proxy.example:8080/")
    );
}

#[tokio::test]
async fn manual_proxy_password_is_encrypted_before_repository_write() {
    let repository = Arc::new(InMemoryProxyNodeRepository::default());
    let state = AppState::new()
        .expect("state should build")
        .with_data_state_for_tests(
            GatewayDataState::with_proxy_node_repository_for_tests(Arc::clone(&repository))
                .with_encryption_key_for_tests(DEVELOPMENT_ENCRYPTION_KEY),
        );

    let created = state
        .create_manual_proxy_node(&ProxyNodeManualCreateMutation {
            node_id: None,
            name: "manual-proxy".to_string(),
            ip: "127.0.0.1".to_string(),
            port: 8080,
            region: None,
            proxy_url: "http://proxy.example:8080".to_string(),
            proxy_username: Some("alice".to_string()),
            proxy_password: Some("manual-password-marker".to_string()),
            registered_by: None,
        })
        .await
        .expect("manual proxy create should succeed")
        .expect("manual proxy should be stored");
    let stored = repository
        .find_proxy_node(&created.id)
        .await
        .expect("stored proxy should read")
        .expect("stored proxy should exist")
        .proxy_password
        .expect("stored proxy password should exist");

    assert!(proxy_node_secret_is_v2(&stored));
    assert!(!stored.contains("manual-password-marker"));
    assert_eq!(
        state
            .decrypt_proxy_node_password(&created.id)
            .await
            .expect("stored password should decrypt")
            .as_deref(),
        Some("manual-password-marker")
    );
}

#[tokio::test]
async fn manual_proxy_duplicate_node_id_fails_without_overwriting_bound_password() {
    let repository = Arc::new(InMemoryProxyNodeRepository::default());
    let state = AppState::new()
        .expect("state should build")
        .with_data_state_for_tests(
            GatewayDataState::with_proxy_node_repository_for_tests(Arc::clone(&repository))
                .with_encryption_key_for_tests(DEVELOPMENT_ENCRYPTION_KEY),
        );
    let mut first = sample_manual_create_mutation(
        "manual-duplicate-first",
        "127.0.0.41",
        8141,
        "first-password",
    );
    first.node_id = Some("fixed-manual-node-id".to_string());
    let created = state
        .create_manual_proxy_node(&first)
        .await
        .expect("first proxy should create")
        .expect("first proxy should persist");
    assert_eq!(created.id, "fixed-manual-node-id");

    let mut duplicate = sample_manual_create_mutation(
        "manual-duplicate-second",
        "127.0.0.42",
        8142,
        "replacement-password",
    );
    duplicate.node_id = Some("fixed-manual-node-id".to_string());
    assert!(state.create_manual_proxy_node(&duplicate).await.is_err());
    assert_eq!(
        state
            .decrypt_proxy_node_password("fixed-manual-node-id")
            .await
            .expect("original password should remain readable")
            .as_deref(),
        Some("first-password")
    );
    let nodes = repository
        .list_proxy_nodes()
        .await
        .expect("repository should list");
    assert_eq!(nodes.len(), 1);
    assert_eq!(nodes[0].name, "manual-duplicate-first");
}

#[tokio::test]
async fn administrator_password_rotation_wins_legacy_migration_race() {
    let mut node = sample_manual_node("manual-race");
    node.proxy_password = Some("legacy-password".to_string());
    let repository = Arc::new(InMemoryProxyNodeRepository::seed([node]));
    let state = AppState::new()
        .expect("state should build")
        .with_data_state_for_tests(
            GatewayDataState::with_proxy_node_repository_for_tests(Arc::clone(&repository))
                .with_encryption_key_for_tests(DEVELOPMENT_ENCRYPTION_KEY),
        );
    let reached_compare = Arc::new(Barrier::new(2));
    let resume_compare = Arc::new(Barrier::new(2));
    let first_compare = Arc::new(AtomicBool::new(true));

    let migration = state.decrypt_proxy_node_password_with_before_compare("manual-race", {
        let reached_compare = Arc::clone(&reached_compare);
        let resume_compare = Arc::clone(&resume_compare);
        let first_compare = Arc::clone(&first_compare);
        move || {
            let reached_compare = Arc::clone(&reached_compare);
            let resume_compare = Arc::clone(&resume_compare);
            let first_compare = Arc::clone(&first_compare);
            async move {
                if first_compare.swap(false, Ordering::SeqCst) {
                    reached_compare.wait().await;
                    resume_compare.wait().await;
                }
            }
        }
    });
    let rotation = async {
        reached_compare.wait().await;
        state
            .update_manual_proxy_node(&ProxyNodeManualUpdateMutation {
                node_id: "manual-race".to_string(),
                name: None,
                ip: None,
                port: None,
                region: None,
                proxy_url: None,
                proxy_username: None,
                proxy_password: Some("rotated-password".to_string()),
            })
            .await
            .expect("administrator rotation should persist")
            .expect("manual proxy should exist");
        resume_compare.wait().await;
    };

    let (migrated, ()) = tokio::join!(migration, rotation);
    assert_eq!(
        migrated
            .expect("migration should retry the rotated value")
            .as_deref(),
        Some("rotated-password")
    );
    let stored = repository
        .find_proxy_node("manual-race")
        .await
        .expect("stored proxy should read")
        .expect("stored proxy should exist")
        .proxy_password
        .expect("stored password should exist");
    assert!(proxy_node_secret_is_v2(&stored));
    assert!(!stored.contains("legacy-password"));
}

#[tokio::test]
async fn damaged_proxy_password_ciphertext_fails_closed() {
    let mut node = sample_manual_node("manual-damaged");
    node.proxy_password = Some("aether-runtime-secret-v1:not-a-fernet-token".to_string());
    let repository = Arc::new(InMemoryProxyNodeRepository::seed([node]));
    let state = AppState::new()
        .expect("state should build")
        .with_data_state_for_tests(
            GatewayDataState::with_proxy_node_repository_for_tests(repository)
                .with_encryption_key_for_tests(DEVELOPMENT_ENCRYPTION_KEY),
        );

    assert!(state
        .decrypt_proxy_node_password("manual-damaged")
        .await
        .is_err());
    assert!(state
        .resolve_proxy_node_snapshot(Some("manual-damaged"))
        .await
        .is_none());
}

#[tokio::test]
async fn proxy_node_password_v2_rejects_cross_node_and_cross_field_copy() {
    let repository = Arc::new(InMemoryProxyNodeRepository::default());
    let state = AppState::new()
        .expect("state should build")
        .with_data_state_for_tests(
            GatewayDataState::with_proxy_node_repository_for_tests(Arc::clone(&repository))
                .with_encryption_key_for_tests(DEVELOPMENT_ENCRYPTION_KEY),
        );
    let first = state
        .create_manual_proxy_node(&sample_manual_create_mutation(
            "manual-bound-first",
            "127.0.0.11",
            8111,
            "first-password",
        ))
        .await
        .expect("first proxy should create")
        .expect("first proxy should exist");
    let second = state
        .create_manual_proxy_node(&sample_manual_create_mutation(
            "manual-bound-second",
            "127.0.0.12",
            8112,
            "second-password",
        ))
        .await
        .expect("second proxy should create")
        .expect("second proxy should exist");
    let first_ciphertext = repository
        .find_proxy_node(&first.id)
        .await
        .expect("first proxy should read")
        .and_then(|node| node.proxy_password)
        .expect("first ciphertext should exist");
    let second_ciphertext = repository
        .find_proxy_node(&second.id)
        .await
        .expect("second proxy should read")
        .and_then(|node| node.proxy_password)
        .expect("second ciphertext should exist");

    assert!(proxy_node_secret_is_v2(&first_ciphertext));
    assert!(open_proxy_node_secret_v2_with_encryption_key(
        Some(DEVELOPMENT_ENCRYPTION_KEY),
        PROXY_TUNNEL_PSK_SCOPE,
        PROXY_TUNNEL_PSK_FIELD,
        &first.id,
        &first_ciphertext,
    )
    .is_none());
    assert!(repository
        .compare_and_set_proxy_password(&second.id, &second_ciphertext, &first_ciphertext)
        .await
        .expect("ciphertext copy should persist for the adversarial fixture"));
    assert_eq!(
        state
            .decrypt_proxy_node_password(&first.id)
            .await
            .expect("original ciphertext should open")
            .as_deref(),
        Some("first-password")
    );
    assert!(state.decrypt_proxy_node_password(&second.id).await.is_err());
}

#[tokio::test]
async fn proxy_node_password_legacy_runtime_envelope_migrates_to_bound_v2() {
    let legacy = seal_runtime_secret_payload_with_encryption_key(
        Some(DEVELOPMENT_ENCRYPTION_KEY),
        PROXY_NODE_PASSWORD_LEGACY_SECRET_PURPOSE,
        "legacy-runtime-password",
    )
    .expect("legacy password should seal");
    let mut node = sample_manual_node("manual-runtime-legacy");
    node.proxy_password = Some(legacy);
    let repository = Arc::new(InMemoryProxyNodeRepository::seed([node]));
    let state = AppState::new()
        .expect("state should build")
        .with_data_state_for_tests(
            GatewayDataState::with_proxy_node_repository_for_tests(Arc::clone(&repository))
                .with_encryption_key_for_tests(DEVELOPMENT_ENCRYPTION_KEY),
        );

    assert_eq!(
        state
            .decrypt_proxy_node_password("manual-runtime-legacy")
            .await
            .expect("legacy password should migrate")
            .as_deref(),
        Some("legacy-runtime-password")
    );
    let migrated = repository
        .find_proxy_node("manual-runtime-legacy")
        .await
        .expect("migrated proxy should read")
        .and_then(|node| node.proxy_password)
        .expect("migrated password should exist");
    assert!(proxy_node_secret_is_v2(&migrated));
}

#[tokio::test]
async fn tunnel_psk_registration_and_legacy_migration_store_only_ciphertext() {
    let repository = Arc::new(InMemoryProxyNodeRepository::default());
    let data = GatewayDataState::with_proxy_node_repository_for_tests(Arc::clone(&repository))
        .with_encryption_key_for_tests(DEVELOPMENT_ENCRYPTION_KEY);
    let state = AppState::new()
        .expect("state should build")
        .with_data_state_for_tests(data.clone());
    let registered = state
        .register_proxy_node(&ProxyNodeRegistrationMutation {
            node_id: None,
            name: "tunnel-new".to_string(),
            ip: "127.0.0.1".to_string(),
            port: 0,
            region: None,
            heartbeat_interval: 30,
            active_connections: None,
            total_requests: None,
            avg_latency_ms: None,
            hardware_info: None,
            estimated_max_concurrency: None,
            proxy_metadata: Some(json!({
                "tunnel_security": {
                    "mode": "non_tls_required",
                    "encryption_key": VALID_TUNNEL_PSK,
                }
            })),
            proxy_version: None,
            registered_by: None,
            tunnel_mode: true,
        })
        .await
        .expect("tunnel registration should succeed")
        .expect("tunnel should be stored");
    let stored = repository
        .find_proxy_node(&registered.id)
        .await
        .expect("stored tunnel should read")
        .expect("stored tunnel should exist")
        .proxy_metadata
        .expect("stored tunnel metadata should exist");
    assert!(stored.pointer("/tunnel_security/encryption_key").is_none());
    let ciphertext = stored
        .pointer("/tunnel_security/encryption_key_encrypted")
        .and_then(serde_json::Value::as_str)
        .expect("encrypted tunnel key should exist");
    assert!(!ciphertext.contains(VALID_TUNNEL_PSK));
    assert_eq!(
        open_proxy_node_secret_v2_with_encryption_key(
            Some(DEVELOPMENT_ENCRYPTION_KEY),
            PROXY_TUNNEL_PSK_SCOPE,
            PROXY_TUNNEL_PSK_FIELD,
            &registered.id,
            ciphertext,
        )
        .as_deref(),
        Some(VALID_TUNNEL_PSK)
    );

    let mut legacy = sample_tunnel_node("tunnel-legacy");
    legacy.proxy_metadata = Some(json!({
        "version": "1.0.0",
        "tunnel_security": {
            "mode": "non_tls_required",
            "encryption_key": VALID_TUNNEL_PSK,
        }
    }));
    let legacy_repository = Arc::new(InMemoryProxyNodeRepository::seed([legacy]));
    let legacy_data =
        GatewayDataState::with_proxy_node_repository_for_tests(Arc::clone(&legacy_repository))
            .with_encryption_key_for_tests(DEVELOPMENT_ENCRYPTION_KEY);
    assert_eq!(
        decrypt_or_migrate_proxy_tunnel_psk(&legacy_data, "tunnel-legacy")
            .await
            .expect("legacy tunnel key should migrate")
            .as_deref(),
        Some(VALID_TUNNEL_PSK)
    );
    let migrated = legacy_repository
        .find_proxy_node("tunnel-legacy")
        .await
        .expect("migrated tunnel should read")
        .expect("migrated tunnel should exist")
        .proxy_metadata
        .expect("migrated metadata should exist");
    assert!(migrated
        .pointer("/tunnel_security/encryption_key")
        .is_none());
    assert!(migrated
        .pointer("/tunnel_security/encryption_key_encrypted")
        .and_then(serde_json::Value::as_str)
        .is_some_and(proxy_node_secret_is_v2));
}

#[tokio::test]
async fn damaged_tunnel_psk_ciphertext_fails_closed() {
    let mut node = sample_tunnel_node("tunnel-damaged");
    node.proxy_metadata = Some(json!({
        "tunnel_security": {
            "mode": "non_tls_required",
            "encryption_key_encrypted": "aether-runtime-secret-v1:not-a-fernet-token",
        }
    }));
    let repository = Arc::new(InMemoryProxyNodeRepository::seed([node]));
    let data = GatewayDataState::with_proxy_node_repository_for_tests(repository)
        .with_encryption_key_for_tests(DEVELOPMENT_ENCRYPTION_KEY);

    assert!(decrypt_or_migrate_proxy_tunnel_psk(&data, "tunnel-damaged")
        .await
        .is_err());
}

#[tokio::test]
async fn proxy_tunnel_psk_v2_rejects_cross_node_and_cross_field_copy() {
    let first_ciphertext = seal_proxy_node_secret_v2_with_encryption_key(
        Some(DEVELOPMENT_ENCRYPTION_KEY),
        PROXY_TUNNEL_PSK_SCOPE,
        PROXY_TUNNEL_PSK_FIELD,
        "tunnel-bound-first",
        VALID_TUNNEL_PSK,
    )
    .expect("first tunnel key should seal");
    let mut first = sample_tunnel_node("tunnel-bound-first");
    first.proxy_metadata = Some(json!({
        "tunnel_security": {
            "mode": "non_tls_required",
            "encryption_key_encrypted": first_ciphertext,
        }
    }));
    let mut second = sample_tunnel_node("tunnel-bound-second");
    second.proxy_metadata = first.proxy_metadata.clone();
    let repository = Arc::new(InMemoryProxyNodeRepository::seed([first, second]));
    let data = GatewayDataState::with_proxy_node_repository_for_tests(repository)
        .with_encryption_key_for_tests(DEVELOPMENT_ENCRYPTION_KEY);

    assert_eq!(
        decrypt_or_migrate_proxy_tunnel_psk(&data, "tunnel-bound-first")
            .await
            .expect("original tunnel key should open")
            .as_deref(),
        Some(VALID_TUNNEL_PSK)
    );
    assert!(
        decrypt_or_migrate_proxy_tunnel_psk(&data, "tunnel-bound-second")
            .await
            .is_err()
    );
    let copied = data
        .find_proxy_node("tunnel-bound-first")
        .await
        .expect("first tunnel should read")
        .and_then(|node| node.proxy_metadata)
        .and_then(|metadata| {
            metadata
                .pointer("/tunnel_security/encryption_key_encrypted")
                .and_then(serde_json::Value::as_str)
                .map(ToOwned::to_owned)
        })
        .expect("tunnel ciphertext should exist");
    assert!(open_proxy_node_secret_v2_with_encryption_key(
        Some(DEVELOPMENT_ENCRYPTION_KEY),
        PROXY_NODE_PASSWORD_SCOPE,
        PROXY_NODE_PASSWORD_FIELD,
        "tunnel-bound-first",
        &copied,
    )
    .is_none());
}

#[tokio::test]
async fn wrong_binding_v2_tunnel_psk_never_falls_back_to_legacy_plaintext() {
    let wrong_binding = seal_proxy_node_secret_v2_with_encryption_key(
        Some(DEVELOPMENT_ENCRYPTION_KEY),
        PROXY_TUNNEL_PSK_SCOPE,
        PROXY_TUNNEL_PSK_FIELD,
        "different-node",
        VALID_TUNNEL_PSK,
    )
    .expect("wrong-binding fixture should seal");
    let mut node = sample_tunnel_node("tunnel-no-v2-fallback");
    node.proxy_metadata = Some(json!({
        "tunnel_security": {
            "mode": "non_tls_required",
            "encryption_key_encrypted": wrong_binding,
            "encryption_key": VALID_TUNNEL_PSK,
        }
    }));
    let repository = Arc::new(InMemoryProxyNodeRepository::seed([node]));
    let data = GatewayDataState::with_proxy_node_repository_for_tests(repository)
        .with_encryption_key_for_tests(DEVELOPMENT_ENCRYPTION_KEY);

    assert!(
        decrypt_or_migrate_proxy_tunnel_psk(&data, "tunnel-no-v2-fallback")
            .await
            .is_err()
    );
}

#[tokio::test]
async fn proxy_tunnel_psk_legacy_runtime_envelope_migrates_to_bound_v2() {
    let legacy = seal_runtime_secret_payload_with_encryption_key(
        Some(DEVELOPMENT_ENCRYPTION_KEY),
        PROXY_TUNNEL_PSK_LEGACY_SECRET_PURPOSE,
        VALID_TUNNEL_PSK,
    )
    .expect("legacy tunnel key should seal");
    let mut node = sample_tunnel_node("tunnel-runtime-legacy");
    node.proxy_metadata = Some(json!({
        "tunnel_security": {
            "mode": "non_tls_required",
            "encryption_key_encrypted": legacy,
        }
    }));
    let repository = Arc::new(InMemoryProxyNodeRepository::seed([node]));
    let data = GatewayDataState::with_proxy_node_repository_for_tests(Arc::clone(&repository))
        .with_encryption_key_for_tests(DEVELOPMENT_ENCRYPTION_KEY);

    assert_eq!(
        decrypt_or_migrate_proxy_tunnel_psk(&data, "tunnel-runtime-legacy")
            .await
            .expect("legacy tunnel key should migrate")
            .as_deref(),
        Some(VALID_TUNNEL_PSK)
    );
    let migrated = repository
        .find_proxy_node("tunnel-runtime-legacy")
        .await
        .expect("migrated tunnel should read")
        .and_then(|node| node.proxy_metadata)
        .and_then(|metadata| {
            metadata
                .pointer("/tunnel_security/encryption_key_encrypted")
                .and_then(serde_json::Value::as_str)
                .map(ToOwned::to_owned)
        })
        .expect("migrated tunnel ciphertext should exist");
    assert!(proxy_node_secret_is_v2(&migrated));
}

#[tokio::test]
async fn incoming_proxy_node_ciphertext_is_rejected_before_repository_write() {
    let repository = Arc::new(InMemoryProxyNodeRepository::default());
    let state = AppState::new()
        .expect("state should build")
        .with_data_state_for_tests(
            GatewayDataState::with_proxy_node_repository_for_tests(Arc::clone(&repository))
                .with_encryption_key_for_tests(DEVELOPMENT_ENCRYPTION_KEY),
        );
    let password_ciphertext = seal_proxy_node_secret_v2_with_encryption_key(
        Some(DEVELOPMENT_ENCRYPTION_KEY),
        PROXY_NODE_PASSWORD_SCOPE,
        PROXY_NODE_PASSWORD_FIELD,
        "attacker-selected-id",
        "copied-password",
    )
    .expect("password fixture should seal");
    assert!(state
        .create_manual_proxy_node(&sample_manual_create_mutation(
            "manual-ciphertext-input",
            "127.0.0.21",
            8121,
            &password_ciphertext,
        ))
        .await
        .is_err());
    let legacy_runtime_ciphertext = seal_runtime_secret_payload_with_encryption_key(
        Some(DEVELOPMENT_ENCRYPTION_KEY),
        PROXY_NODE_PASSWORD_LEGACY_SECRET_PURPOSE,
        "legacy-copied-password",
    )
    .expect("legacy password fixture should seal");
    let fernet_ciphertext =
        encrypt_python_fernet_plaintext(DEVELOPMENT_ENCRYPTION_KEY, "fernet-copied-password")
            .expect("fernet password fixture should seal");
    for (name, ip, port, ciphertext) in [
        (
            "manual-v1-ciphertext-input",
            "127.0.0.23",
            8123,
            legacy_runtime_ciphertext.as_str(),
        ),
        (
            "manual-fernet-ciphertext-input",
            "127.0.0.24",
            8124,
            fernet_ciphertext.as_str(),
        ),
    ] {
        assert!(state
            .create_manual_proxy_node(&sample_manual_create_mutation(name, ip, port, ciphertext,))
            .await
            .is_err());
    }

    let tunnel_ciphertext = seal_proxy_node_secret_v2_with_encryption_key(
        Some(DEVELOPMENT_ENCRYPTION_KEY),
        PROXY_TUNNEL_PSK_SCOPE,
        PROXY_TUNNEL_PSK_FIELD,
        "attacker-selected-id",
        VALID_TUNNEL_PSK,
    )
    .expect("tunnel fixture should seal");
    assert!(state
        .register_proxy_node(&sample_tunnel_registration_mutation(
            "tunnel-ciphertext-input",
            "127.0.0.22",
            8122,
            &tunnel_ciphertext,
        ))
        .await
        .is_err());
    assert!(repository
        .list_proxy_nodes()
        .await
        .expect("repository should list")
        .is_empty());
}

#[tokio::test]
async fn tunnel_reregistration_keeps_node_identity_and_rebinds_rotated_psk() {
    let repository = Arc::new(InMemoryProxyNodeRepository::default());
    let data = GatewayDataState::with_proxy_node_repository_for_tests(Arc::clone(&repository))
        .with_encryption_key_for_tests(DEVELOPMENT_ENCRYPTION_KEY);
    let state = AppState::new()
        .expect("state should build")
        .with_data_state_for_tests(data.clone());
    let first = state
        .register_proxy_node(&sample_tunnel_registration_mutation(
            "tunnel-stable-first",
            "127.0.0.31",
            8131,
            VALID_TUNNEL_PSK,
        ))
        .await
        .expect("first registration should succeed")
        .expect("first registration should persist");
    let rotated = state
        .register_proxy_node(&sample_tunnel_registration_mutation(
            "tunnel-stable-rotated",
            "127.0.0.31",
            8131,
            ROTATED_TUNNEL_PSK,
        ))
        .await
        .expect("rotated registration should succeed")
        .expect("rotated registration should persist");

    assert_eq!(rotated.id, first.id);
    assert_eq!(
        decrypt_or_migrate_proxy_tunnel_psk(&data, &first.id)
            .await
            .expect("rotated key should open")
            .as_deref(),
        Some(ROTATED_TUNNEL_PSK)
    );
}

#[tokio::test]
async fn resolve_proxy_node_snapshot_rejects_unroutable_tunnel_node() {
    let repository = Arc::new(InMemoryProxyNodeRepository::seed(vec![sample_tunnel_node(
        "proxy-node-stale",
    )]));
    let state = AppState::new()
        .expect("state should build")
        .with_data_state_for_tests(GatewayDataState::with_proxy_node_repository_for_tests(
            repository,
        ));

    let snapshot = state
        .resolve_proxy_node_snapshot(Some("proxy-node-stale"))
        .await;

    assert_eq!(snapshot, None);
}

#[tokio::test]
async fn resolve_proxy_node_snapshot_keeps_tunnel_node_with_owner_hint() {
    let node = sample_tunnel_node("proxy-node-owned");
    let tunnel_generation = node.tunnel_generation.clone();
    let repository = Arc::new(InMemoryProxyNodeRepository::seed(vec![node]));
    let state = AppState::new()
        .expect("state should build")
        .with_data_state_for_tests(
            GatewayDataState::with_proxy_node_repository_for_tests(repository)
                .with_system_config_values_for_tests(vec![(
                    "tunnel.attachments.proxy-node-owned".to_string(),
                    json!({
                        "gateway_instance_id": "gateway-owner",
                        "relay_base_url": "http://gateway-owner.internal",
                        "tunnel_generation": tunnel_generation,
                        "conn_count": 1,
                        "observed_at_unix_secs": 4_102_444_800u64,
                    }),
                )]),
        );

    let snapshot = state
        .resolve_proxy_node_snapshot(Some("proxy-node-owned"))
        .await
        .expect("owned tunnel snapshot should resolve");

    assert_eq!(snapshot.mode.as_deref(), Some("tunnel"));
    assert_eq!(snapshot.node_id.as_deref(), Some("proxy-node-owned"));
    assert_eq!(
        snapshot
            .extra
            .as_ref()
            .and_then(|extra| extra.get("tunnel_base_url"))
            .and_then(serde_json::Value::as_str),
        Some("http://gateway-owner.internal")
    );
}

#[tokio::test]
async fn resolve_configured_proxy_snapshot_blocks_unroutable_stored_tunnel_reference() {
    let repository = Arc::new(InMemoryProxyNodeRepository::seed(vec![sample_tunnel_node(
        "proxy-node-stale",
    )]));
    let state = AppState::new()
        .expect("state should build")
        .with_data_state_for_tests(GatewayDataState::with_proxy_node_repository_for_tests(
            repository,
        ));

    let snapshot = state
        .resolve_configured_proxy_snapshot_with_tunnel_affinity(Some(&json!({
            "node_id": "proxy-node-stale",
            "enabled": true,
        })))
        .await
        .expect("explicit unavailable proxy must remain represented");

    assert_eq!(snapshot.enabled, Some(true));
    assert_eq!(snapshot.mode.as_deref(), Some("unavailable"));
    assert!(snapshot.url.is_none());
    assert_eq!(
        snapshot
            .extra
            .as_ref()
            .and_then(|extra| extra.get(PROXY_UNAVAILABLE_REASON_EXTRA_KEY))
            .and_then(serde_json::Value::as_str),
        Some("configured_proxy_node_unavailable")
    );
}

#[tokio::test]
async fn explicit_stored_node_does_not_fall_back_to_inline_url_when_unroutable() {
    let repository = Arc::new(InMemoryProxyNodeRepository::seed(vec![sample_tunnel_node(
        "proxy-node-stale",
    )]));
    let state = AppState::new()
        .expect("state should build")
        .with_data_state_for_tests(GatewayDataState::with_proxy_node_repository_for_tests(
            repository,
        ));

    let snapshot = state
        .resolve_configured_proxy_snapshot_with_tunnel_affinity(Some(&json!({
            "node_id": "proxy-node-stale",
            "url": "http://proxy.example:8080",
            "enabled": true,
        })))
        .await
        .expect("explicit unavailable proxy must remain represented");

    assert_eq!(snapshot.mode.as_deref(), Some("unavailable"));
    assert!(snapshot.node_id.is_none());
    assert!(snapshot.url.is_none());
}

#[tokio::test]
async fn malformed_explicit_inline_proxy_remains_fail_closed() {
    let state = AppState::new().expect("state should build");
    let snapshot = state
        .resolve_configured_proxy_snapshot_with_tunnel_affinity(Some(&json!({
            "enabled": true,
            "url": "   ",
        })))
        .await
        .expect("malformed explicit proxy must remain represented");

    assert_eq!(snapshot.mode.as_deref(), Some("unavailable"));
    assert!(snapshot.url.is_none());
}

#[tokio::test]
async fn inline_proxy_credentials_are_injected_without_copying_them_to_extra() {
    let state = AppState::new().expect("state should build");
    let snapshot = state
        .resolve_configured_proxy_snapshot_with_tunnel_affinity(Some(&json!({
            "enabled": true,
            "url": "http://proxy.example:8080",
            "username": " alice ",
            "password": " p:ss ",
            "region": "test",
        })))
        .await
        .expect("authenticated inline proxy should resolve");

    assert_eq!(
        snapshot.url.as_deref(),
        Some("http://%20alice%20:%20p%3Ass%20@proxy.example:8080/")
    );
    assert_eq!(snapshot.extra, Some(json!({"region": "test"})));
}

#[tokio::test]
async fn unavailable_key_proxy_blocks_endpoint_and_provider_fallbacks() {
    let repository = Arc::new(InMemoryProxyNodeRepository::seed([sample_tunnel_node(
        "proxy-node-stale",
    )]));
    let state = AppState::new()
        .expect("state should build")
        .with_data_state_for_tests(GatewayDataState::with_proxy_node_repository_for_tests(
            repository,
        ));
    let transport = sample_transport(
        Some(json!({"enabled": true, "node_id": "proxy-node-stale"})),
        Some(json!({"enabled": true, "url": "http://endpoint-proxy:8080"})),
        Some(json!({"enabled": true, "url": "http://provider-proxy:8080"})),
    );

    let snapshot = state
        .resolve_transport_proxy_snapshot_with_tunnel_affinity(&transport)
        .await
        .expect("unavailable key proxy must block fallback");
    assert_eq!(snapshot.mode.as_deref(), Some("unavailable"));
    assert!(snapshot.url.is_none());
    assert_eq!(
        state
            .resolve_transport_proxy_source_with_tunnel_affinity(&transport)
            .await,
        Some("key")
    );

    let transport = sample_transport(
        Some(json!({"enabled": false, "node_id": "proxy-node-stale"})),
        Some(json!({"enabled": true, "url": "http://endpoint-proxy:8080"})),
        None,
    );
    let snapshot = state
        .resolve_transport_proxy_snapshot_with_tunnel_affinity(&transport)
        .await
        .expect("disabled key proxy should allow endpoint resolution");
    assert_eq!(snapshot.url.as_deref(), Some("http://endpoint-proxy:8080/"));
}

#[tokio::test]
async fn unavailable_system_proxy_node_does_not_become_direct_transport() {
    let state = AppState::new()
        .expect("state should build")
        .with_data_state_for_tests(
            GatewayDataState::disabled().with_system_config_values_for_tests([(
                "system_proxy_node_id".to_string(),
                json!("missing-system-proxy"),
            )]),
        );

    let snapshot = state
        .resolve_system_proxy_snapshot()
        .await
        .expect("configured unavailable system proxy must remain represented");
    assert_eq!(snapshot.mode.as_deref(), Some("unavailable"));
    assert!(snapshot.url.is_none());
}

fn sample_manual_create_mutation(
    name: &str,
    ip: &str,
    port: i32,
    password: &str,
) -> ProxyNodeManualCreateMutation {
    ProxyNodeManualCreateMutation {
        node_id: None,
        name: name.to_string(),
        ip: ip.to_string(),
        port,
        region: None,
        proxy_url: "http://proxy.example:8080".to_string(),
        proxy_username: Some("alice".to_string()),
        proxy_password: Some(password.to_string()),
        registered_by: None,
    }
}

fn sample_tunnel_registration_mutation(
    name: &str,
    ip: &str,
    port: i32,
    psk: &str,
) -> ProxyNodeRegistrationMutation {
    ProxyNodeRegistrationMutation {
        node_id: None,
        name: name.to_string(),
        ip: ip.to_string(),
        port,
        region: None,
        heartbeat_interval: 30,
        active_connections: None,
        total_requests: None,
        avg_latency_ms: None,
        hardware_info: None,
        estimated_max_concurrency: None,
        proxy_metadata: Some(json!({
            "tunnel_security": {
                "mode": "non_tls_required",
                "encryption_key": psk,
            }
        })),
        proxy_version: None,
        registered_by: None,
        tunnel_mode: true,
    }
}

fn sample_tunnel_node(id: &str) -> StoredProxyNode {
    StoredProxyNode::new(
        id.to_string(),
        id.to_string(),
        "127.0.0.1".to_string(),
        0,
        false,
        "online".to_string(),
        15,
        1,
        0,
        0,
        0,
        0,
        true,
        true,
        1,
    )
    .expect("sample tunnel node should build")
}

fn sample_manual_node(id: &str) -> StoredProxyNode {
    StoredProxyNode::new(
        id.to_string(),
        id.to_string(),
        "127.0.0.1".to_string(),
        8080,
        true,
        "online".to_string(),
        0,
        0,
        0,
        0,
        0,
        0,
        false,
        false,
        0,
    )
    .expect("sample manual node should build")
    .with_manual_proxy_fields(
        Some("http://proxy.example:8080".to_string()),
        Some("alice".to_string()),
        None,
    )
}

fn sample_transport(
    key_proxy: Option<serde_json::Value>,
    endpoint_proxy: Option<serde_json::Value>,
    provider_proxy: Option<serde_json::Value>,
) -> GatewayProviderTransportSnapshot {
    GatewayProviderTransportSnapshot {
        provider: GatewayProviderTransportProvider {
            id: "provider-1".to_string(),
            name: "provider".to_string(),
            provider_type: "openai".to_string(),
            website: None,
            is_active: true,
            keep_priority_on_conversion: false,
            enable_format_conversion: false,
            concurrent_limit: None,
            max_retries: None,
            proxy: provider_proxy,
            request_timeout_secs: None,
            stream_first_byte_timeout_secs: None,
            config: None,
        },
        endpoint: GatewayProviderTransportEndpoint {
            id: "endpoint-1".to_string(),
            provider_id: "provider-1".to_string(),
            api_format: "openai:chat_completions".to_string(),
            api_family: None,
            endpoint_kind: None,
            is_active: true,
            base_url: "https://api.example.test".to_string(),
            header_rules: None,
            body_rules: None,
            max_retries: None,
            custom_path: None,
            config: None,
            format_acceptance_config: None,
            proxy: endpoint_proxy,
        },
        key: GatewayProviderTransportKey {
            id: "key-1".to_string(),
            provider_id: "provider-1".to_string(),
            name: "key".to_string(),
            auth_type: "api_key".to_string(),
            is_active: true,
            api_formats: None,
            auth_type_by_format: None,
            allow_auth_channel_mismatch_formats: None,
            allowed_models: None,
            capabilities: None,
            rate_multipliers: None,
            global_priority_by_format: None,
            expires_at_unix_secs: None,
            proxy: key_proxy,
            fingerprint: None,
            upstream_metadata: None,
            decrypted_api_key: "test-key".to_string(),
            decrypted_auth_config: None,
        },
    }
}
