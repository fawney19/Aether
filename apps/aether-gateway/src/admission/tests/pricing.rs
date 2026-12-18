use super::*;

#[test]
fn daily_quota_estimate_falls_back_to_default_tiers_when_model_tiers_empty() {
    let context = billing_context_with_pricing(
        Some(json!({
            "tiers": [{
                "up_to": null,
                "input_price_per_1m": 3.0,
                "output_price_per_1m": 15.0
            }]
        })),
        Some(json!({})),
        None,
        None,
    );

    let estimate =
        estimate_from_billing_context(&context, "openai:chat", 1_000_000, Some(1_000_000))
            .expect("estimate should be bounded");

    assert_eq!(estimate, 18.75);
}

#[test]
fn daily_quota_estimate_applies_provider_key_rate_multiplier() {
    let context = billing_context_with_pricing(
        Some(json!({
            "tiers": [{
                "up_to": null,
                "input_price_per_1m": 1.0,
                "output_price_per_1m": 2.0
            }]
        })),
        None,
        Some(json!({ "openai:chat": 2.0 })),
        None,
    );

    let estimate =
        estimate_from_billing_context(&context, "openai:chat", 1_000_000, Some(1_000_000))
            .expect("estimate should be bounded");

    assert_eq!(estimate, 6.5);
}

#[tokio::test]
async fn charge_estimate_and_capacity_use_request_multiplier_without_key_cost_or_cache_leaks() {
    let context = billing_context_with_pricing(
        Some(json!({"tiers": [{
            "up_to": null,
            "input_price_per_1m": 0.0,
            "output_price_per_1m": 10.0
        }]})),
        None,
        Some(json!({"openai:chat": 2.0})),
        None,
    );
    let mut state = state_with_quota_and_wallet(quota_availability(15.0, false), context);
    Arc::make_mut(&mut state.frontdoor_runtime_guards).auth_capacity_cache_ttl =
        Duration::from_secs(60);
    let decision = decision_with_allowed_models(vec!["gpt-5".to_string()]);
    let plan = execution_plan(
        json!({"model": "gpt-5", "messages": [], "max_tokens": 1_000_000}),
        "openai:chat",
    );
    let legacy = billing_report_context();
    let mut discounted = legacy.clone();
    discounted["billing_multiplier_snapshot"] = json!({
        "version": 1,
        "factors": {"routing_group": 2.0, "promotion": 0.25},
        "multiplier": 0.5
    });
    let mut marked_up = legacy.clone();
    marked_up["billing_multiplier_snapshot"] = json!({
        "version": 1,
        "factors": {"routing_group": 3.0},
        "multiplier": 3.0
    });
    let mut legacy_group_snapshot = legacy.clone();
    legacy_group_snapshot["routing_group_billing_multiplier"] = json!(1.0);

    // Reuse the same cache for legacy Key cost, independent request
    // multipliers, and the old group-only snapshot representation.
    for (report_context, expected) in [
        (&legacy, 20.0),
        (&discounted, 5.0),
        (&marked_up, 30.0),
        (&legacy_group_snapshot, 10.0),
        (&discounted, 5.0),
        (&legacy, 20.0),
    ] {
        assert_eq!(
            estimate_execution_plan_cost_upper_bound_usd(&state, &plan, Some(report_context))
                .await
                .expect("charge estimate should resolve"),
            Some(expected)
        );
    }
    assert_eq!(
        execution_plan_balance_capacity_rejection(&state, &decision, &plan, Some(&discounted))
            .await
            .expect("discounted request capacity should resolve"),
        None
    );
    assert_eq!(
        execution_plan_balance_capacity_rejection(&state, &decision, &plan, Some(&marked_up))
            .await
            .expect("marked-up request capacity should resolve"),
        Some(GatewayLocalAuthRejection::BalanceDenied {
            remaining: Some(15.0)
        })
    );
}

#[tokio::test]
async fn charge_estimate_uses_base_price_when_provider_is_free_tier() {
    let context = billing_context_with_pricing(
        Some(json!({"tiers": [{
            "up_to": null,
            "input_price_per_1m": 0.0,
            "output_price_per_1m": 10.0
        }]})),
        None,
        Some(json!({"openai:chat": 0.0})),
        Some("free_tier"),
    );
    let state = state_with_quota_and_wallet(quota_availability(15.0, false), context);
    let plan = execution_plan(
        json!({"model": "gpt-5", "messages": [], "max_tokens": 1_000_000}),
        "openai:chat",
    );
    let mut report_context = billing_report_context();
    assert_eq!(
        estimate_execution_plan_cost_upper_bound_usd(&state, &plan, Some(&report_context))
            .await
            .expect("legacy free-tier estimate should resolve"),
        Some(0.0)
    );
    report_context["routing_group_billing_multiplier"] = json!(0.5);
    assert_eq!(
        estimate_execution_plan_cost_upper_bound_usd(&state, &plan, Some(&report_context))
            .await
            .expect("charge estimate should use the model base price"),
        Some(5.0)
    );
}

