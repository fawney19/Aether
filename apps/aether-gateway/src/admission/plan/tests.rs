use super::requests::check_and_acquire_compiled_plan_usage_policy;
use super::reservations::{
    build_usage_policy_cost_release_input, ensure_cost_policy_usage_runtime_enabled,
};
use super::*;
use aether_admission::plans::EffectiveCostRule;
use serde_json::json;

fn fallback_test_state(enabled: bool, balance: f64) -> AppState {
    use aether_data_contracts::repository::billing::StoredBillingModelContext;
    use aether_data_runtime::repository::billing::InMemoryBillingReadRepository;
    use aether_data_runtime::repository::settlement::InMemorySettlementRepository;
    use aether_data_runtime::repository::usage::InMemoryUsageReadRepository;
    use aether_data_runtime::repository::wallet::{InMemoryWalletRepository, StoredWalletSnapshot};
    let wallet = StoredWalletSnapshot::new(
        "wallet-user-1".into(),
        Some("user-1".into()),
        None,
        balance,
        0.0,
        "finite".into(),
        "USD".into(),
        "active".into(),
        0.0,
        0.0,
        0.0,
        0.0,
        100,
    )
    .unwrap();
    let mut preferences = crate::GatewayUserPreferenceView::default_for_user("user-1");
    preferences.allow_wallet_overage = enabled;
    let data = crate::data::GatewayDataState::with_usage_billing_and_wallet_for_tests(
        Arc::new(InMemoryUsageReadRepository::default()),
        Arc::new(InMemoryBillingReadRepository::seed([
            StoredBillingModelContext::new(
                "provider-1".into(),
                None,
                Some("key-1".into()),
                None,
                None,
                "global-model-1".into(),
                "gpt-5".into(),
                None,
                Some(0.25),
                None,
                Some("model-1".into()),
                Some("gpt-5".into()),
                None,
                None,
                None,
            )
            .unwrap(),
        ])),
        Arc::new(InMemoryWalletRepository::seed([wallet])),
    )
    .with_settlement_writer_for_tests(Arc::new(InMemorySettlementRepository::default()))
    .with_user_preferences_for_tests([preferences.into()]);
    AppState::new()
        .unwrap()
        .with_data_state_for_tests(data)
        .with_usage_runtime_for_tests(crate::usage::UsageRuntimeConfig {
            enabled: true,
            ..Default::default()
        })
}

fn fallback_test_auth() -> crate::identity::GatewayControlAuthContext {
    crate::identity::GatewayControlAuthContext {
        user_id: "user-1".into(),
        api_key_id: "api-key-1".into(),
        username: None,
        api_key_name: None,
        balance_remaining: None,
        access_allowed: true,
        user_rate_limit: None,
        api_key_rate_limit: None,
        api_key_is_standalone: false,
        admin_bypass_limits: false,
        local_rejection: None,
        allowed_models: None,
        ip_rules: None,
        verified_api_key_hash: None,
    }
}

fn fallback_test_policy(short_limit: u64) -> EffectivePlanUsagePolicy {
    compile_effective_policy(&[entitlement("ent-1", json!([{
            "type":"usage_policy", "rules":[
                {"metric":"request_count","window":{"kind":"rolling","seconds":3600},"limit":1},
                {"metric":"request_count","window":{"kind":"rolling","seconds":60},"limit":short_limit},
                {"metric":"concurrency","window":{"kind":"concurrent"},"limit":1}
            ]
        }]))], 2_000).unwrap()
}

#[tokio::test]
async fn wallet_fallback_requires_opt_in_and_actual_wallet_capacity() {
    let auth = fallback_test_auth();
    assert!(
        !wallet_fallback_available(&fallback_test_state(false, 20.0), &auth, None)
            .await
            .unwrap()
    );
    assert!(
        !wallet_fallback_available(&fallback_test_state(true, 0.0), &auth, None)
            .await
            .unwrap()
    );
    let state = fallback_test_state(true, 20.0);
    assert!(wallet_fallback_available(&state, &auth, Some(20.0))
        .await
        .unwrap());
    assert!(!wallet_fallback_available(&state, &auth, Some(20.01))
        .await
        .unwrap());
}

