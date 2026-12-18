use super::*;
use aether_data_contracts::repository::pool_scores::PoolMemberHardState;
use serde_json::json;

fn sample_key_with_circuit_next_probe(next_probe_at_unix_secs: u64) -> StoredProviderCatalogKey {
    let mut key = StoredProviderCatalogKey::new(
        "key-gemini-5".to_string(),
        "provider-google-api".to_string(),
        "5".to_string(),
        "api_key".to_string(),
        None,
        true,
    )
    .expect("sample key should be valid");
    key.health_by_format = Some(json!({
        "gemini:generate_content": {
            "health_score": 0.2,
            "consecutive_failures": 8
        }
    }));
    key.circuit_breaker_by_format = Some(json!({
        "gemini:generate_content": {
            "open": true,
            "reason": "consecutive_failures_8",
            "next_probe_at_unix_secs": next_probe_at_unix_secs
        }
    }));
    key
}

#[test]
fn expired_circuit_probe_deadline_does_not_leave_pool_score_in_cooldown() {
    let now_unix_secs = 1_000;
    let key = sample_key_with_circuit_next_probe(900);

    let score = build_provider_key_pool_score_upsert(
        &key,
        "custom",
        None,
        now_unix_secs,
        PoolMemberScoreRules::default(),
    );

    assert_eq!(score.hard_state, PoolMemberHardState::Available);
}

#[test]
fn future_key_circuit_probe_deadline_does_not_drive_pool_score_cooldown() {
    let now_unix_secs = 1_000;
    let key = sample_key_with_circuit_next_probe(1_100);

    let score = build_provider_key_pool_score_upsert(
        &key,
        "custom",
        None,
        now_unix_secs,
        PoolMemberScoreRules::default(),
    );

    assert_eq!(score.hard_state, PoolMemberHardState::Available);
}
