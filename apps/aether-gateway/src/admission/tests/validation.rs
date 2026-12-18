use super::*;

#[tokio::test]
async fn positive_balance_allows_unbounded_output_request_without_cost_estimate() {
    let context = billing_context_with_pricing(
        Some(json!({
            "tiers": [{
                "up_to": null,
                "input_price_per_1m": 1.0,
                "output_price_per_1m": 2.0
            }]
        })),
        None,
        None,
        None,
    );
    for allow_wallet_overage in [false, true] {
        let state = state_with_quota_and_wallet(
            quota_availability(50.0, allow_wallet_overage),
            context.clone(),
        );
        let decision = decision_with_allowed_models(vec!["gpt-5".to_string()]);
        let plan = execution_plan(
            json!({
                "model": "gpt-5",
                "messages": [{"role": "user", "content": "hi"}],
                "stream": true
            }),
            "openai:chat",
        );

        let rejection = execution_plan_balance_capacity_rejection(
            &state,
            &decision,
            &plan,
            Some(&billing_report_context()),
        )
        .await
        .expect("quota rejection should resolve");

        assert_eq!(rejection, None);
    }
}

#[tokio::test]
async fn unlimited_wallet_capacity_ignores_exhausted_non_overage_quota() {
    let context = billing_context_with_pricing(None, None, None, None);
    let mut wallet = sample_wallet("user-1", 0.0);
    wallet.limit_mode = "unlimited".to_string();
    let state =
        state_with_quota_context_and_wallet(quota_availability(0.0, false), context, wallet);
    let decision = decision_with_allowed_models(vec!["gpt-5".to_string()]);
    let auth_context = decision
        .auth_context
        .as_ref()
        .expect("decision should include auth context");

    let capacity = available_balance_capacity_usd(&state, auth_context, false)
        .await
        .expect("capacity should resolve");

    assert_eq!(capacity, None);
}

#[tokio::test]
async fn positive_balance_does_not_allow_historical_invalid_processing_pricing() {
    let context = billing_context_with_pricing(
        Some(json!({
            "tiers": [{
                "up_to": null,
                "input_price_per_1m": 1.0,
                "output_price_per_1m": 2.0
            }],
            "processing_tiers": {
                "priority": {
                    "tiers": [{}],
                    "price_multiplier": -1.0
                }
            }
        })),
        None,
        None,
        None,
    );
    let state = state_with_quota_and_wallet(quota_availability(50.0, true), context);
    let decision = decision_with_allowed_models(vec!["gpt-5".to_string()]);
    let plan = execution_plan(
        json!({
            "model": "gpt-5",
            "messages": [{"role": "user", "content": "hi"}],
            "service_tier": "priority",
            "max_completion_tokens": 1
        }),
        "openai:chat",
    );

    let error = execution_plan_balance_capacity_rejection(
        &state,
        &decision,
        &plan,
        Some(&billing_report_context()),
    )
    .await
    .expect_err("invalid configured processing pricing must stop authorization");

    assert!(error
        .into_message()
        .contains("explicit catalog contains malformed or unrecognized prices"));
}

#[tokio::test]
async fn standalone_key_does_not_bypass_invalid_processing_pricing_validation() {
    let context = billing_context_with_pricing(
        Some(json!({
            "tiers": [{"up_to": null, "input_price_per_1m": 1.0}],
            "processing_tiers": {
                "priority": {"tiers": [{}], "price_multiplier": 2.0}
            }
        })),
        None,
        None,
        None,
    );
    let state = state_with_quota_and_wallet(quota_availability(50.0, true), context);
    let mut decision = decision_with_allowed_models(vec!["gpt-5".to_string()]);
    decision
        .auth_context
        .as_mut()
        .expect("auth context should exist")
        .api_key_is_standalone = true;
    let plan = execution_plan(
        json!({
            "model": "gpt-5",
            "messages": [{"role": "user", "content": "hi"}],
            "service_tier": "priority",
            "max_completion_tokens": 1
        }),
        "openai:chat",
    );

    let error = execution_plan_balance_capacity_rejection(
        &state,
        &decision,
        &plan,
        Some(&billing_report_context()),
    )
    .await
    .expect_err("standalone keys must still validate configured pricing");
    assert!(error
        .into_message()
        .contains("explicit catalog contains malformed or unrecognized prices"));
}

#[tokio::test]
async fn unlimited_wallet_does_not_bypass_invalid_processing_pricing_validation() {
    let context = billing_context_with_pricing(
        Some(json!({
            "tiers": [{"up_to": null, "input_price_per_1m": 1.0}],
            "processing_tiers": {
                "priority": {"tiers": [{}], "price_multiplier": 2.0}
            }
        })),
        None,
        None,
        None,
    );
    let state = state_with_quota_and_wallet(quota_availability(0.0, true), context);
    {
        let store = state
            .auth_wallet_store
            .as_ref()
            .expect("test wallet store should exist");
        let mut wallets = store.lock().expect("wallet store should lock");
        wallets
            .get_mut("wallet-user-1")
            .expect("test wallet should exist")
            .limit_mode = "unlimited".to_string();
    }
    let decision = decision_with_allowed_models(vec!["gpt-5".to_string()]);
    let plan = execution_plan(
        json!({
            "model": "gpt-5",
            "messages": [{"role": "user", "content": "hi"}],
            "service_tier": "priority",
            "max_completion_tokens": 1
        }),
        "openai:chat",
    );

    let error = execution_plan_balance_capacity_rejection(
        &state,
        &decision,
        &plan,
        Some(&billing_report_context()),
    )
    .await
    .expect_err("unlimited wallets must still validate configured pricing");
    assert!(error
        .into_message()
        .contains("explicit catalog contains malformed or unrecognized prices"));
}

#[tokio::test]
async fn standalone_and_unlimited_paths_keep_allowing_valid_pricing() {
    let valid_context = billing_context_with_pricing(
        Some(json!({
            "tiers": [{"up_to": null, "input_price_per_1m": 1.0}]
        })),
        None,
        None,
        None,
    );
    let plan = execution_plan(
        json!({
            "model": "gpt-5",
            "messages": [{"role": "user", "content": "hi"}],
            "max_completion_tokens": 1
        }),
        "openai:chat",
    );
    let report_context = billing_report_context();

    let standalone_state =
        state_with_quota_and_wallet(quota_availability(50.0, true), valid_context.clone());
    let mut standalone_decision = decision_with_allowed_models(vec!["gpt-5".to_string()]);
    standalone_decision
        .auth_context
        .as_mut()
        .expect("auth context should exist")
        .api_key_is_standalone = true;
    assert_eq!(
        execution_plan_balance_capacity_rejection(
            &standalone_state,
            &standalone_decision,
            &plan,
            Some(&report_context),
        )
        .await
        .expect("valid standalone pricing should resolve"),
        None
    );

    let unlimited_state = state_with_quota_and_wallet(quota_availability(0.0, true), valid_context);
    {
        let store = unlimited_state
            .auth_wallet_store
            .as_ref()
            .expect("test wallet store should exist");
        let mut wallets = store.lock().expect("wallet store should lock");
        wallets
            .get_mut("wallet-user-1")
            .expect("test wallet should exist")
            .limit_mode = "unlimited".to_string();
    }
    assert_eq!(
        execution_plan_balance_capacity_rejection(
            &unlimited_state,
            &decision_with_allowed_models(vec!["gpt-5".to_string()]),
            &plan,
            Some(&report_context),
        )
        .await
        .expect("valid unlimited-wallet pricing should resolve"),
        None
    );
}
