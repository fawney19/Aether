use super::{
    build_admin_users_wallet_permission_denied_response, normalize_admin_user_api_formats,
    AdminUpdateUserApiKeyRequest,
};
use crate::api::control::{GatewayControlDecision, GatewayPublicRequestContext};
use crate::api::handlers::admin::request::AdminRequestContext;
use axum::http::{HeaderMap, Method, Uri};
use serde_json::json;

#[test]
fn wallet_permission_denial_uses_wallet_audit_category() {
    let uri: Uri = "/api/admin/users/batch-action"
        .parse()
        .expect("uri should parse");
    let method = Method::POST;
    let headers = HeaderMap::new();
    let decision = GatewayControlDecision::synthetic(
        uri.path(),
        Some("admin_proxy".to_string()),
        Some("users_manage".to_string()),
        Some("batch_user_action".to_string()),
        Some("admin:users".to_string()),
    );
    let context = GatewayPublicRequestContext::from_request_parts(
        "trace-wallet-permission-denied",
        &method,
        &uri,
        &headers,
        Some(decision),
    );
    let request_context = AdminRequestContext::new(&context);

    let response = build_admin_users_wallet_permission_denied_response(&request_context);
    let event = response
        .extensions()
        .get::<crate::observability::audit::AdminAuditEvent>()
        .expect("wallet denial should attach an audit event");

    assert_eq!(
        event.event_name,
        "admin_user_wallet_balance_permission_denied"
    );
    assert_eq!(event.action, "permission_denied");
    assert_eq!(event.target_type, "admin_user_wallet_balance");
}

#[test]
fn admin_user_api_formats_accept_current_canonical_signatures() {
    assert_eq!(
        normalize_admin_user_api_formats(Some(vec![
            " OPENAI:RESPONSES ".to_string(),
            "claude:messages".to_string(),
            "gemini:generate_content".to_string(),
            "jina:rerank".to_string(),
            "openai:responses".to_string(),
        ]))
        .expect("formats should normalize"),
        Some(vec![
            "openai:responses".to_string(),
            "claude:messages".to_string(),
            "gemini:generate_content".to_string(),
            "jina:rerank".to_string(),
        ])
    );
}

#[test]
fn admin_user_api_formats_reject_unsupported_signatures() {
    for unsupported in [
        "claude",
        "openai",
        "unknown:chat",
        "openai:unknown",
        "gemini:generate",
    ] {
        assert!(
            normalize_admin_user_api_formats(Some(vec![unsupported.to_string()])).is_err(),
            "{unsupported} should be rejected"
        );
    }
}

#[test]
fn admin_update_api_key_distinguishes_missing_null_and_present_ip_rules() {
    let missing = serde_json::from_value::<AdminUpdateUserApiKeyRequest>(json!({
        "name": "unchanged-ip-rules",
    }))
    .expect("missing ip_rules should deserialize");
    assert_eq!(missing.ip_rules, None);

    let cleared = serde_json::from_value::<AdminUpdateUserApiKeyRequest>(json!({
        "ip_rules": null,
    }))
    .expect("null ip_rules should deserialize");
    assert_eq!(cleared.ip_rules, Some(None));

    let updated = serde_json::from_value::<AdminUpdateUserApiKeyRequest>(json!({
        "ip_rules": ["203.0.113.10", "10.0.0.0/24"],
    }))
    .expect("present ip_rules should deserialize");
    assert_eq!(
        updated.ip_rules,
        Some(Some(vec![
            "203.0.113.10".to_string(),
            "10.0.0.0/24".to_string(),
        ])),
    );
}
