use super::*;
use std::sync::Arc;

use aether_crypto::{encrypt_python_fernet_plaintext, DEVELOPMENT_ENCRYPTION_KEY};
use aether_data_runtime::repository::auth::{
    AuthApiKeyWriteRepository, InMemoryAuthApiKeySnapshotRepository, StoredAuthApiKeyExportRecord,
    StoredAuthApiKeySnapshot,
};

fn test_session(target_cli: InstallTargetCli) -> StoredInstallSession {
    StoredInstallSession {
        install_code: "0123456789abcdef01234567".to_string(),
        api_key_id: "key-1".to_string(),
        api_key_owner_user_id: "user-1".to_string(),
        api_key_is_standalone: false,
        api_key_hash: "hash-key-1".to_string(),
        base_url: "http://localhost:8084".to_string(),
        target_cli,
        target_system: InstallTargetSystem::Linux,
        expires_at_unix_secs: u64::MAX,
    }
}

fn test_tunnel_session() -> StoredTunnelInstallSession {
    StoredTunnelInstallSession {
        install_code: "0123456789abcdef01234567".to_string(),
        aether_url: "https://aether.example".to_string(),
        management_token_snapshot:
            aether_data_runtime::repository::management_tokens::StoredManagementToken::new(
                "token-1".to_string(),
                "admin-1".to_string(),
                "tunnel install token".to_string(),
            )
            .expect("management token should build")
            .with_display_fields(None, Some("ae-test".to_string()), None)
            .with_permissions(Some(json!(["admin:proxy_nodes:write"])))
            .with_runtime_fields(None, None, None, 0, false)
            .with_timestamps(Some(1_700_000_000), Some(1_700_000_000)),
        management_token_user_security_version: 3,
        management_token: "ae-test-token".to_string(),
        node_name: "jp-proxy-01".to_string(),
        tunnel_security: "non_tls_required".to_string(),
        tunnel_encryption_key: "base64-32-bytes".to_string(),
        expires_at_unix_secs: u64::MAX,
    }
}

fn test_user_api_key_snapshot() -> StoredAuthApiKeySnapshot {
    StoredAuthApiKeySnapshot::new(
        "user-1".to_string(),
        "user".to_string(),
        Some("user@example.com".to_string()),
        "user".to_string(),
        "local".to_string(),
        true,
        false,
        None,
        None,
        None,
        "key-1".to_string(),
        Some("Key 1".to_string()),
        true,
        false,
        false,
        None,
        None,
        Some(4_102_444_800),
        None,
        None,
        None,
    )
    .expect("snapshot should build")
}

fn test_user_api_key_export(api_key: &str) -> StoredAuthApiKeyExportRecord {
    StoredAuthApiKeyExportRecord::new(
        "user-1".to_string(),
        "key-1".to_string(),
        sha256_hex(api_key),
        Some(
            encrypt_python_fernet_plaintext(DEVELOPMENT_ENCRYPTION_KEY, api_key)
                .expect("API key should encrypt"),
        ),
        Some("Key 1".to_string()),
        None,
        None,
        None,
        None,
        None,
        None,
        true,
        Some(4_102_444_800),
        false,
        0,
        0,
        0.0,
        false,
    )
    .expect("export record should build")
}

#[test]
fn install_session_runtime_envelope_encrypts_credentials_and_round_trips() {
    let state = AppState::new()
        .expect("state should build")
        .with_data_state_for_tests(
            crate::data::GatewayDataState::disabled()
                .with_encryption_key_for_tests(DEVELOPMENT_ENCRYPTION_KEY),
        );
    let plaintext = serde_json::to_string(&test_session(InstallTargetCli::CodexCli))
        .expect("session should serialize");
    assert!(!plaintext.contains("sk-test"));
    assert!(!plaintext.contains("\"api_key\":"));

    let sealed = seal_install_session(&state, &plaintext)
        .expect("configured state should seal install session");
    assert!(sealed.starts_with(INSTALL_SESSION_ENVELOPE_PREFIX));
    assert_eq!(
        open_install_session(&state, &sealed).as_deref(),
        Some(plaintext.as_str())
    );
}

#[test]
fn install_session_runtime_keys_do_not_retain_bearer_codes() {
    let code = "0123456789abcdef01234567";
    for runtime_key in [
        install_session_runtime_key(code),
        tunnel_install_session_runtime_key(code),
    ] {
        assert!(runtime_key.contains("sha256:"));
        assert!(!runtime_key.contains(code));
    }
}

