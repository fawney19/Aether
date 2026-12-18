//! Full schema, including the overview triggers and real unique constraints.
use super::{prepare_and_apply_clean_postgres_database, ManagedPostgresServer};
use aether_data_adapters_postgres::{SqlxBillingReadRepository, SqlxSettlementRepository};
use aether_data_contracts::repository::{
    billing::BillingReadRepository,
    settlement::{SettlementWriteRepository, UsageSettlementInput},
};
use sqlx::{query, query_scalar, PgPool};

mod quota_bench;

fn input(id: &str, amount: f64) -> UsageSettlementInput {
    UsageSettlementInput {
        request_id: id.into(),
        user_id: Some("owner".into()),
        api_key_id: None,
        api_key_is_standalone: false,
        provider_id: Some("provider".into()),
        status: "completed".into(),
        billing_status: "pending".into(),
        total_cost_usd: amount,
        actual_total_cost_usd: amount,
        billing_cost_usd: Some(amount),
        finalized_at_unix_secs: None,
    }
}

async fn pending(pool: &PgPool, id: &str, cost: f64) {
    query("INSERT INTO usage(id, request_id, user_id, model, provider_name, status, billing_status, total_cost_usd, actual_total_cost_usd) VALUES ($1, $1, 'owner', 'model', 'provider', 'completed', 'pending', $2::float8, $2::float8)")
        .bind(id).bind(cost).execute(pool).await.unwrap();
    query(
        "INSERT INTO usage_settlement_snapshots(request_id, billing_status) VALUES ($1, 'pending')",
    )
    .bind(id)
    .execute(pool)
    .await
    .unwrap();
}

async fn balances(pool: &PgPool) -> (String, String, String, i64, i64) {
    sqlx::query_as(
        r#"
        SELECT balance::text, gift_balance::text, total_consumed::text,
            (SELECT count(*) FROM entitlement_usage_ledgers),
            (SELECT count(*) FROM usage_counter_deltas WHERE kind='provider_monthly')
        FROM wallets WHERE id='owner'"#,
    )
    .fetch_one(pool)
    .await
    .unwrap()
}

