use super::{
    account_state_indicates_known_ban, resolve_account_status_snapshot, resolve_pool_account_state,
    should_auto_remove_account_state,
};
use serde_json::json;

#[test]
fn resolves_workspace_deactivated_from_metadata() {
    let state = resolve_pool_account_state(
        Some("codex"),
        Some(&json!({
            "codex": {
                "account_disabled": true,
                "reason": "deactivated_workspace"
            }
        })),
        None,
    );

    assert!(state.blocked);
    assert_eq!(state.code.as_deref(), Some("workspace_deactivated"));
    assert_eq!(state.label.as_deref(), Some("工作区停用"));
    assert!(should_auto_remove_account_state(&state));
    assert!(account_state_indicates_known_ban(&state));
}

#[test]
fn ignores_refresh_failed_as_pool_account_block() {
    let state = resolve_pool_account_state(
        Some("codex"),
        None,
        Some("[REFRESH_FAILED] Token 续期失败 (401): refresh_token 已失效"),
    );

    assert!(!state.blocked);
    assert_eq!(state.code.as_deref(), None);
    assert_eq!(state.label.as_deref(), None);
    assert!(!should_auto_remove_account_state(&state));
}

#[test]
fn resolves_windsurf_banned_and_quarantined_metadata_aliases() {
    let banned = resolve_pool_account_state(
        Some("windsurf"),
        Some(&json!({
            "windsurf": {
                "banned": true,
                "reason": "forbidden"
            }
        })),
        None,
    );
    assert!(banned.blocked);
    assert_eq!(banned.code.as_deref(), Some("account_banned"));

    let quarantined = resolve_pool_account_state(
        Some("windsurf"),
        Some(&json!({
            "windsurf": {
                "quarantined": true
            }
        })),
        None,
    );
    assert!(quarantined.blocked);
    assert_eq!(quarantined.code.as_deref(), Some("account_quarantined"));
    assert!(should_auto_remove_account_state(&quarantined));
}

#[test]
fn account_snapshot_ignores_refresh_failed_as_account_block() {
    let snapshot = resolve_account_status_snapshot(
        Some("codex"),
        None,
        Some("[REFRESH_FAILED] Token 续期失败 (401): refresh_token 已失效"),
    );

    assert_eq!(snapshot.code, "ok");
    assert_eq!(snapshot.label.as_deref(), None);
    assert!(!snapshot.blocked);
    assert!(!snapshot.recoverable);
}

#[test]
fn account_snapshot_marks_oauth_invalidated_as_token_invalid() {
    let snapshot = resolve_account_status_snapshot(
        Some("codex"),
        None,
        Some("[OAUTH_EXPIRED] Your authentication token has been invalidated. Please try signing in again."),
    );

    assert_eq!(snapshot.code, "oauth_token_invalid");
    assert_eq!(snapshot.label.as_deref(), Some("Token 失效"));
    assert!(snapshot.blocked);
    assert!(!snapshot.recoverable);
}

#[test]
fn account_snapshot_marks_inactive_pat_owner_as_token_invalid() {
    let snapshot = resolve_account_status_snapshot(
        Some("codex"),
        None,
        Some("[OAUTH_EXPIRED] Personal access token owner is inactive."),
    );

    assert_eq!(snapshot.code, "oauth_token_invalid");
    assert_eq!(snapshot.label.as_deref(), Some("Token 失效"));
    assert!(snapshot.blocked);
    assert!(!snapshot.recoverable);
}

#[test]
fn deleted_agent_runtime_request_failure_is_hard_invalid() {
    let reason = "[REQUEST_FAILED] Agent runtime has been deleted.";
    let state = resolve_pool_account_state(Some("codex"), None, Some(reason));
    let snapshot = resolve_account_status_snapshot(Some("codex"), None, Some(reason));

    assert!(state.blocked);
    assert_eq!(state.code.as_deref(), Some("oauth_token_invalid"));
    assert!(!state.recoverable);
    assert_eq!(snapshot.code, "oauth_token_invalid");
    assert_eq!(snapshot.label.as_deref(), Some("Token 失效"));
    assert!(snapshot.blocked);
    assert!(!snapshot.recoverable);
}

