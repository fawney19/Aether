use super::{
    kiro_quota_error_is_account_banned, kiro_quota_error_is_token_invalid,
    kiro_quota_refresh_failure_message,
};
use crate::api::handlers::admin::request::AdminLocalOAuthRefreshError;

#[test]
fn bearer_token_invalid_is_not_classified_as_banned() {
    let detail = Some("Bearer token invalid");

    assert!(kiro_quota_error_is_token_invalid(detail));
    assert!(!kiro_quota_error_is_account_banned(detail));
}

#[test]
fn bearer_token_invild_typo_is_not_classified_as_banned() {
    let detail = Some("bearer token invild");

    assert!(kiro_quota_error_is_token_invalid(detail));
    assert!(!kiro_quota_error_is_account_banned(detail));
}

#[test]
fn explicit_kiro_account_suspension_is_classified_as_banned() {
    let detail = Some("account suspended due to Terms of Service violation");

    assert!(!kiro_quota_error_is_token_invalid(detail));
    assert!(kiro_quota_error_is_account_banned(detail));
}

#[test]
fn quota_refresh_failure_does_not_reflect_upstream_body() {
    let message = kiro_quota_refresh_failure_message(&AdminLocalOAuthRefreshError::HttpStatus {
        provider_type: "kiro",
        status_code: 502,
        body_excerpt:
            "authorization=Bearer upstream-secret https://user:pass@example.test?q=secret"
                .to_string(),
    });

    assert_eq!(message, "Kiro Token 刷新失败: HTTP 502");
    assert!(!message.contains("upstream-secret"));
    assert!(!message.contains("user:pass"));
}