async fn fixture() -> Option<(ManagedPostgresServer, PgPool)> {
    let server = ManagedPostgresServer::try_start().await.unwrap()?;
    let pool = PgPool::connect(server.database_url()).await.unwrap();
    prepare_and_apply_clean_postgres_database(&pool).await;
    sqlx::raw_sql(r#"
        INSERT INTO users(id, username, email_verified) VALUES ('owner','owner',false);
        INSERT INTO wallets(id, user_id, balance, gift_balance, limit_mode, created_at, updated_at)
        VALUES ('owner','owner',0.10,0.20,'finite',now(),now());
        INSERT INTO user_preferences(id, user_id, allow_wallet_overage) VALUES ('owner','owner',false);
        INSERT INTO billing_plans(id,title,price_amount,duration_unit,duration_value,entitlements_json,created_at,updated_at)
        VALUES ('plan','Test plan',3,'month',1,'[]',now(),now());
        INSERT INTO payment_orders(id,order_no,wallet_id,user_id,amount_usd,payment_method,created_at)
        VALUES ('a','a','owner','owner',1,'test',now()),('b','b','owner','owner',1,'test',now());
        INSERT INTO user_plan_entitlements(id,user_id,plan_id,payment_order_id,starts_at,expires_at,entitlements_snapshot,created_at,updated_at)
        VALUES ('later','owner','plan','a',now()-interval '1 hour',now()+interval '3 days',
             '[{"type":"daily_quota","daily_quota_usd":0.2,"reset_timezone":"UTC"}]',now(),now()),
            ('sooner','owner','plan','b',now()-interval '1 hour',now()+interval '1 day',
             '[{"type":"daily_quota","daily_quota_usd":0.1}]',now(),now());
    "#).execute(&pool).await.unwrap();
    Some((server, pool))
}

#[tokio::test]
async fn authorization_wallet_and_database_reporting_share_decimal_rounding() {
    use aether_data_contracts::repository::billing::nonnegative_usd_to_usage_policy_cost_units;
    use aether_data_contracts::repository::usage::BillingMultiplierSnapshot;
    use aether_wallet::Usd;
    let Some((_server, pool)) = fixture().await else {
        return;
    };
    // Values that lose an ULP when decoded with approximate JSON float parsing.
    for (routing, campaign) in [(0.01, 0.17), (0.01, 0.34), (0.01, 0.39), (1.5, 0.8)] {
        let snapshot =
            BillingMultiplierSnapshot::for_request(routing, [("campaign".into(), campaign)])
                .unwrap();
        let original = serde_json::json!({"billing_multiplier_snapshot": snapshot});
        let (metadata, amount): (serde_json::Value, String) = sqlx::query_as(
            "SELECT $1::jsonb, usage_customer_billable_amount($1::jsonb, 10, 123)::text",
        )
        .bind(&original)
        .fetch_one(&pool)
        .await
        .unwrap();
        let replayed =
            aether_data_contracts::repository::usage::billing_multiplier_snapshot(Some(&metadata))
                .unwrap()
                .unwrap();
        assert_eq!(snapshot, replayed);
        assert_eq!(
            Usd::from_cost(replayed.cost(10.0).unwrap())
                .unwrap()
                .to_string(),
            amount
        );
    }
    for rate in [0.0, 0.1, 0.5, 0.75, 1.0, 1.5, 2.45] {
        let quote =
            BillingMultiplierSnapshot::for_request(1.0, [("discount".into(), rate)]).unwrap();
        let metadata = serde_json::json!({"billing_multiplier_snapshot": quote});
        for base in [
            0.0_f64,
            0.00000001,
            0.00000003,
            0.00000007,
            0.00000057,
            0.03,
            0.123456789,
            19.99999999,
            425.1,
        ] {
            let customer_cost = quote.cost(base).unwrap();
            let db_cost: String = query_scalar("SELECT public.usage_customer_billable_amount($1::jsonb, $2::text::numeric, 123.0)::text")
                .bind(&metadata).bind(base.to_string()).fetch_one(&pool).await.unwrap();
            let wallet = Usd::from_cost(customer_cost).unwrap();
            assert_eq!(wallet.to_string(), db_cost, "base {base} at rate {rate}");
            assert_eq!(
                nonnegative_usd_to_usage_policy_cost_units(customer_cost),
                wallet.nonnegative_units()
            );
        }
    }
}

#[tokio::test]
async fn quota_reads_user_preference_without_grants_and_merges_same_day_ledgers() {
    let Some((_server, pool)) = fixture().await else {
        return;
    };
    let billing = SqlxBillingReadRepository::new(pool.clone());
    assert!(billing.daily_quota_includes_user_preferences());
    sqlx::raw_sql(
        r#"
        UPDATE user_preferences SET allow_wallet_overage=true WHERE user_id='owner';
        UPDATE user_plan_entitlements SET expires_at=now() WHERE user_id='owner';
    "#,
    )
    .execute(&pool)
    .await
    .unwrap();
    let absent = billing
        .find_user_daily_quota_availability("owner")
        .await
        .unwrap()
        .unwrap();
    assert!(absent.allow_wallet_overage);
    assert!(!absent.has_active_daily_quota);
    assert_eq!(absent.remaining_usd, 0.0);
    sqlx::raw_sql(
        r#"
        UPDATE user_plan_entitlements SET expires_at=now()+interval '1 day',
            entitlements_snapshot='[{"type":"daily_quota","daily_quota_usd":0.1},
                {"type":"daily_quota","daily_quota_usd":0.2,"reset_timezone":"Asia/Shanghai"}]'
        WHERE id='sooner';
    "#,
    )
    .execute(&pool)
    .await
    .unwrap();
    pending(&pool, "shared", 0.25).await;
    let settlement = SqlxSettlementRepository::new(pool.clone());
    settlement
        .settle_usage(input("shared", 0.25))
        .await
        .unwrap()
        .unwrap();
    let after = billing
        .find_user_daily_quota_availability("owner")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        (after.total_quota_usd, after.used_usd, after.remaining_usd),
        (0.3, 0.25, 0.05)
    );
    assert_eq!(balances(&pool).await.3, 1);
}

