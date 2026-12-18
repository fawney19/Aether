use super::*;
use aether_analytics::{channel_report, daily_report};
use aether_data_contracts::repository::usage::{UsageReadRepository, UsageWriteRepository};

#[tokio::test]
#[ignore = "requires an isolated AETHER_TEST_DATABASE_URL with create database permission"]
async fn live_daily_insights_reconcile_projection_scope_and_attempts() {
    use futures_util::FutureExt;
    let options = std::env::var("AETHER_TEST_DATABASE_URL")
        .unwrap()
        .parse::<sqlx::postgres::PgConnectOptions>()
        .unwrap();
    let admin = sqlx::postgres::PgPoolOptions::new()
        .max_connections(1)
        .connect_with(options.clone())
        .await
        .unwrap();
    let name = format!("daily_{}", uuid::Uuid::new_v4().simple());
    sqlx::query(&format!("CREATE DATABASE {name}"))
        .execute(&admin)
        .await
        .unwrap();
    let pool = sqlx::postgres::PgPoolOptions::new()
        .max_connections(2)
        .connect_with(options.database(&name))
        .await
        .unwrap();
    let outcome = std::panic::AssertUnwindSafe(reconcile(pool.clone()))
        .catch_unwind()
        .await;
    pool.close().await;
    sqlx::query(&format!("DROP DATABASE {name}"))
        .execute(&admin)
        .await
        .unwrap();
    if let Err(err) = outcome {
        std::panic::resume_unwind(err);
    }
}