#[tokio::test]
async fn wallet_fallback_preserves_short_limits_and_concurrency() {
    let state = fallback_test_state(true, 20.0);
    let auth = fallback_test_auth();
    let policy = fallback_test_policy(2);
    let mut quota_only_policy = policy.clone();
    quota_only_policy.concurrency_limit = None;
    let (permit, fallback) = check_and_acquire_compiled_plan_usage_policy(
        &state,
        &auth,
        &quota_only_policy,
        "first",
        2_000_000,
    )
    .await
    .unwrap();
    assert!(!fallback);
    drop(permit);
    let (permit, fallback) =
        check_and_acquire_compiled_plan_usage_policy(&state, &auth, &policy, "second", 2_000_001)
            .await
            .unwrap();
    assert!(fallback);
    // The fallback turn retains the concurrency permit; this is the exact
    // protection we need to assert. A third turn cannot enter concurrently.
    assert!(matches!(
        check_and_acquire_compiled_plan_usage_policy(
            &state,
            &auth,
            &policy,
            "concurrent",
            2_000_002
        )
        .await,
        Err(PlanUsageAdmissionError::Runtime(
            RuntimeSemaphoreError::Saturated { .. }
        ))
    ));
    drop(permit);
    assert!(matches!(
        check_and_acquire_compiled_plan_usage_policy(
            &state,
            &auth,
            &quota_only_policy,
            "third",
            2_000_003
        )
        .await,
        Err(PlanUsageAdmissionError::Rejected(
            PlanUsagePolicyRejection {
                retry_after: 1..=60,
                ..
            }
        ))
    ));
}

#[tokio::test]
async fn disabled_wallet_fallback_keeps_long_window_rejection() {
    let state = fallback_test_state(false, 20.0);
    let auth = fallback_test_auth();
    let mut policy = fallback_test_policy(10);
    // This assertion exercises durable quota; concurrency is tested separately.
    policy.concurrency_limit = None;
    let (permit, _) =
        check_and_acquire_compiled_plan_usage_policy(&state, &auth, &policy, "first", 2_000_000)
            .await
            .unwrap();
    drop(permit);
    assert!(matches!(
        check_and_acquire_compiled_plan_usage_policy(&state, &auth, &policy, "second", 2_000_001)
            .await,
        Err(PlanUsageAdmissionError::Rejected(_))
    ));
}

#[test]
fn wallet_fallback_snapshot_survives_http_and_websocket_retries_without_cost_rules() {
    let snapshot =
        PlanUsagePolicySnapshot::with_admission("user-1", Arc::default(), 2_000, "event", true)
            .unwrap();
    assert!(snapshot.clone().uses_wallet_fallback());
    let fallback = snapshot.new_reservation_context();
    assert!(fallback.uses_wallet_fallback());
    assert!(!snapshot.requires_cost_reservation());
    assert!(fallback.token().is_empty());
}

#[tokio::test]
async fn exhausted_daily_quota_wallet_fallback_does_not_consume_long_plan_windows() {
    use aether_data_contracts::repository::billing::UserDailyQuotaAvailabilityRecord;
    let state = fallback_test_state(true, 20.0);
    let auth = fallback_test_auth();
    let mut policy = fallback_test_policy(10);
    policy.concurrency_limit = None;
    state.auth_daily_quota_availability_cache.insert(
        "user-1".into(),
        Some(UserDailyQuotaAvailabilityRecord {
            has_active_daily_quota: true,
            total_quota_usd: 10.0,
            used_usd: 10.0,
            remaining_usd: 0.0,
            allow_wallet_overage: true,
        }),
        Duration::from_secs(60),
    );
    let (_, fallback) = check_and_acquire_compiled_plan_usage_policy(
        &state,
        &auth,
        &policy,
        "paid-request",
        2_000_000,
    )
    .await
    .unwrap();
    assert!(fallback);
    // After the daily allowance recovers, the paid request must not exhaust
    // the independent long-window plan request allowance.
    state.auth_daily_quota_availability_cache.clear();
    let (_, fallback) = check_and_acquire_compiled_plan_usage_policy(
        &state,
        &auth,
        &policy,
        "plan-request",
        2_000_001,
    )
    .await
    .unwrap();
    assert!(!fallback);
}

