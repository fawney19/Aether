use futures_util::FutureExt;
use std::panic::AssertUnwindSafe;

async fn isolated_settlement_test_pool() -> (sqlx::PgPool, String) {
    let database_url = std::env::var("AETHER_TEST_DATABASE_URL")
        .expect("AETHER_TEST_DATABASE_URL must point at the test database");
    let schema = format!("settlement_test_{}", uuid::Uuid::new_v4().simple());
    let options = database_url
        .parse::<sqlx::postgres::PgConnectOptions>()
        .expect("test database URL should parse")
        .options([("search_path", schema.as_str())]);
    let pool = sqlx::postgres::PgPoolOptions::new()
        .max_connections(2)
        .connect_with(options)
        .await
        .expect("test database should connect");
    sqlx::query(&format!("CREATE SCHEMA {schema}"))
        .execute(&pool)
        .await
        .expect("isolated settlement schema should be created");
    // Separate connections must see the same fixture, so pg_temp cannot be used here.
    for table in [
        "billing_plans",
        "user_plan_entitlements",
        "entitlement_usage_ledgers",
        "users",
        "user_preferences",
        "usage_request_admissions",
        "usage_cost_reservations",
        "api_keys",
    ] {
        sqlx::query(&format!(
            "CREATE TABLE {table} (LIKE public.{table} INCLUDING ALL)"
        ))
        .execute(&pool)
        .await
        .expect("isolated settlement table should be created");
    }
    (pool, schema)
}

