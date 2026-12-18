use super::*;
use aether_contracts::{ResponseBody, TRANSPORT_BACKEND_REQWEST_RUSTLS};
use base64::Engine as _;
use std::collections::BTreeMap;

#[test]
fn quota_refresh_defaults_to_browser_wreq_transport() {
    let profile = chatgpt_web_quota_transport_profile(None).expect("transport profile");

    assert_eq!(profile.backend, TRANSPORT_BACKEND_BROWSER_WREQ);
    assert_eq!(profile.profile_id, CHATGPT_WEB_BROWSER_PROFILE);
    assert_eq!(profile.http_mode, TRANSPORT_HTTP_MODE_AUTO);
    assert_eq!(profile.pool_scope, TRANSPORT_POOL_SCOPE_KEY);
    assert_eq!(
        profile
            .extra
            .as_ref()
            .and_then(|value| value.get("browser_profile"))
            .and_then(serde_json::Value::as_str),
        Some(CHATGPT_WEB_BROWSER_PROFILE)
    );
}

#[test]
fn quota_refresh_overrides_non_browser_transport() {
    let reqwest_profile = ResolvedTransportProfile {
        profile_id: "chrome_136".to_string(),
        backend: TRANSPORT_BACKEND_REQWEST_RUSTLS.to_string(),
        http_mode: TRANSPORT_HTTP_MODE_AUTO.to_string(),
        pool_scope: TRANSPORT_POOL_SCOPE_KEY.to_string(),
        header_fingerprint: None,
        extra: None,
    };

    let profile =
        chatgpt_web_quota_transport_profile(Some(&reqwest_profile)).expect("transport profile");

    assert_eq!(profile.backend, TRANSPORT_BACKEND_BROWSER_WREQ);
    assert_eq!(profile.profile_id, CHATGPT_WEB_BROWSER_PROFILE);
}

#[test]
fn browser_challenge_403_is_not_account_block() {
    let body = "<!DOCTYPE html><html><head><title>Just a moment...</title></head><body>Cloudflare</body></html>";
    let result = ExecutionResult {
        request_id: "chatgpt-web-quota:test".to_string(),
        candidate_id: None,
        status_code: 403,
        headers: BTreeMap::new(),
        response_observation: None,
        body: Some(ResponseBody {
            json_body: None,
            body_bytes_b64: Some(base64::engine::general_purpose::STANDARD.encode(body)),
        }),
        telemetry: None,
        error: None,
    };

    let detail = chatgpt_web_quota_error_detail(&result).expect("html body should decode");
    let reason = chatgpt_web_quota_invalid_reason(result.status_code, Some(&detail));

    assert!(reason.starts_with(OAUTH_REFRESH_FAILED_PREFIX));
    assert!(!reason.starts_with(OAUTH_ACCOUNT_BLOCK_PREFIX));
    assert_eq!(
        chatgpt_web_quota_result_message(&reason),
        "ChatGPT Web 访问验证失败，请检查浏览器指纹、Cloudflare 验证或代理/地区限制"
    );
}

#[test]
fn explicit_account_block_403_remains_account_block() {
    let reason = chatgpt_web_quota_invalid_reason(403, Some("account has been deactivated"));

    assert!(reason.starts_with(OAUTH_ACCOUNT_BLOCK_PREFIX));
}

#[test]
fn quota_error_detail_is_bounded_before_copying_json_message() {
    let message = format!("{}界", "x".repeat(crate::MAX_ERROR_BODY_BYTES));
    let result = ExecutionResult {
        request_id: "chatgpt-web-quota:oversized-json".to_string(),
        candidate_id: None,
        status_code: 500,
        headers: BTreeMap::new(),
        response_observation: None,
        body: Some(ResponseBody {
            json_body: Some(json!({"error": {"message": message}})),
            body_bytes_b64: None,
        }),
        telemetry: None,
        error: None,
    };

    let detail = chatgpt_web_quota_error_detail(&result).expect("JSON error detail");

    assert_eq!(detail.len(), crate::MAX_ERROR_BODY_BYTES);
    assert!(detail.bytes().all(|byte| byte == b'x'));
}

#[test]
fn quota_error_detail_rejects_oversized_base64_before_decode() {
    let encoded_limit = crate::execution::runtime::transport::maximum_base64_len_for_decoded_limit(
        crate::MAX_ERROR_BODY_BYTES,
    );
    let result = ExecutionResult {
        request_id: "chatgpt-web-quota:oversized-base64".to_string(),
        candidate_id: None,
        status_code: 500,
        headers: BTreeMap::new(),
        response_observation: None,
        body: Some(ResponseBody {
            json_body: None,
            body_bytes_b64: Some("A".repeat(encoded_limit + 1)),
        }),
        telemetry: None,
        error: None,
    };

    assert_eq!(chatgpt_web_quota_error_detail(&result), None);
}

#[test]
fn quota_invalid_reason_does_not_persist_upstream_credentials() {
    let reason = chatgpt_web_quota_invalid_reason(
        401,
        Some("authorization=Bearer upstream-secret https://user:pass@example.test?q=secret"),
    );

    assert_eq!(
        reason,
        format!("{OAUTH_EXPIRED_PREFIX}ChatGPT Web Token 无效或已过期")
    );
    assert!(!reason.contains("upstream-secret"));
    assert!(!reason.contains("user:pass"));
}