#[tokio::test]
async fn settlement_rejection_and_late_sql_failure_leave_no_partial_charges() {
    let Some((_server, pool)) = fixture().await else {
        return;
    };
    let repo = SqlxSettlementRepository::new(pool.clone());
    let billing = SqlxBillingReadRepository::new(pool.clone());
    let before = balances(&pool).await;
    let initial = billing
        .find_user_daily_quota_availability("owner")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(initial.remaining_usd, 0.3);
    pending(&pool, "refused", 0.30000001).await;
    let receipt = repo
        .settle_usage(input("refused", 0.30000001))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(receipt.billing_status, "insufficient_quota");
    assert_eq!(balances(&pool).await, before);
    assert_eq!(
        repo.settle_usage(input("refused", 0.01)).await.unwrap(),
        Some(receipt)
    );
    assert_eq!(
        billing
            .find_user_daily_quota_availability("owner")
            .await
            .unwrap()
            .unwrap(),
        initial
    );

    pending(&pool, "rollback", 0.60000001).await;
    sqlx::raw_sql(
        r#"
        UPDATE user_preferences SET allow_wallet_overage=true WHERE user_id='owner';
        ALTER TABLE usage_settlement_snapshots ADD CONSTRAINT fail_receipt
            CHECK (request_id <> 'rollback' OR billing_status <> 'settled');
    "#,
    )
    .execute(&pool)
    .await
    .unwrap();
    let error = repo
        .settle_usage(input("rollback", 0.60000001))
        .await
        .unwrap_err();
    assert!(error.to_string().contains("23514"), "{error}");
    assert_eq!(balances(&pool).await, before);
    let status: String =
        query_scalar("SELECT billing_status FROM usage WHERE request_id='rollback'")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(status, "pending");
    query("ALTER TABLE usage_settlement_snapshots DROP CONSTRAINT fail_receipt")
        .execute(&pool)
        .await
        .unwrap();
    let settled = repo
        .settle_usage(input("rollback", 0.60000001))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(settled.wallet_balance_after, Some(-0.00000001));
    assert_eq!(
        repo.settle_usage(input("rollback", 99.0)).await.unwrap(),
        Some(settled)
    );
    assert_eq!(
        balances(&pool).await,
        (
            "-0.00000001".into(),
            "0.00000000".into(),
            "0.30000001".into(),
            2,
            1
        )
    );
    let parts: (String, String, String, String, String) = sqlx::query_as(r#"
        SELECT quota_covered_amount_usd::text, wallet_recharge_debit_usd::text,
            wallet_gift_debit_usd::text, wallet_overdraft_usd::text,
            (quota_covered_amount_usd + wallet_debit_amount_usd)::text
        FROM usage_settlement_snapshots WHERE request_id='rollback' AND allocation_status='complete'"#)
        .fetch_one(&pool).await.unwrap();
    assert_eq!(
        parts,
        (
            "0.30000000".into(),
            "0.10000000".into(),
            "0.20000000".into(),
            "0.00000001".into(),
            "0.60000001".into()
        )
    );
    assert_eq!(
        billing
            .find_user_daily_quota_availability("owner")
            .await
            .unwrap()
            .unwrap()
            .remaining_usd,
        0.0
    );
}

#[tokio::test]
async fn settlement_concurrent_replays_wait_for_the_final_receipt_and_debit_once() {
    let Some((_server, pool)) = fixture().await else {
        return;
    };
    let repo = SqlxSettlementRepository::new(pool.clone());
    pending(&pool, "concurrent", 0.15).await;
    // Hold the request row while both writers observe the pending snapshot.
    let mut lock = pool.begin().await.unwrap();
    query("SELECT 1 FROM usage WHERE request_id='concurrent' FOR UPDATE")
        .fetch_one(&mut *lock)
        .await
        .unwrap();
    let mut writers = Vec::new();
    for _ in 0..2 {
        let repo = repo.clone();
        writers.push(tokio::spawn(async move {
            repo.settle_usage(input("concurrent", 0.15))
                .await
                .unwrap()
                .unwrap()
        }));
    }
    tokio::time::timeout(std::time::Duration::from_secs(10), async {
        loop {
            let waiting: i64 = query_scalar(
                "SELECT count(*) FROM pg_stat_activity WHERE datname=current_database() AND wait_event_type='Lock' AND query LIKE '%FOR UPDATE OF usage_record%'"
            ).fetch_one(&pool).await.unwrap();
            if waiting == 2 { break; }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
    }).await.expect("both finalizers should be waiting on the same request");
    lock.commit().await.unwrap();
    let first = writers.remove(0).await.unwrap();
    let second = writers.remove(0).await.unwrap();
    assert_eq!(first, second);
    assert_eq!(first.billing_status, "settled");
    assert_eq!(first.wallet_balance_after, Some(0.3));
    assert_eq!(
        balances(&pool).await,
        (
            "0.10000000".into(),
            "0.20000000".into(),
            "0.00000000".into(),
            2,
            1
        )
    );
    let ledger: Vec<(String,String)> = sqlx::query_as(
        "SELECT user_entitlement_id, amount_usd::text FROM entitlement_usage_ledgers ORDER BY user_entitlement_id"
    ).fetch_all(&pool).await.unwrap();
    assert_eq!(
        ledger,
        vec![
            ("later".into(), "0.05000000".into()),
            ("sooner".into(), "0.10000000".into())
        ]
    );
}

#[tokio::test]
async fn standalone_and_unlimited_wallets_keep_their_funding_boundaries() {
    let Some((_server, pool)) = fixture().await else {
        return;
    };
    let repo = SqlxSettlementRepository::new(pool.clone());
    let before = balances(&pool).await;
    pending(&pool, "standalone", 0.4).await;
    query("INSERT INTO api_keys(id,user_id,key_hash,is_standalone) VALUES ('key','owner','fixture',true)").execute(&pool).await.unwrap();
    let mut standalone = input("standalone", 0.4);
    standalone.api_key_id = Some("key".into());
    let refused = repo.settle_usage(standalone).await.unwrap().unwrap();
    assert_eq!(refused.billing_status, "insufficient_quota");
    assert_eq!(refused.wallet_id, None);
    assert_eq!(balances(&pool).await, before);
    query("UPDATE wallets SET limit_mode='unlimited' WHERE id='owner'")
        .execute(&pool)
        .await
        .unwrap();
    pending(&pool, "unlimited", 0.4).await;
    let settled = repo
        .settle_usage(input("unlimited", 0.4))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(settled.billing_status, "settled");
    assert_eq!(settled.wallet_balance_before, settled.wallet_balance_after);
    assert_eq!(
        balances(&pool).await,
        (
            "0.10000000".into(),
            "0.20000000".into(),
            "0.10000000".into(),
            2,
            1
        )
    );
}
