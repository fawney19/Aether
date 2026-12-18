//! Opt-in local comparison. Runs in its own disposable database.
//! Only the legacy reference below issues one ledger query per grant.
use std::time::Instant;

use super::*;

async fn per_grant_reads(pool: &PgPool) -> (f64, f64, bool) {
    let rows: Vec<(String, serde_json::Value)> = sqlx::query_as(
        r#"SELECT id, entitlements_snapshot FROM user_plan_entitlements
            WHERE user_id = $1 AND status = 'active' AND starts_at <= NOW() AND expires_at > NOW()
            ORDER BY expires_at, created_at, id"#,
    )
    .bind("owner")
    .fetch_all(pool)
    .await
    .unwrap();
    let opt_in: bool =
        query_scalar("SELECT allow_wallet_overage FROM user_preferences WHERE user_id = $1")
            .bind("owner")
            .fetch_one(pool)
            .await
            .unwrap();
    let mut total = 0.0;
    let mut used = 0.0;
    for (id, snapshot) in rows {
        let amount = snapshot[0]["daily_quota_usd"].as_f64().unwrap();
        // The fixture has one UTC grant per entitlement and a fixed reporting day.
        let consumed: f64 = query_scalar(
            "SELECT COALESCE(SUM(amount_usd),0)::float8 FROM entitlement_usage_ledgers WHERE user_entitlement_id=$1 AND usage_date=$2",
        ).bind(id).bind(chrono::Utc::now().date_naive().to_string()).fetch_one(pool).await.unwrap();
        total += amount;
        used += consumed.min(amount);
    }
    (total, used, opt_in)
}

#[tokio::test]
#[ignore = "local PostgreSQL benchmark, measures repeated reads on synthetic grants"]
async fn daily_quota_lookup_latency() {
    let (_server, pool) = fixture().await.expect("benchmark requires local Postgres");
    let billing = SqlxBillingReadRepository::new(pool.clone());
    sqlx::raw_sql(r#"
        DELETE FROM user_plan_entitlements WHERE user_id = 'owner';
        INSERT INTO user_plan_entitlements(id, user_id, plan_id, payment_order_id, starts_at, expires_at, entitlements_snapshot, created_at, updated_at)
        SELECT 'grant-' || n, 'owner', 'plan', 'a', NOW() - interval '1 hour', NOW()+interval '1 day',
            '[{"type":"daily_quota","daily_quota_usd":1.0,"reset_timezone":"UTC"}]'::jsonb, NOW(), NOW()
        FROM generate_series(1,256) AS n;
        INSERT INTO entitlement_usage_ledgers (id,user_entitlement_id,user_id,request_id,amount_usd,balance_before,balance_after,usage_date,created_at)
        SELECT 'ledger-' || n || '-' || i, 'grant-' || n, 'owner','req-' || n || '-' || i,
            0.0625, 1 - (i-1)*0.0625, 1-i*0.0625, to_char(NOW() AT TIME ZONE 'UTC','YYYY-MM-DD'), NOW()
        FROM generate_series(1,256) AS n CROSS JOIN generate_series(1,4) AS i;
        ANALYZE entitlement_usage_ledgers;
    "#).execute(&pool).await.unwrap();
    println!(
        "active_grants,old_queries,batch_queries,old_p50_us,batch_p50_us,old_p95_us,batch_p95_us"
    );
    for n in [0_i32, 1, 16, 64, 256] {
        query("UPDATE user_plan_entitlements SET expires_at = CASE WHEN split_part(id, '-', 2)::int <= $1 THEN NOW() + interval '1 day' ELSE NOW() END")
            .bind(n).execute(&pool).await.unwrap();
        query("ANALYZE user_plan_entitlements")
            .execute(&pool)
            .await
            .unwrap();
        let mut samples = [Vec::new(), Vec::new()];
        for round in 0..44 {
            for offset in 0..2 {
                let index = (round + offset) % 2;
                let start = Instant::now();
                let result = if index == 0 {
                    per_grant_reads(&pool).await
                } else {
                    let available = billing
                        .find_user_daily_quota_availability("owner")
                        .await
                        .unwrap()
                        .unwrap();
                    assert_eq!(available.remaining_usd, f64::from(n) * 0.75);
                    (
                        available.total_quota_usd,
                        available.used_usd,
                        available.allow_wallet_overage,
                    )
                };
                let elapsed = start.elapsed().as_secs_f64() * 1e6;
                assert_eq!(result, (f64::from(n), f64::from(n) * 0.25, false));
                if round >= 4 {
                    samples[index].push(elapsed);
                }
            }
        }
        let [old, new] = samples.map(|mut values| {
            values.sort_by(f64::total_cmp);
            values
        });
        println!(
            "{n},{},{},{:.2},{:.2},{:.2},{:.2}",
            n + 2,
            if n == 0 { 1 } else { 2 },
            old[19],
            new[19],
            old[37],
            new[37]
        );
    }
}
