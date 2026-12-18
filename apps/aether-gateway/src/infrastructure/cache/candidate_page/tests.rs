use super::*;
use aether_data_runtime::repository::auth::ResolvedAuthApiKeySnapshot;
use serde_json::json;
use std::sync::Mutex;

static ENV_LOCK: Mutex<()> = Mutex::new(());

fn auth_snapshot(user_id: &str, api_key_id: &str) -> ResolvedAuthApiKeySnapshot {
    ResolvedAuthApiKeySnapshot {
        user_id: user_id.to_string(),
        username: "user".to_string(),
        email: None,
        user_role: "user".to_string(),
        user_auth_source: "local".to_string(),
        user_is_active: true,
        user_is_deleted: false,
        user_rate_limit: None,
        user_allowed_providers: None,
        user_allowed_api_formats: None,
        user_allowed_models: None,
        api_key_id: api_key_id.to_string(),
        api_key_name: None,
        api_key_is_active: true,
        api_key_is_locked: false,
        api_key_is_standalone: false,
        api_key_rate_limit: None,
        api_key_concurrent_limit: None,
        api_key_expires_at_unix_secs: None,
        api_key_allowed_providers: None,
        api_key_allowed_api_formats: None,
        api_key_allowed_models: None,
        api_key_ip_rules: None,
        currently_usable: true,
    }
}

#[test]
fn candidate_page_cache_stale_ttl_defaults_longer_than_burst_gap() {
    let _guard = ENV_LOCK.lock().expect("env lock poisoned");
    std::env::remove_var(CANDIDATE_PAGE_CACHE_STALE_TTL_ENV);

    assert_eq!(
        candidate_page_cache_stale_ttl(Duration::from_millis(250)),
        Duration::from_millis(DEFAULT_CANDIDATE_PAGE_CACHE_STALE_TTL_MS)
    );
}

#[test]
fn candidate_page_cache_stale_ttl_respects_env_and_never_under_fresh_ttl() {
    let _guard = ENV_LOCK.lock().expect("env lock poisoned");
    std::env::set_var(CANDIDATE_PAGE_CACHE_STALE_TTL_ENV, "100");
    assert_eq!(
        candidate_page_cache_stale_ttl(Duration::from_millis(2_500)),
        Duration::from_millis(2_500)
    );

    std::env::set_var(CANDIDATE_PAGE_CACHE_STALE_TTL_ENV, "60000");
    assert_eq!(
        candidate_page_cache_stale_ttl(Duration::from_millis(250)),
        Duration::from_secs(60)
    );
    std::env::remove_var(CANDIDATE_PAGE_CACHE_STALE_TTL_ENV);
}

#[test]
fn candidate_page_cache_key_isolates_auth_model_format_and_capabilities() {
    let auth_a = auth_snapshot("user-a", "key-a");
    let auth_b = auth_snapshot("user-b", "key-a");
    let base = CandidatePageCacheKey::new(
        "gpt-4o",
        None,
        "openai:chat",
        true,
        &auth_a,
        Some(&json!({"vision": true})),
        None,
        Some("bearer"),
        7,
        "provider_endpoint_key_model",
        true,
        None,
        "policy-a",
    );
    let different_user = CandidatePageCacheKey::new(
        "gpt-4o",
        None,
        "openai:chat",
        true,
        &auth_b,
        Some(&json!({"vision": true})),
        None,
        Some("bearer"),
        7,
        "provider_endpoint_key_model",
        true,
        None,
        "policy-a",
    );
    let different_model = CandidatePageCacheKey::new(
        "gpt-4.1",
        None,
        "openai:chat",
        true,
        &auth_a,
        Some(&json!({"vision": true})),
        None,
        Some("bearer"),
        7,
        "provider_endpoint_key_model",
        true,
        None,
        "policy-a",
    );
    let different_operation = CandidatePageCacheKey::new(
        "gpt-4o",
        Some("compact"),
        "openai:chat",
        true,
        &auth_a,
        Some(&json!({"vision": true})),
        None,
        Some("bearer"),
        7,
        "provider_endpoint_key_model",
        true,
        None,
        "policy-a",
    );
    let different_format = CandidatePageCacheKey::new(
        "gpt-4o",
        None,
        "openai:responses",
        true,
        &auth_a,
        Some(&json!({"vision": true})),
        None,
        Some("bearer"),
        7,
        "provider_endpoint_key_model",
        true,
        None,
        "policy-a",
    );
    let different_capabilities = CandidatePageCacheKey::new(
        "gpt-4o",
        None,
        "openai:chat",
        true,
        &auth_a,
        Some(&json!({"vision": false})),
        None,
        Some("bearer"),
        7,
        "provider_endpoint_key_model",
        true,
        None,
        "policy-a",
    );
    let same_policy = CandidatePageCacheKey::new(
        "gpt-4o",
        None,
        "openai:chat",
        true,
        &auth_a,
        Some(&json!({"vision": true})),
        None,
        Some("bearer"),
        7,
        "provider_endpoint_key_model",
        true,
        None,
        "policy-a",
    );
    let different_policy = CandidatePageCacheKey::new(
        "gpt-4o",
        None,
        "openai:chat",
        true,
        &auth_a,
        Some(&json!({"vision": true})),
        None,
        Some("bearer"),
        7,
        "provider_endpoint_key_model",
        true,
        None,
        "policy-b",
    );

    assert_eq!(base, same_policy);
    assert_ne!(base, different_user);
    assert_ne!(base, different_model);
    assert_ne!(base, different_operation);
    assert_ne!(base, different_format);
    assert_ne!(base, different_capabilities);
    assert_ne!(base, different_policy);

    let resolved_base = CandidateResolvedPageCacheKey::new(
        "gpt-4o",
        None,
        "openai:chat",
        true,
        &auth_a,
        Some(&json!({"vision": true})),
        None,
        Some("bearer"),
        7,
        "provider_endpoint_key_model",
        true,
        None,
        "policy-a",
        AiCandidateResolutionMode::Standard,
    );
    let resolved_same_policy = CandidateResolvedPageCacheKey::new(
        "gpt-4o",
        None,
        "openai:chat",
        true,
        &auth_a,
        Some(&json!({"vision": true})),
        None,
        Some("bearer"),
        7,
        "provider_endpoint_key_model",
        true,
        None,
        "policy-a",
        AiCandidateResolutionMode::Standard,
    );
    let resolved_different_policy = CandidateResolvedPageCacheKey::new(
        "gpt-4o",
        None,
        "openai:chat",
        true,
        &auth_a,
        Some(&json!({"vision": true})),
        None,
        Some("bearer"),
        7,
        "provider_endpoint_key_model",
        true,
        None,
        "policy-b",
        AiCandidateResolutionMode::Standard,
    );
    assert_eq!(resolved_base, resolved_same_policy);
    assert_ne!(resolved_base, resolved_different_policy);
}