#[test]
fn tunnel_install_mutation_binds_full_token_and_admin_security_snapshots() {
    let session = test_tunnel_session();
    let mutation = tunnel_install_token_mutation(&session, 1_700_000_100);

    assert_eq!(mutation.expected_token, session.management_token_snapshot);
    assert_eq!(
        mutation.expected_user_security_version,
        session.management_token_user_security_version
    );
    assert_eq!(mutation.token_hash, sha256_hex(&session.management_token));
    assert_eq!(mutation.now_unix_secs, 1_700_000_100);
}

#[tokio::test]
async fn install_session_strong_revalidation_rejects_new_lock_with_stale_cache() {
    let api_key = "sk-test-lock-revalidation";
    let repository = Arc::new(
        InMemoryAuthApiKeySnapshotRepository::seed([(
            Some(sha256_hex(api_key)),
            test_user_api_key_snapshot(),
        )])
        .with_export_records([test_user_api_key_export(api_key)]),
    );
    let state = AppState::new()
        .expect("state should build")
        .with_data_state_for_tests(
            crate::data::GatewayDataState::with_cached_auth_api_key_repository_for_tests(
                Arc::clone(&repository),
            )
            .with_encryption_key_for_tests(DEVELOPMENT_ENCRYPTION_KEY),
        );
    let mut session = test_session(InstallTargetCli::CodexCli);
    session.api_key_hash = sha256_hex(api_key);

    let now_unix_secs = unix_secs_now();
    let cached = state
        .data
        .read_auth_api_key_snapshot("user-1", "key-1", now_unix_secs)
        .await
        .expect("initial snapshot should load")
        .expect("initial snapshot should exist");
    assert!(!cached.api_key_is_locked);
    assert_eq!(
        resolve_current_install_session_api_key(&state, &session, now_unix_secs)
            .await
            .expect("initial strong validation should complete")
            .as_deref(),
        Some(api_key),
    );

    repository
        .set_user_api_key_locked("user-1", "key-1", true)
        .await
        .expect("lock update should succeed");
    let stale = state
        .data
        .read_auth_api_key_snapshot("user-1", "key-1", now_unix_secs)
        .await
        .expect("cached snapshot should load")
        .expect("cached snapshot should exist");
    assert!(
        !stale.api_key_is_locked,
        "test must retain a stale cache entry"
    );

    assert_eq!(
        resolve_current_install_session_api_key(&state, &session, now_unix_secs,)
            .await
            .expect("strong validation should complete"),
        None,
    );
}

#[test]
fn install_session_reader_rejects_legacy_plaintext() {
    let state = AppState::new().expect("state should build");
    let legacy = r#"{"api_key":"legacy-secret"}"#;
    assert!(open_install_session(&state, legacy).is_none());
}

#[test]
fn tunnel_install_path_accepts_shell_and_powershell_codes() {
    let code = "0123456789abcdef01234567";
    assert_eq!(
        tunnel_install_code_from_path(&format!("/install-tunnel/{code}")),
        Some((code.to_string(), false))
    );
    assert_eq!(
        tunnel_install_code_from_path(&format!("/install-tunnel/{code}.ps1")),
        Some((code.to_string(), true))
    );
    assert_eq!(tunnel_install_code_from_path("/install-tunnel/a/b"), None);
    assert_eq!(
        tunnel_install_code_from_path("/install-tunnel/abc123"),
        None
    );
    assert_eq!(
        tunnel_install_code_from_path("/install-tunnel/0123456789ABCDEF01234567"),
        None
    );
}

#[test]
fn public_base_url_rejects_credentials_queries_and_shell_metacharacters() {
    assert_eq!(
        normalize_public_base_url(" https://aether.example/base/ "),
        Some("https://aether.example/base".to_string())
    );
    assert_eq!(
        normalize_public_base_url("http://127.0.0.1:8084/"),
        Some("http://127.0.0.1:8084".to_string())
    );
    for value in [
        "http://aether.example",
        "http://10.0.0.8:8084",
        "https://user:secret@aether.example",
        "https://aether.example?token=secret",
        "https://aether.example/#fragment",
        "https://aether.example';touch /tmp/pwned;'",
        "javascript:alert(1)",
    ] {
        assert_eq!(
            normalize_public_base_url(value),
            None,
            "unsafe URL: {value}"
        );
    }
}