#[test]
fn transient_request_failure_remains_recoverable() {
    let state = resolve_pool_account_state(
        Some("codex"),
        None,
        Some("[REQUEST_FAILED] upstream request timed out"),
    );

    assert!(!state.blocked);
    assert_eq!(state.code.as_deref(), Some("oauth_request_failed"));
    assert!(state.recoverable);
}

#[test]
fn account_snapshot_marks_oauth_expired_as_token_expired() {
    let snapshot = resolve_account_status_snapshot(
        Some("codex"),
        None,
        Some("[OAUTH_EXPIRED] session expired"),
    );

    assert_eq!(snapshot.code, "oauth_token_expired");
    assert_eq!(snapshot.label.as_deref(), Some("Token 过期"));
    assert!(snapshot.blocked);
    assert!(snapshot.recoverable);
}

#[test]
fn oauth_invalidated_state_is_auto_removed() {
    let state = resolve_pool_account_state(
        Some("codex"),
        None,
        Some("[OAUTH_EXPIRED] token invalidated"),
    );

    assert!(state.blocked);
    assert_eq!(state.code.as_deref(), Some("oauth_token_invalid"));
    assert!(should_auto_remove_account_state(&state));
}

#[test]
fn oauth_expired_state_is_not_auto_removed() {
    let state =
        resolve_pool_account_state(Some("codex"), None, Some("[OAUTH_EXPIRED] session expired"));

    assert!(state.blocked);
    assert_eq!(state.code.as_deref(), Some("oauth_token_expired"));
    assert!(!should_auto_remove_account_state(&state));
}

#[test]
fn account_snapshot_detects_account_block_and_verification() {
    let snapshot = resolve_account_status_snapshot(
        Some("codex"),
        None,
        Some("[ACCOUNT_BLOCK] verify your account before continuing"),
    );

    assert_eq!(snapshot.code, "account_verification");
    assert_eq!(snapshot.label.as_deref(), Some("需要验证"));
    assert!(snapshot.blocked);
}

#[test]
fn verification_state_is_not_auto_removed() {
    let state = resolve_pool_account_state(
        Some("codex"),
        None,
        Some("[ACCOUNT_BLOCK] verify your account before continuing"),
    );

    assert!(state.blocked);
    assert_eq!(state.code.as_deref(), Some("account_verification"));
    assert!(!should_auto_remove_account_state(&state));
    assert!(account_state_indicates_known_ban(&state));
}

#[test]
fn canonical_chinese_account_disabled_state_is_auto_removed() {
    for reason in [
        "[ACCOUNT_BLOCK] OpenAI 账号已停用",
        "[ACCOUNT_BLOCK] OpenAI 账户已停用",
    ] {
        let state = resolve_pool_account_state(Some("codex"), None, Some(reason));

        assert!(state.blocked);
        assert_eq!(state.code.as_deref(), Some("account_disabled"));
        assert!(should_auto_remove_account_state(&state));
    }

    let verification = resolve_pool_account_state(
        Some("codex"),
        None,
        Some("[ACCOUNT_BLOCK] verify your account before continuing"),
    );
    assert_eq!(verification.code.as_deref(), Some("account_verification"));
    assert!(!should_auto_remove_account_state(&verification));
}

#[test]
fn key_status_preserves_legacy_reason_fallback() {
    use super::provider_pool_key_is_known_banned;
    use aether_provider_catalog::repository::StoredProviderCatalogKey;

    let mut key = StoredProviderCatalogKey::new(
        "key".into(),
        "provider".into(),
        "name".into(),
        "oauth".into(),
        None,
        true,
    )
    .expect("catalog key");
    assert!(!provider_pool_key_is_known_banned(&key));
    key.oauth_invalid_reason = Some("expired token".into());
    assert!(!provider_pool_key_is_known_banned(&key));
    key.oauth_invalid_reason = Some("Workspace disabled".into());
    assert!(provider_pool_key_is_known_banned(&key));
}
