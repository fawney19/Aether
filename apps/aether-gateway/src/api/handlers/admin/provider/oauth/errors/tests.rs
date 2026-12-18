use super::{
    merge_provider_oauth_refresh_failure_reason, normalize_provider_oauth_refresh_error_message,
};

#[test]
fn normalizes_openai_refresh_token_expired_response() {
    let body = r#"{"error":{"message":"Could not validate your refresh token. Please try signing in again.","type":"invalid_request_error","param":null,"code":"refresh_token_expired"}}"#;

    assert_eq!(
        normalize_provider_oauth_refresh_error_message(Some(401), Some(body)),
        "refresh_token 无效、已过期或已撤销，请重新登录授权"
    );
}

#[test]
fn refresh_error_does_not_reflect_unknown_upstream_text_or_credentials() {
    let body = r#"{"error":{"message":"authorization=Bearer upstream-secret https://user:pass@example.test?q=secret","type":"invalid_request_error","code":"unexpected"}}"#;

    let normalized = normalize_provider_oauth_refresh_error_message(Some(502), Some(body));
    assert_eq!(normalized, "HTTP 502");
    for secret in ["upstream-secret", "user:pass", "q=secret"] {
        assert!(!normalized.contains(secret), "leaked {secret}");
    }
}

#[test]
fn refresh_failure_does_not_replace_account_level_block() {
    assert_eq!(
        merge_provider_oauth_refresh_failure_reason(
            Some("[ACCOUNT_BLOCK] account has been deactivated"),
            "[REFRESH_FAILED] Token 续期失败 (401): refresh_token 无效",
        ),
        None,
    );
    assert_eq!(
        merge_provider_oauth_refresh_failure_reason(
            Some("account_banned"),
            "[REFRESH_FAILED] Token 续期失败 (401): refresh_token 无效",
        ),
        None,
    );
}

#[test]
fn refresh_failure_is_appended_to_access_token_expired_marker() {
    assert_eq!(
            merge_provider_oauth_refresh_failure_reason(
                Some("[OAUTH_EXPIRED] access token invalid"),
                "[REFRESH_FAILED] Token 续期失败 (401): refresh_token 无效",
            ),
            Some(
                "[OAUTH_EXPIRED] access token invalid\n[REFRESH_FAILED] Token 续期失败 (401): refresh_token 无效"
                    .to_string()
            ),
        );
}
