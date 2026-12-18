use std::sync::Arc;
use std::time::Duration;

use aether_data_runtime::repository::users::{InMemoryUserReadRepository, UpsertUserGroupRecord};

use crate::data::GatewayDataState;
use crate::identity::GatewayControlAuthContext;
use crate::AppState;

fn user_group_record(
    allowed_models: Option<Vec<&str>>,
    allowed_models_mode: &str,
) -> UpsertUserGroupRecord {
    UpsertUserGroupRecord {
        name: "Team".to_string(),
        description: None,
        priority: 0,
        allowed_providers: None,
        allowed_providers_mode: "unrestricted".to_string(),
        allowed_api_formats: None,
        allowed_api_formats_mode: "unrestricted".to_string(),
        allowed_models: allowed_models.map(|values| {
            values
                .into_iter()
                .map(ToOwned::to_owned)
                .collect::<Vec<_>>()
        }),
        allowed_models_mode: allowed_models_mode.to_string(),
        rate_limit: None,
        rate_limit_mode: "inherit".to_string(),
    }
}

fn cached_auth_context() -> GatewayControlAuthContext {
    GatewayControlAuthContext {
        user_id: "user-1".to_string(),
        api_key_id: "key-1".to_string(),
        username: Some("alice".to_string()),
        api_key_name: Some("default".to_string()),
        balance_remaining: None,
        access_allowed: true,
        user_rate_limit: None,
        api_key_rate_limit: None,
        api_key_is_standalone: false,
        admin_bypass_limits: false,
        local_rejection: None,
        allowed_models: Some(vec!["gpt-4.1".to_string()]),
        ip_rules: None,
        verified_api_key_hash: None,
    }
}

#[tokio::test]
async fn updating_user_group_invalidates_cached_auth_context() {
    let repository = Arc::new(InMemoryUserReadRepository::default());
    let state = AppState::new()
        .expect("state should build")
        .with_data_state_for_tests(GatewayDataState::with_user_reader_for_tests(repository));
    let group = state
        .create_user_group(user_group_record(Some(vec!["gpt-4.1"]), "specific"))
        .await
        .expect("group should create")
        .expect("group should exist");

    let cache_key = "auth-context-cache-key".to_string();
    let ttl = Duration::from_secs(60);
    state
        .auth_context_cache
        .insert(cache_key.clone(), cached_auth_context(), ttl, 10);
    assert!(state
        .auth_context_cache
        .get_fresh(&cache_key, ttl)
        .is_some());

    state
        .update_user_group(&group.id, user_group_record(None, "unrestricted"))
        .await
        .expect("group should update")
        .expect("group should exist after update");

    assert!(state
        .auth_context_cache
        .get_fresh(&cache_key, ttl)
        .is_none());
}