#[tokio::test]
#[ignore = "requires AETHER_TEST_DATABASE_URL and PostgreSQL migrations"]
async fn live_composite_billing_settlement_preserves_provider_cost_and_is_idempotent() {
    use super::*;

    let (pool, schema) = isolated_settlement_test_pool().await;
    let result = AssertUnwindSafe(async {
        for table in ["wallets", "usage", "usage_settlement_snapshots", "usage_counter_deltas"] {
            sqlx::query(&format!("CREATE TABLE {table} (LIKE public.{table} INCLUDING ALL)"))
                .execute(&pool).await.expect("settlement fixture table should be created");
        }
        let repository = SqlxSettlementRepository::new(pool.clone());
        for (scenario, charge, quota_covered) in [
            ("wallet", 20.0, 0.0),
            ("quota_and_wallet", 20.0, 7.0),
            ("wallet_fallback", 20.0, 0.0),
            ("zero_charge", 0.0, 0.0),
        ] {
            sqlx::query("INSERT INTO users (id, username, email_verified) VALUES ($1, $1, false)")
                .bind(scenario).execute(&pool).await.expect("user should insert");
            sqlx::query("INSERT INTO user_preferences (id, user_id, allow_wallet_overage) VALUES ($1, $1, true)")
                .bind(scenario).execute(&pool).await.expect("wallet fallback preference should insert");
            sqlx::query("INSERT INTO wallets (id, user_id, balance, gift_balance, total_consumed, limit_mode, created_at, updated_at) VALUES ($1, $1, 100, 0, 0, 'finite', NOW(), NOW())")
                .bind(scenario).execute(&pool).await.expect("wallet should insert");
            // A zero-charge request must leave an active quota untouched too.
            if scenario != "wallet" {
                let grant = serde_json::json!([{
                    "type": "daily_quota", "daily_quota_usd": 7.0,
                    "reset_timezone": "UTC", "allow_wallet_overage": false,
                }]);
                sqlx::query("INSERT INTO billing_plans (id, title, price_amount, duration_unit, duration_value, entitlements_json, created_at, updated_at) VALUES ($1, $1, 10, 'month', 1, $2, NOW(), NOW())")
                    .bind(scenario).bind(&grant).execute(&pool).await.expect("plan should insert");
                sqlx::query("INSERT INTO user_plan_entitlements (id, user_id, plan_id, payment_order_id, starts_at, expires_at, entitlements_snapshot, created_at, updated_at) VALUES ($1, $1, $1, $1, NOW() - INTERVAL '1 hour', NOW() + INTERVAL '1 day', $2, NOW(), NOW())")
                    .bind(scenario).bind(&grant).execute(&pool).await.expect("entitlement should insert");
            }
            let multiplier = charge / 10.0;
            let metadata = serde_json::json!({"plan_wallet_fallback": scenario == "wallet_fallback", "billing_multiplier_snapshot": {
                "version": 1, "factors": {"routing_group": multiplier}, "multiplier": multiplier,
            }});
            sqlx::query("INSERT INTO usage (id, request_id, user_id, provider_id, provider_name, model, status, billing_status, total_cost_usd, actual_total_cost_usd, request_metadata) VALUES ($1, $1, $1, 'provider', 'Provider', 'model', 'completed', 'pending', 10, 5, $2)")
                .bind(scenario).bind(metadata).execute(&pool).await.expect("usage should insert");
            let input = UsageSettlementInput {
                request_id: scenario.to_string(), user_id: Some(scenario.to_string()),
                api_key_id: None, api_key_is_standalone: false,
                provider_id: Some("provider".to_string()),
                status: "completed".to_string(), billing_status: "pending".to_string(),
                total_cost_usd: 10.0, actual_total_cost_usd: 5.0,
                billing_cost_usd: Some(charge), finalized_at_unix_secs: None,
            };
            let settled = repository.settle_usage(input.clone()).await.unwrap().unwrap();
            assert_eq!(settled.billing_status, "settled", "{scenario}");
            assert_eq!(settled.wallet_balance_before, Some(100.0));
            assert_eq!(settled.wallet_balance_after, Some(100.0 - (charge - quota_covered)));
            assert_eq!(repository.settle_usage(input).await.unwrap(), Some(settled), "replayed {scenario}");

            let wallet: (f64, f64) = sqlx::query_as("SELECT (balance + gift_balance)::double precision, total_consumed::double precision FROM wallets WHERE id = $1")
                .bind(scenario).fetch_one(&pool).await.unwrap();
            assert_eq!(wallet, (100.0 - (charge - quota_covered), charge - quota_covered), "{scenario}");
            let quota: (i64, f64) = sqlx::query_as("SELECT COUNT(*), COALESCE(SUM(amount_usd), 0)::double precision FROM entitlement_usage_ledgers WHERE request_id = $1")
                .bind(scenario).fetch_one(&pool).await.unwrap();
            assert_eq!(quota, (if quota_covered > 0.0 { 1 } else { 0 }, quota_covered), "{scenario}");
            let allocation: (f64, f64, f64, String) = sqlx::query_as("SELECT quota_covered_amount_usd::double precision, wallet_consumed_amount_usd::double precision, wallet_debit_amount_usd::double precision, allocation_status FROM usage_settlement_snapshots WHERE request_id = $1")
                .bind(scenario).fetch_one(&pool).await.unwrap();
            assert_eq!(allocation, (quota_covered, charge - quota_covered, charge - quota_covered, "complete".to_string()), "{scenario}");
            let costs: (f64, f64) = sqlx::query_as("SELECT total_cost_usd::double precision, actual_total_cost_usd::double precision FROM usage WHERE request_id = $1")
                .bind(scenario).fetch_one(&pool).await.unwrap();
            assert_eq!(costs, (10.0, 5.0), "base and upstream cost must remain unchanged");
            let provider_cost: (i64, f64) = sqlx::query_as("SELECT COUNT(*), COALESCE(SUM(total_cost_usd_delta), 0)::double precision FROM usage_counter_deltas WHERE request_id = $1 AND kind = 'provider_monthly' AND target_id = 'provider'")
                .bind(scenario).fetch_one(&pool).await.unwrap();
            assert_eq!(provider_cost, (1, 5.0), "upstream cost must be recorded once even for a zero-charge request");
        }
    }).catch_unwind().await;
    sqlx::query(&format!("DROP SCHEMA {schema} CASCADE"))
        .execute(&pool)
        .await
        .expect("isolated settlement schema should be removed");
    pool.close().await;
    if let Err(panic) = result {
        std::panic::resume_unwind(panic);
    }
}

