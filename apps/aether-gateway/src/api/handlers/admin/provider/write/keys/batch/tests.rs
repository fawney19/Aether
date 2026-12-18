use super::parse_admin_provider_key_batch_update_patch;
use serde_json::json;

#[test]
fn accepts_shared_key_configuration_fields() {
    let patch = parse_admin_provider_key_batch_update_patch(json!({
        "api_formats": ["openai:responses"],
        "auto_fetch_models": true,
        "model_include_patterns": ["gpt-*"],
        "allowed_models": ["gpt-5.6-sol"],
        "rpm_limit": null
    }))
    .expect("batch patch should parse");

    assert_eq!(patch.len(), 5);
    assert_eq!(patch["auto_fetch_models"], json!(true));
}

#[test]
fn rejects_identity_and_secret_fields() {
    let error = parse_admin_provider_key_batch_update_patch(json!({
        "name": "shared-name",
        "api_key": "sk-shared"
    }))
    .expect_err("identity fields must stay single-key only");

    assert_eq!(error, "批量编辑不支持字段: api_key, name");
}

#[test]
fn rejects_empty_or_non_object_patch() {
    assert_eq!(
        parse_admin_provider_key_batch_update_patch(json!({}))
            .expect_err("empty patch should fail"),
        "patch 至少包含一个可编辑字段"
    );
    assert_eq!(
        parse_admin_provider_key_batch_update_patch(json!([]))
            .expect_err("array patch should fail"),
        "patch 必须是 JSON 对象"
    );
}
