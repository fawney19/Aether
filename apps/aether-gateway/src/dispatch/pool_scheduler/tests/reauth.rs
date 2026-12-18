use super::*;

#[test]
fn pool_key_reauth_scheduling_keeps_recoverable_oauth_markers_usable() {
    let mut key = sample_codex_pool_key("provider-a", "key-refresh-failed");
    key.expires_at_unix_secs = Some(200);
    key.oauth_invalid_reason = Some(
        "[REFRESH_FAILED] Token 续期失败 (401): refresh_token 已被使用并轮换，请重新登录授权"
            .to_string(),
    );

    assert!(!pool_key_requires_reauth_for_scheduling(&key, 100));
    assert!(pool_key_requires_reauth_for_scheduling(&key, 200));

    key.oauth_invalid_reason = Some("[REQUEST_FAILED] 账号状态检查失败".to_string());
    key.oauth_invalid_at_unix_secs = Some(100);
    assert!(!pool_key_requires_reauth_for_scheduling(&key, 300));

    key.oauth_invalid_reason = Some("[OAUTH_EXPIRED] session expired".to_string());
    assert!(!pool_key_requires_reauth_for_scheduling(&key, 300));
}

#[test]
fn pool_key_reauth_scheduling_blocks_invalid_oauth_markers_without_affecting_non_oauth_keys() {
    let mut key = sample_codex_pool_key("provider-a", "key-invalid");
    key.oauth_invalid_reason = Some("[ACCOUNT_BLOCK] account has been deactivated".to_string());
    assert!(pool_key_requires_reauth_for_scheduling(&key, 100));

    key.oauth_invalid_reason = Some("[OAUTH_EXPIRED] token invalidated".to_string());
    key.oauth_invalid_at_unix_secs = None;
    assert!(pool_key_requires_reauth_for_scheduling(&key, 100));

    key.oauth_invalid_reason = Some("Kiro Token 无效或已过期".to_string());
    key.oauth_invalid_at_unix_secs = None;
    assert!(pool_key_requires_reauth_for_scheduling(&key, 100));

    key.oauth_invalid_reason = None;
    key.oauth_invalid_at_unix_secs = Some(100);
    assert!(pool_key_requires_reauth_for_scheduling(&key, 100));

    key.auth_type = "api_key".to_string();
    assert!(!pool_key_requires_reauth_for_scheduling(&key, 100));
}
