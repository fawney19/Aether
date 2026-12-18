use super::*;
use futures_util::FutureExt;

fn counted_pricing_state() -> (AppState, Arc<AtomicUsize>, Arc<AtomicUsize>) {
    let context = billing_context_with_pricing(
        Some(json!({
            "tiers": [{
                "up_to": null,
                "input_price_per_1m": 0.0,
                "output_price_per_1m": 60.0
            }]
        })),
        None,
        None,
        None,
    );
    let quota_calls = Arc::new(AtomicUsize::new(0));
    let model_context_calls = Arc::new(AtomicUsize::new(0));
    let candidate_repository =
        Arc::new(InMemoryMinimalCandidateSelectionReadRepository::seed(vec![
            sample_row(),
        ]));
    let billing_repository = Arc::new(FixedBillingReadRepository::with_counters(
        quota_availability(1.0, true),
        context,
        Arc::clone(&quota_calls),
        Arc::clone(&model_context_calls),
    ));
    let mut preferences =
        aether_data_contracts::repository::users::StoredUserPreferenceRecord::default_for_user(
            "user-1",
        );
    preferences.allow_wallet_overage = true;
    let data = GatewayDataState::with_minimal_candidate_selection_and_billing_for_tests(
        candidate_repository,
        billing_repository,
    )
    .with_user_preferences_for_tests([preferences]);
    let state = AppState::new()
        .expect("state should build")
        .with_data_state_for_tests(data)
        .with_auth_wallets_for_tests(vec![sample_wallet("user-1", 30.0)]);
    (state, quota_calls, model_context_calls)
}

#[tokio::test]
async fn attempt_quote_is_reused_with_cache_disabled_and_recomputed_on_retry() {
    let (mut state, quota_calls, model_calls) = counted_pricing_state();
    Arc::make_mut(&mut state.frontdoor_runtime_guards).auth_capacity_cache_ttl = Duration::ZERO;
    state.auth_snapshot_load_gate = Some(Arc::new(ConcurrencyGate::new("test_attempt_quote", 1)));
    let decision = decision_with_allowed_models(vec!["gpt-5".to_string()]);
    let mut plan = execution_plan(
        json!({"model": "gpt-5", "messages": [], "max_tokens": 100_000}),
        "openai:chat",
    );
    plan.candidate_id = None;
    let mut context = billing_report_context();
    let pricing = crate::admission::AttemptPricing::new(&plan, Some(&context));
    let result = tokio::time::timeout(
        Duration::from_secs(3),
        pricing.check_balance(&state, &decision, None),
    )
    .await
    .expect("quota and wallet reads must share a single database slot without deadlock")
    .expect("balance check");
    assert_eq!(result, None);
    assert_eq!(model_calls.load(Ordering::Acquire), 1);
    assert_eq!(quota_calls.load(Ordering::Acquire), 1);

    let occupied = state
        .acquire_auth_snapshot_load_gate()
        .await
        .unwrap()
        .unwrap();
    let estimate = pricing.into_estimate();
    plan.candidate_id = Some("candidate-1".into());
    context["candidate_id"] = json!("candidate-1");
    let pricing = estimate.after_candidate_registration(&plan, Some(&context));
    assert_eq!(
        pricing
            .upper_bound_usd(&state)
            .now_or_never()
            .expect("the reserved quote is ready")
            .expect("reserve"),
        Some(6.0)
    );
    assert_eq!(model_calls.load(Ordering::Acquire), 1);

    drop(occupied);

    // A retry on another key cannot hit the data layer's independent
    // model-context cache, even with the same provider and model.
    plan.candidate_id = Some("candidate-2".into());
    plan.key_id = "key-2".into();
    context["candidate_id"] = json!("candidate-2");
    context["billing_multiplier_snapshot"] = json!({
        "version": 1, "factors": {"promotion": 0.5}, "multiplier": 0.5
    });
    let retry = crate::admission::AttemptPricing::new(&plan, Some(&context));
    assert_eq!(
        retry.upper_bound_usd(&state).await.expect("retry"),
        Some(3.0)
    );
    assert_eq!(model_calls.load(Ordering::Acquire), 2);
}

#[tokio::test]
async fn unlimited_wallet_with_a_plan_cap_loads_the_price_only_once() {
    use crate::admission::plan::PlanUsageReservationContext;
    use aether_admission::plans::{EffectiveCostRule, EffectivePlanUsagePolicy};
    use aether_data_contracts::repository::billing::UsagePolicyWindow;

    let (state, _, model_calls) = counted_pricing_state();
    let mut wallet = sample_wallet("user-1", 0.0);
    wallet.limit_mode = "unlimited".to_string();
    let mut state = state.with_auth_wallets_for_tests([wallet]);
    state.auth_snapshot_load_gate = Some(Arc::new(ConcurrencyGate::new("test_unlimited_quote", 1)));
    Arc::make_mut(&mut state.frontdoor_runtime_guards).auth_capacity_cache_ttl = Duration::ZERO;
    let decision = decision_with_allowed_models(vec!["gpt-5".to_string()]);
    let policy = EffectivePlanUsagePolicy {
        cost_rules: vec![EffectiveCostRule {
            identity: "hourly".into(),
            window: UsagePolicyWindow::Rolling { seconds: 3600 },
            limit_cost_units: 1_000_000_000,
            entitlement_period: None,
        }],
        ..Default::default()
    };
    let reservation = PlanUsageReservationContext::for_test("user-1", "test", 2000, policy);
    let plan = execution_plan(
        json!({"model":"gpt-5","messages":[],"max_tokens":100_000}),
        "openai:chat",
    );
    let context = billing_report_context();
    let pricing = crate::admission::AttemptPricing::new(&plan, Some(&context));
    assert_eq!(
        pricing
            .check_balance(&state, &decision, Some(reservation.snapshot()))
            .await
            .unwrap(),
        None
    );
    // Occupy the only slot. A second price lookup would block even on a
    // model-context cache hit. Reading the captured quote must be immediate.
    let _occupied = state
        .acquire_auth_snapshot_load_gate()
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        pricing
            .upper_bound_usd(&state)
            .now_or_never()
            .expect("already priced")
            .unwrap(),
        Some(6.0)
    );
    assert_eq!(model_calls.load(Ordering::Acquire), 1);
}