fn cost_test_plan() -> aether_contracts::ExecutionPlan {
    aether_contracts::ExecutionPlan {
        target: Default::default(),
        request_id: "request-cost".into(),
        candidate_id: None,
        provider_name: Some("provider".into()),
        provider_id: "provider-1".into(),
        endpoint_id: "endpoint-1".into(),
        key_id: "key-1".into(),
        method: "POST".into(),
        url: "https://example.com/v1/chat/completions".into(),
        headers: Default::default(),
        content_type: Some("application/json".into()),
        content_encoding: None,
        body: aether_contracts::RequestBody::from_json(
            json!({"model":"gpt-5","messages":[],"max_tokens":16}),
        ),
        stream: false,
        client_api_format: "openai:chat".into(),
        provider_api_format: "openai:chat".into(),
        model_name: Some("gpt-5".into()),
        proxy: None,
        transport_profile: None,
        timeouts: None,
    }
}

#[tokio::test]
async fn only_the_successfully_reserved_attempt_can_be_released_by_http_clones() {
    let state = fallback_test_state(false, 20.0);
    let decision =
        crate::tests::support::ai_request::decision_with_allowed_models(vec!["gpt-5".to_string()]);
    let policy = compile_effective_policy(&[entitlement("ent-cost", json!([{
        "type":"usage_policy","rules":[
            {"metric":"actual_cost_usd","window":{"kind":"rolling","seconds":3600},"limit":1.0}
        ]
    }]))], 2_000).unwrap();
    let rule = runtime_cost_rule(&policy.cost_rules[0], 2_000).unwrap();
    let snapshot = PlanUsagePolicySnapshot::for_admission("user-1", policy, 2_000).unwrap();
    let reservation = snapshot.new_reservation_context();
    let cloned = reservation.clone();
    let mut plan = cost_test_plan();
    let context = json!({"model_id":"model-1","global_model_name":"gpt-5"});
    let pricing = AttemptPricing::new(&plan, Some(&context));
    assert_eq!(
        reserve_admitted_http_plan_usage_policy_cost(
            &state,
            &decision,
            &pricing,
            Some(&reservation)
        )
        .await
        .unwrap(),
        None
    );
    assert!(cloned.active.lock().unwrap().is_some());

    // Drop the original attempt and release from an independent lifecycle.
    let original_id = std::mem::replace(&mut plan.request_id, "unreserved-retry".into());
    drop(plan);
    tokio::join!(
        reservation.release_active(&state, "failure"),
        cloned.release_active(&state, "cleanup")
    );
    assert!(reservation.active.lock().unwrap().is_none());
    let result = state
        .data
        .reserve_usage_policy_cost(ReserveUsagePolicyCostInput {
            request_id: original_id,
            subject_id: "user-1".into(),
            reservation_token: cloned.token().into(),
            admitted_at_unix_secs: 2_000,
            reserved_cost_units: 1,
            reservation_expires_at_unix_secs: 88_400,
            retain_until_unix_secs: 32 * 86_400 + 2_000,
            windows: vec![rule.window],
        })
        .await
        .unwrap();
    assert!(matches!(
        result,
        Some(ReserveUsagePolicyCostOutcome::AlreadyTerminal {
            state: UsagePolicyCostReservationState::Released
        })
    ));
}

