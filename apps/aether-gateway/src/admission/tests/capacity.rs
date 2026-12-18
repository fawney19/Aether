use super::*;

#[tokio::test]
async fn admin_bypass_limits_does_not_skip_unbounded_zero_balance_capacity() {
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
    let state = state_with_quota_and_wallet(quota_availability(0.0, false), context);
    let mut decision = decision_with_allowed_models(vec!["gpt-5".to_string()]);
    if let Some(auth_context) = decision.auth_context.as_mut() {
        auth_context.admin_bypass_limits = true;
    }
    let plan = execution_plan(
        json!({
            "model": "gpt-5",
            "messages": [{"role": "user", "content": "hi"}],
            "stream": true
        }),
        "openai:chat",
    );
    let report_context = billing_report_context();

    let rejection =
        execution_plan_balance_capacity_rejection(&state, &decision, &plan, Some(&report_context))
            .await
            .expect("quota rejection should resolve");

    assert_eq!(
        rejection,
        Some(GatewayLocalAuthRejection::BalanceDenied {
            remaining: Some(0.0),
        })
    );
}

#[tokio::test]
async fn zero_balance_allows_a_proven_free_tier_execution_plan() {
    let context = billing_context_with_pricing(
        Some(json!({
            "tiers": [{
                "up_to": null,
                "input_price_per_1m": 100.0,
                "output_price_per_1m": 100.0
            }]
        })),
        None,
        None,
        Some("free_tier"),
    );
    let state = state_with_quota_and_wallet(quota_availability(0.0, false), context);
    let decision = decision_with_allowed_models(vec!["gpt-5".to_string()]);
    let plan = execution_plan(
        json!({
            "model": "gpt-5",
            "messages": [{"role": "user", "content": "hi"}],
            "max_completion_tokens": 1_000_000
        }),
        "openai:chat",
    );
    let report_context = billing_report_context();

    let rejection =
        execution_plan_balance_capacity_rejection(&state, &decision, &plan, Some(&report_context))
            .await
            .expect("free tier capacity check should resolve");

    assert_eq!(rejection, None);
}

#[tokio::test]
async fn finalized_chat_output_fields_and_choice_count_bound_capacity() {
    let context = billing_context_with_pricing(
        Some(json!({
            "tiers": [{
                "up_to": null,
                "input_price_per_1m": 0.0,
                "output_price_per_1m": 20.0
            }]
        })),
        None,
        None,
        None,
    );
    let state = state_with_quota_and_wallet(quota_availability(50.0, false), context);
    let decision = decision_with_allowed_models(vec!["gpt-5".to_string()]);
    let plan = execution_plan(
        json!({
            "model": "gpt-5",
            "messages": [{"role": "user", "content": "hi"}],
            "max_tokens": 1,
            "max_completion_tokens": 1_000_000,
            "n": 3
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

    assert_eq!(
        rejection,
        Some(GatewayLocalAuthRejection::BalanceDenied {
            remaining: Some(50.0),
        })
    );
}

#[tokio::test]
async fn stateful_responses_request_skips_unprovable_capacity_rejection() {
    let context = billing_context_with_pricing(
        Some(json!({
            "tiers": [{
                "up_to": null,
                "input_price_per_1m": 100.0,
                "output_price_per_1m": 100.0
            }]
        })),
        None,
        None,
        None,
    );
    let state = state_with_quota_and_wallet(quota_availability(0.01, false), context);
    let decision = decision_with_allowed_models(vec!["gpt-5".to_string()]);
    let plan = execution_plan(
        json!({
            "model": "gpt-5",
            "input": "continue",
            "previous_response_id": "resp_123",
            "max_output_tokens": 1_000_000
        }),
        "openai:responses",
    );
    let report_context = billing_report_context();

    let rejection =
        execution_plan_balance_capacity_rejection(&state, &decision, &plan, Some(&report_context))
            .await
            .expect("stateful request capacity check should resolve");

    assert_eq!(rejection, None);
}

#[tokio::test]
async fn stateful_unavailable_estimate_still_rejects_invalid_processing_pricing() {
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
                    "price_multiplier": 2.0
                }
            }
        })),
        None,
        None,
        None,
    );
    let state = state_with_quota_and_wallet(quota_availability(1.0, false), context);
    let decision = decision_with_allowed_models(vec!["gpt-5".to_string()]);
    let plan = execution_plan(
        json!({
            "model": "gpt-5",
            "input": "continue",
            "previous_response_id": "resp_123",
            "service_tier": "priority",
            "max_output_tokens": 1
        }),
        "openai:responses",
    );

    let error = execution_plan_balance_capacity_rejection(
        &state,
        &decision,
        &plan,
        Some(&billing_report_context()),
    )
    .await
    .expect_err("unavailable estimates must still validate configured processing pricing");

    assert!(error
        .into_message()
        .contains("explicit catalog contains malformed or unrecognized prices"));
}

#[tokio::test]
async fn wallet_overage_policy_extends_known_cost_capacity_when_enabled() {
    let context = billing_context_with_pricing(
        Some(json!({
            "tiers": [{
                "up_to": null,
                "input_price_per_1m": 0.0,
                "output_price_per_1m": 70.0
            }]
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
            "max_tokens": 1_000_000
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

#[tokio::test]
async fn plan_recovery_wallet_fallback_cannot_spend_available_daily_quota() {
    let context = billing_context_with_pricing(
        Some(
            json!({"tiers": [{"up_to": null, "input_price_per_1m": 0.0, "output_price_per_1m": 70.0}]}),
        ),
        None,
        None,
        None,
    );
    let state = state_with_quota_and_wallet(quota_availability(50.0, true), context);
    let decision = decision_with_allowed_models(vec!["gpt-5".to_string()]);
    let plan = execution_plan(
        json!({"model": "gpt-5", "messages": [{"role": "user", "content": "hi"}], "max_tokens": 1_000_000}),
        "openai:chat",
    );
    let mut report_context = billing_report_context();
    report_context["plan_wallet_fallback"] = json!(true);
    let rejection =
        execution_plan_balance_capacity_rejection(&state, &decision, &plan, Some(&report_context))
            .await
            .unwrap();
    assert_eq!(
        rejection,
        Some(GatewayLocalAuthRejection::BalanceDenied {
            remaining: Some(30.0)
        })
    );
}
