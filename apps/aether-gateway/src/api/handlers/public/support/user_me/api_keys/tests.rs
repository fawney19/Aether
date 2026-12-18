use axum::{response::IntoResponse, Json};

use super::{
    normalize_users_me_ip_rules, users_me_api_key_secret_response, UsersMeCreateApiKeyRequest,
    UsersMeUpdateApiKeyRequest,
};
use serde_json::json;

#[test]
fn plaintext_api_key_responses_are_never_cacheable() {
    let response =
        users_me_api_key_secret_response(Json(json!({ "key": "sk-secret" })).into_response());

    assert_eq!(
        response.headers().get(axum::http::header::CACHE_CONTROL),
        Some(&axum::http::HeaderValue::from_static("no-store"))
    );
}

#[test]
fn routing_group_selection_patch_distinguishes_missing_clear_and_valid_string() {
    let unchanged: UsersMeUpdateApiKeyRequest =
        serde_json::from_value(json!({"name": "renamed"})).unwrap();
    assert_eq!(unchanged.routing_group_id, None);
    let cleared: UsersMeUpdateApiKeyRequest =
        serde_json::from_value(json!({"routing_group_id": null})).unwrap();
    assert_eq!(cleared.routing_group_id, Some(None));
    let selected: UsersMeUpdateApiKeyRequest =
        serde_json::from_value(json!({"routing_group_id": "group-1"})).unwrap();
    assert_eq!(selected.routing_group_id, Some(Some("group-1".to_string())));
    let created: UsersMeCreateApiKeyRequest =
        serde_json::from_value(json!({"name": "created", "routing_group_id": "group-1"})).unwrap();
    assert_eq!(created.routing_group_id.as_deref(), Some("group-1"));
    for invalid in [json!(true), json!(3), json!([]), json!({})] {
        let request = json!({"name": "invalid", "routing_group_id": invalid});
        assert!(serde_json::from_value::<UsersMeCreateApiKeyRequest>(request.clone()).is_err());
        assert!(serde_json::from_value::<UsersMeUpdateApiKeyRequest>(request).is_err());
    }
}

#[test]
fn normalize_ip_rules_trims_ip_and_cidr_values() {
    let values = normalize_users_me_ip_rules(Some(vec![
        " 203.0.113.10 ".to_string(),
        "10.0.0.0/24".to_string(),
    ]))
    .expect("valid IP rules should normalize");

    assert_eq!(
        values,
        Some(vec!["203.0.113.10".to_string(), "10.0.0.0/24".to_string()]),
    );
}

#[test]
fn normalize_ip_rules_rejects_invalid_cidr() {
    let err = normalize_users_me_ip_rules(Some(vec!["10.0.0.0/99".to_string()]))
        .expect_err("invalid cidr should fail");

    assert_eq!(err, "无效的 IP 限制规则: 10.0.0.0/99（第 1 项）");
}

#[test]
fn update_payload_distinguishes_missing_null_and_present_ip_rules() {
    let missing = serde_json::from_value::<UsersMeUpdateApiKeyRequest>(json!({
        "name": "unchanged-ip-rules",
    }))
    .expect("missing ip_rules should deserialize");
    assert_eq!(missing.ip_rules, None);

    let cleared = serde_json::from_value::<UsersMeUpdateApiKeyRequest>(json!({
        "ip_rules": null,
    }))
    .expect("null ip_rules should deserialize");
    assert_eq!(cleared.ip_rules, Some(None));

    let updated = serde_json::from_value::<UsersMeUpdateApiKeyRequest>(json!({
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