#[tokio::test]
async fn wallet_fallback_releases_reserved_cost_and_long_request_quota() {
    let state = fallback_test_state(true, 20.0);
    let auth = fallback_test_auth();
    let mut decision = GatewayControlDecision::synthetic(
        "/v1/chat/completions",
        Some("ai_public".into()),
        Some("openai".into()),
        Some("chat".into()),
        Some("openai:chat".into()),
    );
    decision.auth_context = Some(auth.clone());
    let policy = compile_effective_policy(&[entitlement("ent-cost", json!([{
            "type":"usage_policy", "rules":[
                {"metric":"actual_cost_usd","window":{"kind":"rolling","seconds":3600},"limit":0.1},
                {"metric":"request_count","window":{"kind":"rolling","seconds":3600},"limit":1}
            ]
        }]))], 2_000).unwrap();
    let (_, fallback) =
        check_and_acquire_compiled_plan_usage_policy(&state, &auth, &policy, "event", 2_000_000)
            .await
            .unwrap();
    assert!(!fallback);
    let snapshot = PlanUsagePolicySnapshot::with_admission(
        "user-1",
        Arc::new(policy.clone()),
        2_000,
        "event",
        false,
    )
    .unwrap();
    let reservation = snapshot.new_reservation_context();
    let rule = runtime_cost_rule(&policy.cost_rules[0], 2_000).unwrap();
    let previous = ReserveUsagePolicyCostInput {
        request_id: "request-cost".into(),
        subject_id: "user-1".into(),
        reservation_token: reservation.token().into(),
        admitted_at_unix_secs: 2_000,
        reserved_cost_units: 5_000_000,
        reservation_expires_at_unix_secs: 88_400,
        retain_until_unix_secs: 32 * 86_400 + 2_000,
        windows: vec![rule.window],
    };
    assert!(matches!(
        state
            .data
            .reserve_usage_policy_cost(previous.clone())
            .await
            .unwrap(),
        Some(ReserveUsagePolicyCostOutcome::Allowed { .. })
    ));
    let plan = cost_test_plan();
    let context = json!({"model_id":"model-1","global_model_name":"gpt-5"});
    assert_eq!(
        reserve_admitted_http_plan_usage_policy_cost(
            &state,
            &decision,
            &AttemptPricing::new(&plan, Some(&context)),
            Some(&reservation)
        )
        .await
        .unwrap(),
        None
    );
    assert!(snapshot.uses_wallet_fallback());
    assert!(matches!(
        state
            .data
            .reserve_usage_policy_cost(previous)
            .await
            .unwrap(),
        Some(ReserveUsagePolicyCostOutcome::AlreadyTerminal {
            state: UsagePolicyCostReservationState::Released
        })
    ));
    let (_, fallback) = check_and_acquire_compiled_plan_usage_policy(
        &state,
        &auth,
        &policy,
        "next-event",
        2_000_001,
    )
    .await
    .unwrap();
    assert!(
        !fallback,
        "paid fallback must release the long plan request window"
    );
}

fn entitlement(id: &str, snapshot: serde_json::Value) -> UserPlanEntitlementRecord {
    UserPlanEntitlementRecord {
        id: id.to_string(),
        user_id: "user-1".to_string(),
        plan_id: "plan-1".to_string(),
        payment_order_id: "order-1".to_string(),
        status: "active".to_string(),
        starts_at_unix_secs: 1_000,
        expires_at_unix_secs: 10_000,
        entitlements_snapshot: snapshot,
        created_at_unix_secs: 1_000,
        updated_at_unix_secs: 1_000,
    }
}

#[test]
fn compiles_week_only_and_combined_rules() {
    let policy = compile_effective_policy(
            &[entitlement(
                "ent-1",
                json!([{
                    "type": "usage_policy",
                    "rules": [
                        {"metric":"request_count","window":{"kind":"rolling","seconds":18000},"limit":500},
                        {"metric":"request_count","window":{"kind":"calendar_week","timezone":"Asia/Shanghai"},"limit":10000},
                        {"metric":"concurrency","window":{"kind":"concurrent"},"limit":4}
                    ]
                }]),
            )],
            2_000,
        )
        .expect("policy");
    assert_eq!(policy.request_rules.len(), 2);
    assert_eq!(policy.concurrency_limit, Some(4));
}

