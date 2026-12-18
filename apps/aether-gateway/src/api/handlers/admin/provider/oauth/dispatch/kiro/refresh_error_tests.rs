use super::admin_provider_oauth_kiro_refresh_error;
use crate::api::handlers::admin::request::AdminKiroAuthConfig;
use aether_oauth::protocol::OAuthError;

#[test]
fn kiro_refresh_error_does_not_reflect_upstream_body() {
    let auth_config = AdminKiroAuthConfig {
        auth_method: None,
        refresh_token: None,
        expires_at: None,
        profile_arn: None,
        region: None,
        auth_region: None,
        api_region: None,
        client_id: None,
        client_secret: None,
        machine_id: None,
        kiro_version: None,
        system_version: None,
        node_version: None,
        access_token: None,
    };
    let detail = admin_provider_oauth_kiro_refresh_error(
        &auth_config,
        OAuthError::HttpStatus {
            status_code: 502,
            body_excerpt: "authorization=Bearer upstream-secret".to_string(),
        },
    );

    assert_eq!(detail, "social refresh 失败: HTTP 502");
    assert!(!detail.contains("upstream-secret"));
}
