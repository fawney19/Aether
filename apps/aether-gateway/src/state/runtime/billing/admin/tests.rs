use std::sync::Arc;
use std::time::Duration;

use aether_crypto::{encrypt_python_fernet_plaintext, DEVELOPMENT_ENCRYPTION_KEY};
use aether_data_contracts::repository::billing::{
    BillingReadRepository, PaymentGatewayConfigWriteInput,
};
use aether_data_runtime::repository::billing::InMemoryBillingReadRepository;
use serde_json::json;

use super::{
    AdminBillingCollectorWriteInput, AdminBillingRuleWriteInput, AppState, LocalMutationOutcome,
};
use crate::data::GatewayDataState;

const CACHE_KEY: &str = "billing-mutation-test";

fn rule_input() -> AdminBillingRuleWriteInput {
    AdminBillingRuleWriteInput {
        name: "chat-input".to_string(),
        task_type: "chat".to_string(),
        global_model_id: Some("global-model".to_string()),
        model_id: Some("model-1".to_string()),
        expression: "input_tokens * 0.01".to_string(),
        variables: json!({"base": 1}),
        dimension_mappings: json!({"input_tokens": "input_tokens"}),
        is_enabled: true,
    }
}

fn collector_input(dimension_name: &str) -> AdminBillingCollectorWriteInput {
    AdminBillingCollectorWriteInput {
        api_format: "openai".to_string(),
        task_type: "chat".to_string(),
        dimension_name: dimension_name.to_string(),
        source_type: "request".to_string(),
        source_path: Some("usage.input_tokens".to_string()),
        value_type: "float".to_string(),
        transform_expression: None,
        default_value: None,
        priority: 10,
        is_enabled: true,
    }
}

fn prime_cache(state: &AppState) {
    state.auth_request_cost_upper_bound_cache.insert(
        CACHE_KEY.to_string(),
        Some(1.0),
        Duration::from_secs(60),
    );
    assert!(state
        .auth_request_cost_upper_bound_cache
        .get(&CACHE_KEY.to_string(), Duration::from_secs(60),)
        .is_some());
}

fn assert_cache_cleared(state: &AppState) {
    assert_eq!(
        state
            .auth_request_cost_upper_bound_cache
            .get(&CACHE_KEY.to_string(), Duration::from_secs(60),),
        None
    );
}

#[tokio::test]
async fn applied_admin_billing_mutations_clear_auth_cost_cache() {
    let state = AppState::new().expect("app state should build");

    prime_cache(&state);
    let created_rule = state
        .create_admin_billing_rule(&rule_input())
        .await
        .expect("rule create should succeed");
    let rule_id = match created_rule {
        LocalMutationOutcome::Applied(record) => record.id,
        other => panic!("expected applied rule create, got {other:?}"),
    };
    assert_cache_cleared(&state);

    prime_cache(&state);
    let updated_rule = state
        .update_admin_billing_rule(&rule_id, &rule_input())
        .await
        .expect("rule update should succeed");
    assert!(matches!(updated_rule, LocalMutationOutcome::Applied(_)));
    assert_cache_cleared(&state);

    prime_cache(&state);
    let created_collector = state
        .create_admin_billing_collector(&collector_input("latency"))
        .await
        .expect("collector create should succeed");
    let collector_id = match created_collector {
        LocalMutationOutcome::Applied(record) => record.id,
        other => panic!("expected applied collector create, got {other:?}"),
    };
    assert_cache_cleared(&state);

    prime_cache(&state);
    let updated_collector = state
        .update_admin_billing_collector(&collector_id, &collector_input("latency"))
        .await
        .expect("collector update should succeed");
    assert!(matches!(
        updated_collector,
        LocalMutationOutcome::Applied(_)
    ));
    assert_cache_cleared(&state);

    prime_cache(&state);
    let applied_preset = state
        .apply_admin_billing_preset("test", "merge", &[collector_input("images")])
        .await
        .expect("preset apply should succeed");
    assert!(matches!(applied_preset, LocalMutationOutcome::Applied(_)));
    assert_cache_cleared(&state);
}

#[tokio::test]
async fn non_applied_admin_billing_mutation_keeps_auth_cost_cache() {
    let state = AppState::new().expect("app state should build");
    prime_cache(&state);

    let outcome = state
        .update_admin_billing_rule("missing", &rule_input())
        .await
        .expect("missing rule update should return a local outcome");
    assert_eq!(outcome, LocalMutationOutcome::NotFound);
    assert!(state
        .auth_request_cost_upper_bound_cache
        .get(&CACHE_KEY.to_string(), Duration::from_secs(60),)
        .is_some());
}

#[tokio::test]
async fn gateway_lookup_lazily_migrates_legacy_secret_without_touching_other_fields() {
    let repository = Arc::new(InMemoryBillingReadRepository::default());
    let legacy = encrypt_python_fernet_plaintext(
        DEVELOPMENT_ENCRYPTION_KEY,
        r#"{"secret_key":"legacy-value"}"#,
    )
    .expect("legacy secret should encrypt");
    repository
        .upsert_payment_gateway_config(&PaymentGatewayConfigWriteInput {
            provider: "stripe".to_string(),
            enabled: true,
            endpoint_url: "https://api.stripe.com".to_string(),
            callback_base_url: Some("https://example.com".to_string()),
            merchant_id: "merchant".to_string(),
            merchant_key_encrypted: Some(legacy),
            preserve_existing_secret: false,
            pay_currency: "USD".to_string(),
            usd_exchange_rate: 1.0,
            min_recharge_usd: 1.0,
            channels_json: json!({"channels": []}),
        })
        .await
        .expect("gateway seed should succeed");
    let before = repository
        .find_payment_gateway_config("stripe")
        .await
        .expect("gateway lookup should succeed")
        .expect("gateway should exist");
    let data = GatewayDataState::with_billing_reader_for_tests(repository.clone())
        .with_encryption_key_for_tests(DEVELOPMENT_ENCRYPTION_KEY);
    let state = AppState::new()
        .expect("app state should build")
        .with_data_state_for_tests(data);

    let migrated = state
        .find_payment_gateway_config("stripe")
        .await
        .expect("gateway migration should succeed")
        .expect("gateway should exist");
    assert!(migrated
        .merchant_key_encrypted
        .as_deref()
        .is_some_and(|value| value.starts_with("aether-payment-gateway-secret-v3:")));
    let stored = repository
        .find_payment_gateway_config("stripe")
        .await
        .expect("gateway lookup should succeed")
        .expect("gateway should exist");
    assert_eq!(stored, migrated);
    assert_eq!(stored.updated_at_unix_secs, before.updated_at_unix_secs);
    assert_eq!(stored.endpoint_url, before.endpoint_url);
    assert_eq!(stored.channels_json, before.channels_json);
}