#[tokio::test]
#[ignore = "requires AETHER_TEST_DATABASE_URL and PostgreSQL migrations"]
async fn live_usage_policy_window_aggregates_preserve_exact_admission_and_idempotency() {
    use super::*;
    use aether_data_contracts::repository::settlement::{
        UsagePolicyCostWindow, UsagePolicyRequestWindow,
    };

    let (pool, schema) = isolated_settlement_test_pool().await;
    let result = AssertUnwindSafe(async {
        sqlx::query("INSERT INTO users (id, username, email_verified) VALUES ('subject', 'subject', false)")
            .execute(&pool).await.unwrap();
        sqlx::raw_sql("INSERT INTO usage_request_admissions (request_id, subject_id, event_token, admitted_at, retain_until, state, released_at) VALUES
            ('older', 'subject', 'older', TO_TIMESTAMP(50), TO_TIMESTAMP(500), 'active', NULL),
            ('start', 'subject', 'start', TO_TIMESTAMP(100), TO_TIMESTAMP(500), 'active', NULL),
            ('inside', 'subject', 'inside', TO_TIMESTAMP(150), TO_TIMESTAMP(500), 'active', NULL),
            ('end', 'subject', 'end', TO_TIMESTAMP(200), TO_TIMESTAMP(500), 'active', NULL),
            ('released', 'subject', 'released', TO_TIMESTAMP(150), TO_TIMESTAMP(500), 'released', TO_TIMESTAMP(170))")
            .execute(&pool).await.unwrap();
        let repo = SqlxSettlementRepository::new(pool.clone());
        let mut request = ReserveUsagePolicyRequestInput {
            request_id: "new".to_string(), subject_id: "subject".to_string(), event_token: "new".to_string(),
            admitted_at_unix_secs: 175, retain_until_unix_secs: 500,
            windows: vec![
                UsagePolicyRequestWindow { starts_at_unix_secs: 100, ends_at_unix_secs: 200, limit_requests: 2 },
                UsagePolicyRequestWindow { starts_at_unix_secs: 0, ends_at_unix_secs: 300, limit_requests: 4 },
            ],
        };
        assert_eq!(repo.reserve_usage_policy_request(request.clone()).await.unwrap(),
            ReserveUsagePolicyRequestOutcome::Rejected { window_index: 0, limit_requests: 2, used_requests: 2 });
        request.windows[0].limit_requests = 3;
        assert_eq!(repo.reserve_usage_policy_request(request.clone()).await.unwrap(),
            ReserveUsagePolicyRequestOutcome::Rejected { window_index: 1, limit_requests: 4, used_requests: 4 });
        request.windows[1].limit_requests = 5;
        assert_eq!(repo.reserve_usage_policy_request(request.clone()).await.unwrap(), ReserveUsagePolicyRequestOutcome::Allowed);
        assert_eq!(repo.reserve_usage_policy_request(request.clone()).await.unwrap(), ReserveUsagePolicyRequestOutcome::Allowed);
        assert_eq!(sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM usage_request_admissions WHERE event_token = 'new'")
            .fetch_one(&pool).await.unwrap(), 1);
        repo.release_usage_policy_request_admission(ReleaseUsagePolicyRequestAdmissionInput {
            request_id: request.request_id.clone(), subject_id: request.subject_id.clone(), event_token: request.event_token.clone(), released_at_unix_secs: 180,
        }).await.unwrap();
        assert_eq!(repo.reserve_usage_policy_request(request).await.unwrap(), ReserveUsagePolicyRequestOutcome::AlreadyReleased);

        sqlx::raw_sql("INSERT INTO usage_cost_reservations (request_id, subject_id, reservation_token, admitted_at, reserved_cost_units, actual_cost_units, state, reservation_expires_at, retain_until, finalized_at) VALUES
            ('older', 'subject', 'older', TO_TIMESTAMP(50), 99, 11, 'finalized', TO_TIMESTAMP(160), TO_TIMESTAMP(500), TO_TIMESTAMP(160)),
            ('start', 'subject', 'start', TO_TIMESTAMP(100), 99, 7, 'finalized', TO_TIMESTAMP(160), TO_TIMESTAMP(500), TO_TIMESTAMP(160)),
            ('inside', 'subject', 'inside', TO_TIMESTAMP(150), 5, NULL, 'reserved', TO_TIMESTAMP(300), TO_TIMESTAMP(500), NULL),
            ('expired', 'subject', 'expired', TO_TIMESTAMP(150), 99, NULL, 'reserved', TO_TIMESTAMP(175), TO_TIMESTAMP(500), NULL),
            ('end', 'subject', 'end', TO_TIMESTAMP(200), 99, 13, 'finalized', TO_TIMESTAMP(300), TO_TIMESTAMP(500), TO_TIMESTAMP(250)),
            ('released', 'subject', 'released', TO_TIMESTAMP(150), 99, 0, 'released', TO_TIMESTAMP(300), TO_TIMESTAMP(500), TO_TIMESTAMP(170))")
            .execute(&pool).await.unwrap();
        let mut cost = ReserveUsagePolicyCostInput {
            request_id: "cost".to_string(), subject_id: "subject".to_string(), reservation_token: "cost".to_string(),
            admitted_at_unix_secs: 175, reserved_cost_units: 3, reservation_expires_at_unix_secs: 400, retain_until_unix_secs: 500,
            windows: vec![
                UsagePolicyCostWindow { window_id: "short".to_string(), starts_at_unix_secs: 100, ends_at_unix_secs: 200, limit_cost_units: 14 },
                UsagePolicyCostWindow { window_id: "long".to_string(), starts_at_unix_secs: 0, ends_at_unix_secs: 300, limit_cost_units: 38 },
            ],
        };
        assert_eq!(repo.reserve_usage_policy_cost(cost.clone()).await.unwrap(),
            ReserveUsagePolicyCostOutcome::Rejected { window_index: 0, limit_cost_units: 14, used_cost_units: 12 });
        cost.windows[0].limit_cost_units = 15;
        assert_eq!(repo.reserve_usage_policy_cost(cost.clone()).await.unwrap(),
            ReserveUsagePolicyCostOutcome::Rejected { window_index: 1, limit_cost_units: 38, used_cost_units: 36 });
        cost.windows[1].limit_cost_units = 39;
        let allowed = repo.reserve_usage_policy_cost(cost.clone()).await.unwrap();
        assert!(matches!(allowed, ReserveUsagePolicyCostOutcome::Allowed { .. }), "{allowed:?}");
        let repeated = repo.reserve_usage_policy_cost(cost.clone()).await.unwrap();
        assert!(matches!(repeated, ReserveUsagePolicyCostOutcome::Allowed { .. }), "{repeated:?}");
        cost.reserved_cost_units = 4;
        assert_eq!(repo.reserve_usage_policy_cost(cost).await.unwrap(),
            ReserveUsagePolicyCostOutcome::Rejected { window_index: 0, limit_cost_units: 15, used_cost_units: 12 });

        sqlx::query("DELETE FROM usage_request_admissions").execute(&pool).await.unwrap();
        let make_request = |id: &str| ReserveUsagePolicyRequestInput {
            request_id: id.to_string(), subject_id: "subject".to_string(), event_token: id.to_string(),
            admitted_at_unix_secs: 175, retain_until_unix_secs: 500,
            windows: vec![UsagePolicyRequestWindow { starts_at_unix_secs: 0, ends_at_unix_secs: 300, limit_requests: 1 }],
        };
        let (first, second) = tokio::join!(repo.reserve_usage_policy_request(make_request("race-a")), repo.reserve_usage_policy_request(make_request("race-b")));
        let outcomes = [first.unwrap(), second.unwrap()];
        assert_eq!(outcomes.iter().filter(|outcome| matches!(outcome, ReserveUsagePolicyRequestOutcome::Allowed)).count(), 1);
        assert_eq!(outcomes.iter().filter(|outcome| matches!(outcome, ReserveUsagePolicyRequestOutcome::Rejected { used_requests: 1, .. })).count(), 1);
    }).catch_unwind().await;
    sqlx::query(&format!("DROP SCHEMA {schema} CASCADE"))
        .execute(&pool)
        .await
        .unwrap();
    pool.close().await;
    if let Err(panic) = result {
        std::panic::resume_unwind(panic);
    }
}

#[tokio::test]
#[ignore = "requires AETHER_TEST_DATABASE_URL and PostgreSQL migrations"]
async fn live_daily_quota_serializes_each_entitlement_without_locking_shared_plan() {
    let (pool, schema) = isolated_settlement_test_pool().await;
    let result = AssertUnwindSafe(async {
        let grant = serde_json::json!([{
            "type": "daily_quota",
            "daily_quota_usd": 10.0,
            "reset_timezone": "UTC",
            "allow_wallet_overage": false,
        }]);
        sqlx::query(
            "INSERT INTO billing_plans (id, title, price_amount, duration_unit, duration_value, entitlements_json, created_at, updated_at) VALUES ('shared-plan', 'Shared plan', 10, 'month', 1, $1, NOW(), NOW())",
        )
        .bind(&grant)
        .execute(&pool)
        .await
        .expect("shared plan should insert");
        for user_id in ["user-a", "user-b"] {
            sqlx::query("INSERT INTO users (id, username, email_verified) VALUES ($1, $1, false)")
                .bind(user_id).execute(&pool).await.expect("user should insert");
            sqlx::query(
                "INSERT INTO user_plan_entitlements (id, user_id, plan_id, payment_order_id, starts_at, expires_at, entitlements_snapshot, created_at, updated_at) VALUES ($1, $1, 'shared-plan', $1, NOW() - INTERVAL '1 hour', NOW() + INTERVAL '1 day', $2, NOW(), NOW())",
            )
            .bind(user_id)
            .bind(&grant)
            .execute(&pool)
            .await
            .expect("user entitlement should insert");
        }

        let mut first = pool.begin().await.expect("first transaction should start");
        let first_debit = consume_daily_quota_postgres(
            &mut first, "user-a", "request-a", 7.0, Some(0.0), false,
        )
        .await
        .expect("first user should consume quota");
        assert_eq!(first_debit.debited_usd, 7.0);
        assert!(!first_debit.insufficient);

        let mut second = pool.begin().await.expect("second transaction should start");
        sqlx::query("SET LOCAL lock_timeout = '500ms'")
            .execute(&mut *second)
            .await
            .expect("lock timeout should be configured");
        let second_debit = consume_daily_quota_postgres(
            &mut second, "user-b", "request-b", 2.0, Some(0.0), false,
        )
        .await
        .expect("another user's quota must not wait for the shared plan");
        assert_eq!(second_debit.debited_usd, 2.0);
        assert!(!second_debit.insufficient);
        second.commit().await.expect("second debit should commit");

        let mut same_user = pool.begin().await.expect("contending transaction should start");
        sqlx::query("SET LOCAL lock_timeout = '500ms'")
            .execute(&mut *same_user)
            .await
            .expect("lock timeout should be configured");
        let blocked = consume_daily_quota_postgres(
            &mut same_user, "user-a", "request-a-next", 2.0, Some(0.0), false,
        )
        .await
        .expect_err("the same entitlement must remain locked until commit");
        assert!(blocked.to_string().contains("SQLSTATE 55P03"), "{blocked}");
        same_user.rollback().await.expect("blocked transaction should roll back");
        first.commit().await.expect("first debit should commit");

        let mut next = pool.begin().await.expect("next transaction should start");
        let next_debit = consume_daily_quota_postgres(
            &mut next, "user-a", "request-a-next", 2.0, Some(0.0), false,
        )
        .await
        .expect("same user should consume the remaining quota after commit");
        assert_eq!(next_debit.debited_usd, 2.0);
        assert!(!next_debit.insufficient);
        next.commit().await.expect("next debit should commit");
        let balance: (f64, f64) = sqlx::query_as(
            "SELECT balance_before::double precision, balance_after::double precision FROM entitlement_usage_ledgers WHERE request_id = 'request-a-next'",
        )
        .fetch_one(&pool)
        .await
        .expect("next debit ledger should exist");
        assert_eq!(balance, (3.0, 1.0));

        let mut held = pool.begin().await.expect("quota transaction should start");
        consume_daily_quota_postgres(
            &mut held, "user-a", "request-policy-before", 0.5, Some(0.0), false,
        )
        .await
        .expect("quota transaction should retain its entitlement lock");
        let mut edit = pool.begin().await.expect("plan edit transaction should start");
        sqlx::query("SET LOCAL lock_timeout = '500ms'")
            .execute(&mut *edit)
            .await
            .expect("plan edit timeout should be configured");
        sqlx::query(
            "UPDATE billing_plans SET entitlements_json = jsonb_set(entitlements_json, '{0,allow_wallet_overage}', 'true'::jsonb) WHERE id = 'shared-plan'",
        )
        .execute(&mut *edit)
        .await
        .expect("plan configuration edits must not wait for usage settlement");
        edit.commit().await.expect("plan edit should commit");
        held.rollback().await.expect("held quota debit should roll back");

        let mut after_edit = pool.begin().await.expect("fresh transaction should start");
        let unchanged_policy = consume_daily_quota_postgres(
            &mut after_edit, "user-a", "request-plan-policy-after", 2.0, Some(5.0), true,
        )
        .await
        .expect("plan changes must not opt the user into wallet charges");
        assert!(unchanged_policy.insufficient);
        assert_eq!(unchanged_policy.debited_usd, 0.0);
        after_edit.commit().await.expect("refusal must have no ledger side effects even after commit");
        sqlx::query("INSERT INTO user_preferences (id, user_id, allow_wallet_overage) VALUES ('user-a', 'user-a', true)")
            .execute(&pool).await.expect("user should enable wallet fallback");
        let mut after_edit = pool.begin().await.expect("user preference transaction should start");
        let updated_policy = consume_daily_quota_postgres(
            &mut after_edit, "user-a", "request-policy-after", 2.0, Some(5.0), true,
        )
        .await
        .expect("fresh quota read should use the user preference");
        assert!(!updated_policy.insufficient);
        assert_eq!(updated_policy.debited_usd, 1.0);
        after_edit.commit().await.expect("enabled wallet fallback should commit");
        let mut exhausted = pool.begin().await.expect("exhausted quota transaction should start");
        let debit = consume_daily_quota_postgres(
            &mut exhausted, "user-a", "request-exhausted", 2.0, Some(5.0), false,
        ).await.expect("exhausted quota should fall back to wallet");
        assert!(!debit.insufficient);
        assert_eq!(debit.debited_usd, 0.0);
        let debit = consume_daily_quota_postgres(
            &mut exhausted, "user-a", "request-exhausted-no-wallet", 2.0, Some(0.0), false,
        ).await.expect("empty wallet should reject exhausted quota fallback");
        assert!(debit.insufficient);
        exhausted.rollback().await.expect("exhausted quota verification should roll back");

        use aether_data_contracts::repository::billing::BillingReadRepository;
        let billing = crate::SqlxBillingReadRepository::new(pool.clone());
        let quota = billing.find_user_daily_quota_availability("user-a").await.unwrap().unwrap();
        assert!(quota.allow_wallet_overage);
        assert_eq!(quota.remaining_usd, 0.0);
        sqlx::query("UPDATE user_preferences SET allow_wallet_overage = false WHERE user_id = 'user-a'")
            .execute(&pool).await.expect("user should disable wallet fallback");
        let quota = billing.find_user_daily_quota_availability("user-a").await.unwrap().unwrap();
        assert!(!quota.allow_wallet_overage);
        let mut disabled = pool.begin().await.expect("disabled fallback transaction should start");
        let debit = consume_daily_quota_postgres(
            &mut disabled, "user-a", "request-disabled", 2.0, Some(5.0), true,
        ).await.expect("disabled preference should prevent wallet charges");
        assert!(debit.insufficient);
        assert_eq!(debit.debited_usd, 0.0);
        disabled.rollback().await.expect("disabled fallback verification should roll back");
    })
    .catch_unwind()
    .await;
    sqlx::query(&format!("DROP SCHEMA {schema} CASCADE"))
        .execute(&pool)
        .await
        .expect("isolated settlement schema should be removed");
    pool.close().await;
    if let Err(panic) = result {
        std::panic::resume_unwind(panic);
    }
}

#[test]
fn finalize_usage_billing_sql_does_not_require_usage_updated_at_column() {
    assert!(!super::FINALIZE_USAGE_BILLING_SQL.contains("updated_at"));
}

#[test]
fn settlement_sql_reads_settlement_snapshots_before_legacy_usage_columns() {
    assert!(super::FIND_USAGE_FOR_SETTLEMENT_SQL.contains("LEFT JOIN usage_settlement_snapshots"));
    assert!(super::FIND_USAGE_FOR_SETTLEMENT_SQL.contains(
        "COALESCE(usage_settlement_snapshots.billing_status, usage_record.billing_status)"
    ));
    assert!(super::LOCK_USAGE_SQL.contains("FOR UPDATE OF usage_record"));
}

#[test]
fn settlement_sql_dual_writes_usage_settlement_snapshots() {
    assert!(super::UPSERT_USAGE_SETTLEMENT_SNAPSHOT_SQL
        .contains("INSERT INTO usage_settlement_snapshots"));
    assert!(super::UPSERT_USAGE_SETTLEMENT_SNAPSHOT_SQL.contains("provider_monthly_used_usd"));
    assert!(
        super::UPSERT_USAGE_SETTLEMENT_SNAPSHOT_SQL.contains("TO_TIMESTAMP($11::double precision)")
    );
}

#[test]
fn settlement_sql_no_longer_dual_writes_wallet_snapshots_to_usage_rows() {
    let source = include_str!("../settlement.rs");
    assert!(!source.contains("UPDATE \"usage\"\nSET\n  wallet_id = $2"));
}

#[test]
fn settlement_sql_enqueues_provider_monthly_usage_delta() {
    let source = include_str!("../settlement.rs");
    assert!(super::ENQUEUE_PROVIDER_MONTHLY_USAGE_DELTA_SQL.contains("usage_counter_deltas"));
    assert!(super::ENQUEUE_PROVIDER_MONTHLY_USAGE_DELTA_SQL.contains("'provider_monthly'"));
    assert!(!source.contains("UPDATE providers\nSET\n  monthly_used_usd"));
}

#[test]
fn settlement_sql_blocks_standalone_key_owner_wallet_fallback() {
    assert!(super::LOCK_USAGE_SQL.contains("k.is_standalone"));
    assert!(super::wallet::LOCK_WALLET.contains("NOT $3 AND user_id = $2"));
}

#[derive(Debug)]
struct DailyQuotaDebitResult {
    debited_usd: f64,
    insufficient: bool,
}

async fn consume_daily_quota_postgres(
    tx: &mut crate::PostgresTransaction,
    user_id: &str,
    request_id: &str,
    total: f64,
    available: Option<f64>,
    can_overdraft: bool,
) -> Result<DailyQuotaDebitResult, aether_data_contracts::DataLayerError> {
    use aether_wallet::{Usd, WalletCoverage};
    let wallet = match available {
        None => WalletCoverage::Unlimited,
        Some(_) if can_overdraft => WalletCoverage::Admitted,
        Some(available) => WalletCoverage::Limited(Usd::from_cost(available).unwrap()),
    };
    let quota = crate::daily_quota::DailyQuota::lock(tx, user_id).await?;
    let allocation = quota.allocate(Usd::from_cost(total).unwrap(), wallet)?;
    if let Some(allocation) = &allocation {
        quota.write(tx, user_id, request_id, allocation).await?;
    }
    Ok(DailyQuotaDebitResult {
        insufficient: allocation.is_none(),
        debited_usd: allocation.map_or(0.0, |plan| plan.covered.as_f64()),
    })
}
