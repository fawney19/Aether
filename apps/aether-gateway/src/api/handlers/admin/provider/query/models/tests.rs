use super::*;
use aether_data_contracts::repository::provider_catalog::{
    StoredProviderCatalogKey, StoredProviderCatalogProvider,
};

fn grok_provider() -> StoredProviderCatalogProvider {
    let mut provider = StoredProviderCatalogProvider::new(
        "provider-1".to_string(),
        "Grok".to_string(),
        None,
        "grok".to_string(),
    )
    .expect("provider should build");
    provider.provider_type = "grok".to_string();
    provider
}

#[test]
fn selected_model_keys_use_the_explicit_batch_scope() {
    let mut first = StoredProviderCatalogKey::new(
        "key-a".to_string(),
        "provider-1".to_string(),
        "A".to_string(),
        "api_key".to_string(),
        None,
        false,
    )
    .expect("key should build");
    first.is_active = false;
    let second = StoredProviderCatalogKey::new(
        "key-b".to_string(),
        "provider-1".to_string(),
        "B".to_string(),
        "api_key".to_string(),
        None,
        true,
    )
    .expect("key should build");

    let selected = BTreeSet::from(["key-a".to_string()]);
    let keys =
        provider_query_select_model_keys(vec![first.clone(), second.clone()], Some(&selected))
            .expect("explicit selection should resolve");
    assert_eq!(keys.len(), 1);
    assert_eq!(keys[0].id, "key-a");

    let active = provider_query_select_model_keys(vec![first, second], None)
        .expect("default selection should resolve");
    assert_eq!(active.len(), 1);
    assert_eq!(active[0].id, "key-b");
}

#[test]
fn selected_model_keys_reject_unknown_ids() {
    let key = StoredProviderCatalogKey::new(
        "key-a".to_string(),
        "provider-1".to_string(),
        "A".to_string(),
        "api_key".to_string(),
        None,
        true,
    )
    .expect("key should build");
    let selected = BTreeSet::from(["key-missing".to_string()]);
    assert!(provider_query_select_model_keys(vec![key], Some(&selected)).is_err());
}

fn grok_key_with_quota(quota: Value) -> StoredProviderCatalogKey {
    let mut key = StoredProviderCatalogKey::new(
        "key-1".to_string(),
        "provider-1".to_string(),
        "key-1".to_string(),
        "oauth".to_string(),
        None,
        true,
    )
    .expect("key should build");
    key.status_snapshot = Some(json!({ "quota": quota }));
    key
}

fn model(id: &str) -> Value {
    json!({ "id": id })
}

fn filtered_ids(key: &StoredProviderCatalogKey) -> Vec<String> {
    provider_query_filter_models_for_key(
        &grok_provider(),
        key,
        vec![
            model("grok-4.20-0309-non-reasoning"),
            model("grok-4.20-auto"),
            model("grok-4.20-heavy"),
            model("grok-imagine-image-lite"),
            model("grok-imagine-image"),
            model("grok-imagine-image-edit"),
        ],
    )
    .into_iter()
    .filter_map(|item| item.get("id").and_then(Value::as_str).map(str::to_string))
    .collect()
}

#[test]
fn provider_query_grok_basic_tier_hides_super_and_heavy_models() {
    let key = grok_key_with_quota(json!({ "pool_tier": "basic" }));

    assert_eq!(
        filtered_ids(&key),
        ["grok-4.20-0309-non-reasoning", "grok-imagine-image-lite"]
    );
}

#[test]
fn provider_query_grok_super_tier_hides_heavy_models() {
    let key = grok_key_with_quota(json!({ "plan_type": "super" }));

    assert_eq!(
        filtered_ids(&key),
        [
            "grok-4.20-0309-non-reasoning",
            "grok-4.20-auto",
            "grok-imagine-image-lite",
            "grok-imagine-image",
            "grok-imagine-image-edit"
        ]
    );
}

#[test]
fn provider_query_grok_heavy_tier_keeps_full_non_video_catalog() {
    let key = grok_key_with_quota(json!({ "pool_tier": "heavy" }));

    assert_eq!(
        filtered_ids(&key),
        [
            "grok-4.20-0309-non-reasoning",
            "grok-4.20-auto",
            "grok-4.20-heavy",
            "grok-imagine-image-lite",
            "grok-imagine-image",
            "grok-imagine-image-edit"
        ]
    );
}

#[test]
fn provider_query_grok_tier_falls_back_to_live_quota_windows() {
    let key = grok_key_with_quota(json!({
        "windows": [
            { "model": "quota_fast", "limit_value": 140.0 }
        ]
    }));

    assert_eq!(
        filtered_ids(&key),
        [
            "grok-4.20-0309-non-reasoning",
            "grok-4.20-auto",
            "grok-imagine-image-lite",
            "grok-imagine-image",
            "grok-imagine-image-edit"
        ]
    );
}

#[test]
fn provider_query_attaches_model_test_capabilities_to_models() {
    let models = provider_query_attach_model_test_capabilities(
        &grok_provider(),
        vec![
            model("grok-4.20-fast"),
            model("grok-imagine-image"),
            model("grok-imagine-image-edit"),
        ],
    );

    assert!(models[0]["model_test_capabilities"]["openai:image"].is_null());
    assert_eq!(
        models[1]["model_test_capabilities"]["openai:image"]["max_generation_count"],
        json!(4)
    );
    assert_eq!(
        models[1]["model_test_capabilities"]["openai:image"]["supports_generation"],
        json!(true)
    );
    assert_eq!(
        models[2]["model_test_capabilities"]["openai:image"]["supports_generation"],
        json!(false)
    );
    assert_eq!(
        models[2]["model_test_capabilities"]["openai:image"]["supports_edit"],
        json!(true)
    );
}

#[test]
fn provider_query_projects_transport_errors_before_exposing_them() {
    let projected = provider_query_project_model_fetch_errors(vec![
        "HTTP 401 response body: Authorization: Bearer upstream-secret".to_string(),
        "connection failed for https://user:password@example.test/v1/models?key=secret".to_string(),
    ]);

    assert_eq!(
        projected,
        [
            "Upstream models fetch authentication failed (status 401)",
            "Upstream models fetch connection failed",
        ]
    );
    let exposed = projected.join("; ");
    for secret in [
        "upstream-secret",
        "Bearer",
        "user",
        "password",
        "example.test",
        "?key=secret",
    ] {
        assert!(!exposed.contains(secret));
    }
}