#[test]
fn policy_snapshot_exists_only_for_cost_rules_and_derives_unique_tokens() {
    assert!(PlanUsagePolicySnapshot::for_admission(
        "user-1",
        EffectivePlanUsagePolicy::default(),
        2_000,
    )
    .is_none());

    let policy = compile_effective_policy(
        &[entitlement(
            "ent-cost",
            json!([{"type":"usage_policy","rules":[
                {"metric":"actual_cost_usd","window":{"kind":"subscription_period"},"limit":10.0}
            ]}]),
        )],
        2_000,
    )
    .expect("cost policy");
    let snapshot = PlanUsagePolicySnapshot::for_admission("user-1", policy.clone(), 2_000)
        .expect("cost rules require a policy snapshot");
    let reservation = snapshot.new_reservation_context();
    let retry_reservation = snapshot.new_reservation_context();

    assert_eq!(reservation.subject_id(), "user-1");
    assert_eq!(reservation.admitted_at_unix_secs(), 2_000);
    assert_eq!(reservation.policy(), &policy);
    assert!(!reservation.token().trim().is_empty());
    assert_ne!(reservation.token(), retry_reservation.token());
    assert_eq!(retry_reservation.admitted_at_unix_secs(), 2_000);
    assert!(std::ptr::eq(
        reservation.policy(),
        retry_reservation.policy()
    ));
}

#[test]
fn admitted_cost_snapshot_keeps_original_window_after_entitlement_expiry() {
    let policy = compile_effective_policy(
        &[entitlement(
            "ent-cost",
            json!([{"type":"usage_policy","rules":[
                {"metric":"actual_cost_usd","window":{"kind":"subscription_period"},"limit":10.0}
            ]}]),
        )],
        9_999,
    )
    .expect("policy before expiry");
    let snapshot = PlanUsagePolicySnapshot::for_admission("user-1", policy, 9_999)
        .expect("cost policy snapshot");

    let rule = snapshot
        .policy()
        .cost_rules
        .first()
        .expect("snapshotted cost rule");
    let runtime = runtime_cost_rule(rule, snapshot.admitted_at_unix_secs)
        .expect("snapshot remains compilable at its admitted timestamp");
    assert_eq!(runtime.window.starts_at_unix_secs, 1_000);
    assert_eq!(runtime.window.ends_at_unix_secs, 10_000);
    assert_eq!(runtime.retry_after, 1);

    assert!(compile_effective_policy(
        &[entitlement(
            "ent-cost",
            json!([{"type":"usage_policy","rules":[
                {"metric":"actual_cost_usd","window":{"kind":"subscription_period"},"limit":10.0}
            ]}]),
        )],
        10_000,
    )
    .expect("policy at expiry")
    .cost_rules
    .is_empty());
}

#[test]
fn same_window_uses_strictest_limit_but_subscription_periods_stay_independent() {
    let first = entitlement(
        "ent-a",
        json!([{"type":"usage_policy","rules":[
            {"metric":"request_count","window":{"kind":"rolling","seconds":60},"limit":100},
            {"metric":"request_count","window":{"kind":"subscription_period"},"limit":1000}
        ]}]),
    );
    let second = entitlement(
        "ent-b",
        json!([{"type":"usage_policy","rules":[
            {"metric":"request_count","window":{"kind":"rolling","seconds":60},"limit":40},
            {"metric":"request_count","window":{"kind":"subscription_period"},"limit":2000}
        ]}]),
    );
    let policy = compile_effective_policy(&[first, second], 2_000).expect("policy");
    assert_eq!(policy.request_rules.len(), 3);
    assert_eq!(
        policy
            .request_rules
            .iter()
            .find(|rule| rule.identity == "rolling:60")
            .map(|rule| rule.limit),
        Some(40)
    );
}