#[tokio::test]
async fn zero_charge_multiplier_bounds_unknown_cost_but_still_rejects_invalid_pricing() {
    let context = billing_context_with_pricing(
        Some(json!({"tiers": [{
            "up_to": null,
            "input_price_per_1m": 0.0,
            "output_price_per_1m": 10.0
        }]})),
        None,
        None,
        None,
    );
    let state = state_with_quota_and_wallet(quota_availability(0.0, false), context);
    let plan = execution_plan(json!({"model": "gpt-5", "messages": []}), "openai:chat");
    let mut report_context = billing_report_context();
    assert_eq!(
        estimate_execution_plan_cost_upper_bound_usd(&state, &plan, Some(&report_context))
            .await
            .expect("an unspecified output limit has no finite estimate"),
        None
    );
    report_context["billing_multiplier_snapshot"] = json!({
        "version": 1,
        "factors": {"routing_group": 0.0},
        "multiplier": 0.0
    });
    assert_eq!(
        estimate_execution_plan_cost_upper_bound_usd(&state, &plan, Some(&report_context))
            .await
            .expect("zero multiplier should bound the charge"),
        Some(0.0)
    );
    let invalid_context = billing_context_with_pricing(
        Some(json!({
            "tiers": [{"up_to": null, "input_price_per_1m": 1.0}],
            "processing_tiers": {
                "priority": {"tiers": [{}], "price_multiplier": -1.0}
            }
        })),
        None,
        None,
        None,
    );
    let invalid_state =
        state_with_quota_and_wallet(quota_availability(0.0, false), invalid_context);
    let invalid_plan = execution_plan(
        json!({"model": "gpt-5", "messages": [], "service_tier": "priority"}),
        "openai:chat",
    );
    assert!(estimate_execution_plan_cost_upper_bound_usd(
        &invalid_state,
        &invalid_plan,
        Some(&report_context)
    )
    .await
    .is_err());
}

#[test]
fn daily_quota_estimate_treats_free_tier_as_zero_cost() {
    let context = billing_context_with_pricing(
        Some(json!({
            "tiers": [{
                "up_to": null,
                "input_price_per_1m": 3.0,
                "output_price_per_1m": 15.0
            }]
        })),
        None,
        Some(json!({ "openai:chat": 10.0 })),
        Some("free_tier"),
    );

    let estimate =
        estimate_from_billing_context(&context, "openai:chat", 1_000_000, Some(1_000_000))
            .expect("estimate should be bounded");

    assert_eq!(estimate, 0.0);
}

#[test]
fn authorization_cache_keys_separate_price_basis_bounds_and_validation() {
    let plan = execution_plan(
        json!({"model": "gpt-5", "service_tier":"priority"}),
        "openai:responses",
    );
    let context = billing_report_context();
    let lookup = PricingLookup::for_plan(&plan, Some(&context)).unwrap();
    let bounds = aether_billing::AuthorizationBounds {
        task_type: "chat",
        input_tokens: 100,
        max_output_tokens: Some(10),
    };
    let key = lookup.estimate_key("openai:responses", bounds, None, false);
    assert_ne!(
        key,
        lookup.estimate_key("openai:responses", bounds, Some(30), false)
    );
    assert_ne!(
        key,
        lookup.estimate_key("openai:responses", bounds, None, true)
    );
    assert_ne!(key, lookup.validation_key());
    let larger = aether_billing::AuthorizationBounds {
        input_tokens: 101,
        ..bounds
    };
    assert_ne!(
        key,
        lookup.estimate_key("openai:responses", larger, None, false)
    );
}

#[test]
fn authorization_keys_preserve_field_boundaries_for_unusual_model_names() {
    let plan = execution_plan(json!({}), "openai:chat");
    let a = json!({"model_id":"a\u{1f}b", "global_model_name":"c"});
    let b = json!({"model_id":"a", "global_model_name":"b\u{1f}c"});
    let first = PricingLookup::for_plan(&plan, Some(&a)).unwrap();
    let second = PricingLookup::for_plan(&plan, Some(&b)).unwrap();
    assert_ne!(first.validation_key(), second.validation_key());
}
