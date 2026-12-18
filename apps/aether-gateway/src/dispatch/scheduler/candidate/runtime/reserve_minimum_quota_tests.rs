use super::*;
use serde_json::json;

#[test]
fn reserve_minimum_quota_is_independent_of_skip_exhausted_accounts() {
    let candidate = SchedulerMinimalCandidateSelectionCandidate {
        provider_id: "provider-codex".to_string(),
        provider_name: "codex".to_string(),
        provider_type: "codex".to_string(),
        provider_priority: 0,
        endpoint_id: "endpoint-codex".to_string(),
        endpoint_api_format: "openai:responses".to_string(),
        key_id: "key-codex".to_string(),
        key_name: "codex".to_string(),
        key_auth_type: "oauth".to_string(),
        key_internal_priority: 0,
        key_global_priority_for_format: None,
        key_capabilities: None,
        model_id: "model-codex".to_string(),
        global_model_id: "global-model-codex".to_string(),
        global_model_name: "gpt-5".to_string(),
        selected_provider_model_name: "gpt-5".to_string(),
        supports_streaming: true,
        mapping_matched_model: None,
    };
    let mut key = StoredProviderCatalogKey::new(
        candidate.key_id.clone(),
        candidate.provider_id.clone(),
        "codex".to_string(),
        "oauth".to_string(),
        None,
        true,
    )
    .expect("key should build");
    for reserve_enabled in [false, true] {
        for used_percent in [99.0, 98.0] {
            key.upstream_metadata = Some(json!({"codex": {"primary_used_percent": used_percent}}));
            let exhausted = read_key_account_quota_exhaustion_map(
                std::slice::from_ref(&candidate),
                &BTreeMap::from([(key.id.clone(), key.clone())]),
                &BTreeMap::from([(
                    candidate.provider_id.clone(),
                    ProviderPoolState {
                        pool_enabled: true,
                        reserve_minimum_quota: reserve_enabled,
                        skip_exhausted_accounts: false,
                    },
                )]),
            );
            assert_eq!(
                exhausted.get(&key.id),
                Some(&(reserve_enabled && used_percent >= 99.0))
            );
        }
    }
}