#[tokio::test]
async fn auth_capacity_reuses_quota_wallet_and_cost_estimate_within_ttl() {
    let (state, quota_calls, model_context_calls) = counted_pricing_state();
    let decision = decision_with_allowed_models(vec!["gpt-5".to_string()]);
    let plan = execution_plan(
        json!({
            "model": "gpt-5",
            "messages": [{"role": "user", "content": "hi"}],
            "max_tokens": 100_000
        }),
        "openai:chat",
    );
    let report_context = billing_report_context();

    let first =
        execution_plan_balance_capacity_rejection(&state, &decision, &plan, Some(&report_context))
            .await
            .expect("first auth capacity check should resolve");

    assert_eq!(first, None);
    assert_eq!(quota_calls.load(Ordering::Acquire), 1);
    assert_eq!(model_context_calls.load(Ordering::Acquire), 1);

    let store = state
        .auth_wallet_store
        .as_ref()
        .expect("test wallet store should exist");
    {
        let mut wallets = store.lock().expect("wallet store should lock");
        let wallet = wallets
            .get_mut("wallet-user-1")
            .expect("test wallet should exist");
        wallet.balance = 0.0;
        wallet.gift_balance = 0.0;
    }

    let cached =
        execution_plan_balance_capacity_rejection(&state, &decision, &plan, Some(&report_context))
            .await
            .expect("cached auth capacity check should resolve");

    assert_eq!(cached, None);
    assert_eq!(quota_calls.load(Ordering::Acquire), 1);
    assert_eq!(model_context_calls.load(Ordering::Acquire), 1);

    state.invalidate_auth_context_cache();

    let refreshed =
        execution_plan_balance_capacity_rejection(&state, &decision, &plan, Some(&report_context))
            .await
            .expect("refreshed auth capacity check should resolve");

    assert_eq!(
        refreshed,
        Some(GatewayLocalAuthRejection::BalanceDenied {
            remaining: Some(1.0),
        })
    );
    assert_eq!(quota_calls.load(Ordering::Acquire), 2);
}

#[tokio::test]
async fn standalone_auth_capacity_reuses_pricing_validation_within_ttl() {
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
    let quota_calls = Arc::new(AtomicUsize::new(0));
    let model_context_calls = Arc::new(AtomicUsize::new(0));
    let candidate_repository =
        Arc::new(InMemoryMinimalCandidateSelectionReadRepository::seed(vec![
            sample_row(),
        ]));
    let billing_repository = Arc::new(FixedBillingReadRepository::with_counters(
        quota_availability(1.0, true),
        context,
        Arc::clone(&quota_calls),
        Arc::clone(&model_context_calls),
    ));
    let data = GatewayDataState::with_minimal_candidate_selection_and_billing_for_tests(
        candidate_repository,
        billing_repository,
    );
    let state = AppState::new()
        .expect("state should build")
        .with_data_state_for_tests(data);
    let mut decision = decision_with_allowed_models(vec!["gpt-5".to_string()]);
    decision
        .auth_context
        .as_mut()
        .expect("auth context should exist")
        .api_key_is_standalone = true;
    let plan = execution_plan(
        json!({
            "model": "gpt-5",
            "messages": [{"role": "user", "content": "hi"}]
        }),
        "openai:chat",
    );
    let report_context = billing_report_context();

    for _ in 0..2 {
        assert_eq!(
            execution_plan_balance_capacity_rejection(
                &state,
                &decision,
                &plan,
                Some(&report_context),
            )
            .await
            .expect("standalone pricing validation should resolve"),
            None
        );
    }
    assert_eq!(quota_calls.load(Ordering::Acquire), 0);
    assert_eq!(model_context_calls.load(Ordering::Acquire), 1);

    let cache_key = PricingLookup::for_plan(&plan, Some(&report_context))
        .unwrap()
        .validation_key();
    assert_eq!(
        state.auth_request_cost_upper_bound_cache.get(
            &cache_key,
            state.frontdoor_runtime_guards.auth_capacity_cache_ttl,
        ),
        Some(Some(0.0))
    );
    state.invalidate_provider_routing_caches();
    assert_eq!(
        state.auth_request_cost_upper_bound_cache.get(
            &cache_key,
            state.frontdoor_runtime_guards.auth_capacity_cache_ttl,
        ),
        None
    );
}