#[test]
fn rolling_windows_use_stable_sliding_keys_and_calendar_windows_use_epoch_keys() {
    let rolling = EffectiveRequestRule {
        identity: "rolling:18000".to_string(),
        window: UsagePolicyWindow::Rolling { seconds: 18_000 },
        limit: 10,
        entitlement_period: None,
    };
    let first = runtime_request_rule("user-1", &rolling, 20_000).expect("first rolling");
    let second = runtime_request_rule("user-1", &rolling, 40_000).expect("second rolling");
    assert_eq!(first.key, second.key);
    assert_eq!(first.window_seconds, 18_000);
    assert_eq!(first.retention_seconds, 18_000);

    let weekly = EffectiveRequestRule {
        identity: "calendar_week:Asia/Shanghai:1".to_string(),
        window: UsagePolicyWindow::CalendarWeek {
            timezone: Some("Asia/Shanghai".to_string()),
            week_start: 1,
        },
        limit: 20,
        entitlement_period: None,
    };
    let sunday = chrono::DateTime::parse_from_rfc3339("2026-08-16T12:00:00+08:00")
        .unwrap()
        .timestamp() as u64;
    let monday = chrono::DateTime::parse_from_rfc3339("2026-08-17T12:00:00+08:00")
        .unwrap()
        .timestamp() as u64;
    let first = runtime_request_rule("user-1", &weekly, sunday).expect("first week");
    let second = runtime_request_rule("user-1", &weekly, monday).expect("second week");
    assert_ne!(first.key, second.key);
    assert_eq!(first.window, "calendar_week");
    assert_eq!(first.retention_seconds, first.retry_after);
    assert!(first.retention_seconds < first.window_seconds);
}

#[test]
fn subscription_period_counter_keeps_the_entitlement_epoch_isolated() {
    let rule = EffectiveRequestRule {
        identity: "subscription:ent-1".to_string(),
        window: UsagePolicyWindow::SubscriptionPeriod,
        limit: 5,
        entitlement_period: Some((1_000, 10_000)),
    };
    let runtime = runtime_request_rule("user-1", &rule, 9_500).expect("subscription rule");
    assert!(runtime.key.ends_with(":subscription:ent-1:1000"));
    assert_eq!(runtime.window_seconds, 9_000);
    assert_eq!(runtime.retention_seconds, 500);
    assert_eq!(runtime.retry_after, 500);
}

#[test]
fn calendar_bucket_retention_uses_only_the_short_remaining_period() {
    let daily = EffectiveRequestRule {
        identity: "calendar_day:Asia/Shanghai".to_string(),
        window: UsagePolicyWindow::CalendarDay {
            timezone: Some("Asia/Shanghai".to_string()),
        },
        limit: 5,
        entitlement_period: None,
    };
    let near_midnight = chrono::DateTime::parse_from_rfc3339("2026-08-18T23:59:59+08:00")
        .unwrap()
        .timestamp() as u64;
    let runtime = runtime_request_rule("user-1", &daily, near_midnight).expect("daily rule");

    assert_eq!(runtime.window_seconds, 24 * 60 * 60);
    assert_eq!(runtime.retention_seconds, 1);
    assert_eq!(runtime.retry_after, 1);
}

#[test]
fn cost_policy_fails_closed_when_usage_runtime_is_disabled() {
    assert!(ensure_cost_policy_usage_runtime_enabled(true).is_ok());
    assert!(matches!(
        ensure_cost_policy_usage_runtime_enabled(false),
        Err(GatewayError::Internal(message))
            if message.contains("usage runtime")
                && message.contains("terminal reconciliation")
    ));
}

#[test]
fn cost_retention_uses_exclusive_rolling_influence_end() {
    let rule = EffectiveCostRule {
        identity: "rolling:18000".to_string(),
        window: UsagePolicyWindow::Rolling { seconds: 18_000 },
        limit_cost_units: 100,
        entitlement_period: None,
    };
    let runtime = runtime_cost_rule(&rule, 20_000).expect("runtime cost rule");
    assert_eq!(runtime.influence_ends_at_unix_secs, 38_001);
}

#[test]
fn explicit_cost_release_uses_server_token_and_zero_actual_cost() {
    let input = build_usage_policy_cost_release_input(
        "request-1",
        "user-1",
        "server-reservation-token",
        12_345,
    );

    assert_eq!(input.request_id, "request-1");
    assert_eq!(input.subject_id, "user-1");
    assert_eq!(input.reservation_token, "server-reservation-token");
    assert_eq!(input.actual_cost_units, 0);
    assert_eq!(
        input.terminal_state,
        UsagePolicyCostReservationState::Released
    );
    assert_eq!(input.finalized_at_unix_secs, 12_345);
    input.validate().expect("release input should validate");
}