#[test]
fn untrusted_peer_cannot_poison_generated_install_base_url() {
    let mut headers = http::HeaderMap::new();
    headers.insert("x-forwarded-host", "attacker.example".parse().unwrap());
    headers.insert("x-forwarded-proto", "https".parse().unwrap());

    assert_eq!(
        base_url_from_request_metadata(&headers, Some("also-attacker.example"), false),
        "http://localhost"
    );
    assert_eq!(
        base_url_from_request_metadata(&headers, Some("gateway.example"), true),
        "https://attacker.example"
    );
}

#[test]
fn trusted_proxy_uses_rightmost_forwarded_host_and_proto() {
    let mut headers = http::HeaderMap::new();
    headers.append(
        "x-forwarded-host",
        "client-injected.example, stale-proxy.example"
            .parse()
            .unwrap(),
    );
    headers.append("x-forwarded-host", "gateway.example".parse().unwrap());
    headers.append("x-forwarded-proto", "http, http".parse().unwrap());
    headers.append("x-forwarded-proto", "https".parse().unwrap());

    assert_eq!(
        base_url_from_request_metadata(&headers, Some("ignored.example"), true),
        "https://gateway.example"
    );
}

#[test]
fn tunnel_unix_script_exports_session_values_and_reuses_tunnel_installer() {
    let script = build_tunnel_unix_script(&test_tunnel_session());

    assert!(script.contains("export AETHER_TUNNEL_AETHER_URL='https://aether.example'"));
    assert!(script.contains("export AETHER_TUNNEL_MANAGEMENT_TOKEN='ae-test-token'"));
    assert!(script.contains("export AETHER_TUNNEL_NODE_NAME='jp-proxy-01'"));
    assert!(script.contains("export AETHER_TUNNEL_SECURITY='non_tls_required'"));
    assert!(script.contains("export AETHER_TUNNEL_ENCRYPTION_KEY='base64-32-bytes'"));
    assert!(script.contains(
            "https://raw.githubusercontent.com/fawney19/Aether/refs/heads/main/apps/aether-tunnel/install.sh"
        ));
    assert!(!script.contains("aether-rust-pioneer"));
    assert!(!script.contains("[[servers]]"));
}

#[test]
fn tunnel_powershell_script_exports_session_values_and_reuses_tunnel_installer() {
    let script = build_tunnel_powershell_script(&test_tunnel_session());

    assert!(script.contains("$env:AETHER_TUNNEL_AETHER_URL = 'https://aether.example'"));
    assert!(script.contains("$env:AETHER_TUNNEL_MANAGEMENT_TOKEN = 'ae-test-token'"));
    assert!(script.contains("$env:AETHER_TUNNEL_NODE_NAME = 'jp-proxy-01'"));
    assert!(script.contains("$env:AETHER_TUNNEL_SECURITY = 'non_tls_required'"));
    assert!(script.contains("$env:AETHER_TUNNEL_ENCRYPTION_KEY = 'base64-32-bytes'"));
    assert!(script.contains(
        "https://raw.githubusercontent.com/fawney19/Aether/main/apps/aether-tunnel/install.ps1"
    ));
    assert!(!script.contains("aether-rust-pioneer"));
    assert!(!script.contains("[[servers]]"));
}

#[test]
fn codex_unix_script_preserves_config_and_uses_responses_bearer_token() {
    let script = build_unix_script(&test_session(InstallTargetCli::CodexCli), "sk-test");

    assert!(script.contains("path.read_text() if path.exists() else ''"));
    assert!(script.contains("stripped == '[model_providers.aether]'"));
    assert!(script.contains("model_provider = \"aether\""));
    assert!(script.contains("wire_api = \"responses\""));
    assert!(script.contains("requires_openai_auth = false"));
    assert!(script.contains("experimental_bearer_token ="));
    assert!(!script.contains("wire_api = \"chat\""));
    assert!(!script.contains("cat > \"$HOME/.codex/config.toml\""));
    assert!(!script.contains("auth.json"));
}

#[test]
fn codex_powershell_script_preserves_config_and_uses_responses_bearer_token() {
    let script = build_powershell_script(&test_session(InstallTargetCli::CodexCli), "sk-test");

    assert!(script.contains("Get-Content $Path -Raw"));
    assert!(script.contains("$Stripped -eq '[model_providers.aether]'"));
    assert!(script.contains("model_provider = \"aether\""));
    assert!(script.contains("wire_api = \"responses\""));
    assert!(script.contains("requires_openai_auth = false"));
    assert!(script.contains("experimental_bearer_token ="));
    assert!(!script.contains("wire_api = \"chat\""));
    assert!(!script.contains("auth.json"));
}