async fn reconcile(pool: sqlx::PgPool) {
    crate::POSTGRES_MIGRATOR.run(&pool).await.unwrap();
    sqlx::raw_sql(r#"
        INSERT INTO users(id,username,email_verified) VALUES ('alice','Alice',false),('bob','Bob',false);
        INSERT INTO api_keys(id,user_id,name,key_hash,is_standalone) VALUES ('ak','alice','Cloud','ak',false);
        INSERT INTO analytics_key_assignments VALUES ('ak','2026-01-01','Old','Ops'),('ak','2026-01-04 12:00+08','New','R&D');
        INSERT INTO usage(id,request_id,user_id,api_key_id,model,provider_name,status,billing_status,total_cost_usd,actual_total_cost_usd,created_at,request_metadata,first_byte_time_ms,response_time_ms)
        VALUES
        ('d1','d1','alice','ak','m1','x','completed','settled',4,3,'2026-01-03 22:00+08','{}',90,1000),
        ('d2','d2','alice','ak','m1','x','completed','settled',8,4,'2026-01-04 08:00+08','{}',100,1100),
        ('d3','d3','alice','ak','m2','x','completed','settled',10,5,'2026-01-04 23:59+08',
        '{"billing_multiplier_snapshot":{"version":1,"multiplier":0.8,"factors":{"promotion":0.8}}}',200,1200),
        ('d4','d4','bob',NULL,'b','y','completed','settled',22,20,'2026-01-04 14:00+08','{}',120,1400),
        ('d5','d5','bob',NULL,'b','y','failed','void',0,0,'2026-01-04 15:00+08','{}',NULL,100),
        ('d6','d6','alice','ak','m2','x','completed','settled',40,35,'2026-01-05 00:00+08','{}',200,1000),
        ('d7','d7','alice','ak','m2','x','completed','settled',18,18,'2026-01-04 13:00+08','{}',200,1000);
        UPDATE usage_attribution_snapshots SET record_kind='session' WHERE request_id='d7';
        INSERT INTO providers(id,name,provider_type) VALUES ('pa','Alpha','custom'),('pb','Beta','custom');
        UPDATE usage SET provider_id='pb' WHERE request_id IN ('d3','d4');
        INSERT INTO request_candidates(id,request_id,candidate_index,provider_id,status,status_code,created_at,latency_ms)
        VALUES ('t0','d3',0,NULL,'skipped',NULL,'2026-01-04 23:58+08',NULL),
        ('t1','d3',1,'pa','failed',429,'2026-01-04 23:59+08',50),
        ('t2','d3',2,'pb','success',200,'2026-01-05 00:01+08',700),
        ('t3','d4',0,'pb','success',200,'2026-01-04 14:00+08',1200);
        "#).execute(&pool).await.unwrap();
    let repo = SqlxUsageReadRepository::new(pool.clone()).with_overview_projection_reads(true);
    let cal = Calendar::new("2026-01-04", "Asia/Shanghai", Utc::now()).unwrap();
    let mut q = DailyQuery {
        calendar: cal.clone(),
        scope: Scope::Personal("alice".into()),
        group_by: Breakdown::Model,
    };
    repo.set_reporting_budget(
        &BudgetChange::new("2026-01", q.scope.clone(), Some("150.05")).unwrap(),
    )
    .await
    .unwrap();
    let snapshot = repo.daily_insights(&q).await.unwrap();
    let personal = daily_report(&q, snapshot);
    let today = personal.series.last().unwrap();
    assert_eq!(today.totals.requests, 2);
    assert_eq!(today.totals.billable.unwrap().to_string(), "12.00000000");
    assert_eq!(personal.budget.limit.unwrap().to_string(), "150.05000000");
    assert_eq!(personal.budget.spent.unwrap().to_string(), "15.00000000");
    assert_eq!(personal.first_byte_p95_ms, Some(195.0));
    assert_eq!(personal.groups.len(), 2);
    // The two comparison days come from the detail pass. Use a later
    // report for the same month to exercise partial projected history.
    let mut later = q.clone();
    later.calendar = Calendar::new("2026-01-08", "Asia/Shanghai", Utc::now()).unwrap();
    let raw = daily_report(&later, repo.daily_insights(&later).await.unwrap());
    let mut global = later.clone();
    global.scope = Scope::Installation;
    let baseline = daily_report(&global, repo.daily_insights(&global).await.unwrap());
    let hour = cal.start + chrono::Duration::hours(8);
    assert!(repo.rebuild_overview_bucket("hour", hour).await.unwrap());
    let total: String = sqlx::query_scalar("SELECT t.metrics->>'billable' FROM analytics_hourly_totals t
          JOIN stats_bucket_state s ON t.bucket_start=s.bucket_start AND s.granularity='hour' AND s.projection_version='overview-v2'
            AND s.built_at=t.published_at AND s.built_revision=t.source_revision WHERE t.bucket_start=$1")
          .bind(hour).fetch_one(&pool).await.unwrap();
    assert_eq!(Usd::budget(&total).unwrap().to_string(), "4.00000000");
    let published = daily_report(&global, repo.daily_insights(&global).await.unwrap());
    assert_eq!(
        serde_json::to_value(&baseline.series).unwrap(),
        serde_json::to_value(&published.series).unwrap()
    );

    // Compare complete and fractional UTC offsets, including the edges of the
    // selected window. A different local date must not change the owner filter.
    let without_projections =
        SqlxUsageReadRepository::new(pool.clone()).with_overview_projection_reads(false);
    for zone in ["Asia/Kolkata", "Asia/Kathmandu"] {
        for scope in [Scope::Installation, Scope::Personal("alice".into())] {
            let shifted = DailyQuery {
                calendar: Calendar::new("2026-01-08", zone, Utc::now()).unwrap(),
                group_by: Breakdown::Model,
                scope,
            };
            let expected = daily_report(
                &shifted,
                without_projections.daily_insights(&shifted).await.unwrap(),
            );
            let actual = daily_report(&shifted, repo.daily_insights(&shifted).await.unwrap());
            assert_eq!(
                serde_json::to_value(expected.series).unwrap(),
                serde_json::to_value(actual.series).unwrap()
            );
        }
    }

    // Mixed versions during a rolling update cannot reuse stale totals.
    sqlx::query("UPDATE analytics_hourly_totals SET published_at=published_at-interval '1 second',
            metrics=jsonb_set(metrics, '{request_count}', '99') || '{\"billable\":\"99\"}' WHERE bucket_start=$1")
           .bind(hour).execute(&pool).await.unwrap();
    let fallback = daily_report(&global, repo.daily_insights(&global).await.unwrap());
    assert_eq!(
        serde_json::to_value(&baseline.series).unwrap(),
        serde_json::to_value(&fallback.series).unwrap()
    );
    let projected = daily_report(&later, repo.daily_insights(&later).await.unwrap());
    assert_eq!(
        serde_json::to_value(&raw.series).unwrap(),
        serde_json::to_value(&projected.series).unwrap()
    );
    sqlx::query("UPDATE usage SET actual_total_cost_usd=6 WHERE request_id='d2'")
        .execute(&pool)
        .await
        .unwrap();
    let changed = daily_report(&q, repo.daily_insights(&q).await.unwrap());
    assert_eq!(changed.budget.spent.unwrap().to_string(), "17.00000000");
    let dirty = daily_report(&later, repo.daily_insights(&later).await.unwrap());
    assert_eq!(dirty.budget.spent.unwrap().to_string(), "52.00000000");
    q.scope = Scope::Installation;
    q.group_by = Breakdown::Project;
    let all = daily_report(&q, repo.daily_insights(&q).await.unwrap());
    assert_eq!(all.groups.len(), 3);
    assert_eq!(
        all.series
            .last()
            .unwrap()
            .totals
            .billable
            .unwrap()
            .to_string(),
        "34.00000000"
    );
    assert!(all.budget.limit.is_none());
    let assignment = Assignment {
        api_key_id: "ak".into(),
        project: Some("Future".into()),
        department: None,
    };
    for _ in 0..2 {
        repo.assign_reporting_key(&assignment).await.unwrap();
    }
    let count: i64 =
        sqlx::query_scalar("SELECT count(*) FROM analytics_key_assignments WHERE project='Future'")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(count, 1);
    for group in [
        Breakdown::Project,
        Breakdown::Department,
        Breakdown::Member,
        Breakdown::Provider,
        Breakdown::ApiKey,
    ] {
        q.group_by = group;
        let report = daily_report(&q, repo.daily_insights(&q).await.unwrap());
        assert_eq!(
            report
                .groups
                .iter()
                .map(|r| r.current.requests)
                .sum::<u64>(),
            4
        );
        assert_eq!(
            Usd::checked_sum(report.groups.iter().filter_map(|r| r.current.billable))
                .unwrap()
                .to_string(),
            "34.00000000"
        );
        if group == Breakdown::ApiKey {
            assert!(report
                .groups
                .iter()
                .any(|r| r.project.as_deref() == Some("Future")));
        } else if group == Breakdown::Project {
            assert!(report
                .groups
                .iter()
                .any(|r| r.label.as_deref() == Some("Old") && r.current.requests == 1));
            assert!(report
                .groups
                .iter()
                .all(|r| r.label.as_deref() != Some("Future")));
        }
    }
    let ch = channel_report(&cal, repo.channel_insights(&cal).await.unwrap());
    let row = ch.series.last().unwrap();
    assert_eq!(ch.recoveries.len(), 1);
    let route = &ch.recoveries[0];
    assert_eq!(route.from_id.as_deref(), Some("pa"));
    assert_eq!(route.to_id.as_deref(), Some("pb"));
    assert_eq!(route.from_name.as_deref(), Some("Alpha"));
    assert_eq!(route.to_name.as_deref(), Some("Beta"));
    assert_eq!(route.requests, 1);
    assert_eq!(
        ch.recoveries.iter().map(|r| r.requests).sum::<u64>(),
        row.recovered
    );
    assert_eq!(
        (
            row.first_attempts,
            row.first_success,
            row.attempts,
            row.recovered,
            row.missing_trace
        ),
        (2, 1, 3, 1, 2)
    );
    assert_eq!(row.upstream_cost.unwrap().to_string(), "31.00000000");
    assert_eq!(
        (row.final_success, row.final_failed, row.rate_limited),
        (3, 1, 1)
    );
    assert!(ch
        .providers
        .iter()
        .any(|r| r.provider_id.as_deref() == Some("pa") && r.recovered == 1));
    sqlx::query("INSERT INTO usage_settlement_snapshots(request_id,billing_status,billing_total_cost_usd,
          billing_actual_total_cost_usd,quota_covered_amount_usd,wallet_consumed_amount_usd,wallet_debit_amount_usd,
          wallet_recharge_debit_usd,wallet_gift_debit_usd,wallet_overdraft_usd,allocation_status)
          VALUES('d2','settled',8,6,2,4,4,2.5,1.5,0,'complete')").execute(&pool).await.unwrap();
    let allocated = daily_report(&later, repo.daily_insights(&later).await.unwrap());
    assert!(repo.rebuild_overview_bucket("hour", hour).await.unwrap());
    let corrected = daily_report(&global, repo.daily_insights(&global).await.unwrap());
    assert_eq!(corrected.budget.spent.unwrap().to_string(), "72.00000000");
    let after_rebuild = daily_report(&later, repo.daily_insights(&later).await.unwrap());
    assert_eq!(
        serde_json::to_value(&allocated.series).unwrap(),
        serde_json::to_value(&after_rebuild.series).unwrap()
    );
    let detail = after_rebuild
        .series
        .iter()
        .find(|d| d.day == cal.day)
        .unwrap();
    assert_eq!(detail.totals.allocated, 1);
    assert_eq!(detail.totals.settled, 2);
    assert_eq!(detail.totals.quota.unwrap().to_string(), "2.00000000");
    assert_eq!(detail.totals.gift.unwrap().to_string(), "1.50000000");
    assert_eq!(detail.totals.recharge.unwrap().to_string(), "2.50000000");

    sqlx::query(
        "UPDATE stats_bucket_state SET coverage_status='unrecoverable' WHERE
          projection_version='overview-v2' AND granularity='hour' AND bucket_start=$1",
    )
    .bind(hour)
    .execute(&pool)
    .await
    .unwrap();
    let missing = daily_report(&later, repo.daily_insights(&later).await.unwrap());
    assert!(missing.budget.forecast.is_none());
    assert!(!missing.budget.complete);
    assert!(missing
        .series
        .iter()
        .any(|d| d.day == cal.day && d.history_gap));

    repo.set_reporting_budget(&BudgetChange::new("2026-01", later.scope.clone(), None).unwrap())
        .await
        .unwrap();
    assert!(repo.daily_insights(&later).await.unwrap().budget.is_none());

    sqlx::query("INSERT INTO usage(id,request_id,user_id,model,provider_name,status,billing_status,total_cost_usd,actual_total_cost_usd,created_at)
            SELECT 'many-'||n,'many-'||n,'bob','group-'||n,'example','completed','settled',2,1,'2026-01-04 14:00+08'
            FROM generate_series(1,105) AS n").execute(&pool).await.unwrap();
    q.group_by = Breakdown::Model;
    let many = daily_report(&q, repo.daily_insights(&q).await.unwrap());
    assert_eq!(many.groups.len(), 101);
    assert!(many.groups.last().unwrap().other);
    assert_eq!(
        many.groups.iter().map(|g| g.current.requests).sum::<u64>(),
        109
    );
    assert_eq!(
        Usd::checked_sum(many.groups.iter().filter_map(|r| r.current.billable))
            .unwrap()
            .to_string(),
        "139.00000000"
    );
    // A null owner in a snapshot must never fall back to the legacy user id.
    sqlx::raw_sql(
        "UPDATE usage_attribution_snapshots SET credential_owner_id=NULL WHERE request_id='d2';
            DELETE FROM usage_attribution_snapshots WHERE request_id='d3';",
    )
    .execute(&pool)
    .await
    .unwrap();
    q.scope = Scope::Personal("alice".into());
    let legacy = daily_report(&q, repo.daily_insights(&q).await.unwrap());
    assert_eq!(legacy.series.last().unwrap().totals.requests, 1);
    assert_eq!(
        legacy
            .groups
            .iter()
            .filter(|g| g.current.requests > 0)
            .count(),
        1
    );
    assert_eq!(
        legacy
            .series
            .last()
            .unwrap()
            .totals
            .billable
            .unwrap()
            .to_string(),
        "8.00000000"
    );
}

#[test]
fn projected_metrics_have_explicit_aggregation_rules() {
    let sql = totals_sql();
    let fields: Vec<_> = sql
        .lines()
        .filter_map(|line| {
            line.trim_end_matches(',')
                .rsplit_once(" AS ")
                .map(|(_, field)| field)
        })
        .collect();
    assert_eq!(
        fields,
        METRICS.iter().map(|&(name, _, _)| name).collect::<Vec<_>>()
    );
}
