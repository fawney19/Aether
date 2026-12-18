//! Opt-in gateway benchmark. Starts and stops its own PostgreSQL with testkit.
//! No requests are sent to an upstream. See docs/pool-scheduling.md.
use super::*;
use crate::data::GatewayDataConfig;
use aether_testing_harness::{prepare_aether_postgres_schema, ManagedPostgresServer};
use sqlx::postgres::PgPoolOptions;
use std::time::Instant;

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "local Postgres benchmark, creates up to one million synthetic rows per table"]
async fn postgres_pool_cursor_latency() {
    // Keep repository and scheduler warnings available when a sample fails.
    // Scope the subscriber to this test's driving thread.
    let _diagnostics = tracing::subscriber::set_default(
        tracing_subscriber::fmt()
            .with_max_level(tracing::Level::WARN)
            .with_test_writer()
            .without_time()
            .with_ansi(false)
            .finish(),
    );
    let count = std::env::var("AETHER_POOL_BENCH_SIZE")
        .map(|value| value.parse::<i32>().expect("integer sample size"))
        .unwrap_or(100_000);
    assert!((1024..=1_000_000).contains(&count));
    let mut postgres = ManagedPostgresServer::start().await.unwrap();
    prepare_aether_postgres_schema(postgres.database_url())
        .await
        .unwrap();
    let db = PgPoolOptions::new()
        .max_connections(1)
        .connect(postgres.database_url())
        .await
        .unwrap();
    sqlx::raw_sql(r#"
        INSERT INTO providers (id,name,provider_type,config)
        VALUES ('provider-pool','Synthetic','custom','{"pool_advanced":{}}');
        INSERT INTO provider_endpoints (id,provider_id,base_url,api_format,api_family,endpoint_kind)
        VALUES ('endpoint-1','provider-pool','https://example.invalid','openai:chat','openai','chat');
        INSERT INTO global_models (id,name) VALUES ('global-model-1','gpt-5');
        INSERT INTO models (id,provider_id,global_model_id,provider_model_name)
        VALUES ('model-1','provider-pool','global-model-1','gpt-5');
    "#).execute(&db).await.unwrap();
    sqlx::query(r#"
        INSERT INTO provider_api_keys (id,name,provider_id,is_active,auth_type,api_formats,
                                       total_tokens,total_cost_usd,internal_priority,last_used_at)
        SELECT 'k-'||n, 'Synthetic-'||n, 'provider-pool', n%23<>0, 'api_key',
            CASE WHEN n%37=0 THEN '["test:other"]'::json
                 WHEN n%3=0 THEN '["openai:chat"]'::json END,
            0, 0, (n%10)+1,
            CASE WHEN n%5<>0 THEN '2026-12-01T00:00:00Z'::timestamptz - (n%503)*interval '1 second' END
        FROM generate_series(1,$1::int) n
    "#).bind(count).execute(&db).await.unwrap();
    sqlx::raw_sql("ANALYZE provider_api_keys; ANALYZE providers; ANALYZE provider_endpoints; ANALYZE models; ANALYZE global_models;").execute(&db).await.unwrap();

    let config = GatewayDataConfig::from_postgres_url(postgres.database_url(), false)
        .with_encryption_key(aether_crypto::DEVELOPMENT_ENCRYPTION_KEY);
    let data = GatewayDataState::from_config(config).unwrap();
    let app = AppState::new().unwrap().with_data_state_for_tests(data);
    let mut group = sample_eligible_candidate(
        "provider-pool",
        "endpoint-1",
        "pool-group",
        10,
        Some(
            json!({"pool_advanced":{"scheduling_presets":[{"preset":"load_balance","enabled":true}]}}),
        ),
    );
    group.candidate.provider_type = "custom".into();
    std::sync::Arc::make_mut(&mut group.transport)
        .provider
        .provider_type = "custom".into();
    eprintln!(
        "synthetic_keys={count} debug_assertions={}",
        cfg!(debug_assertions)
    );
    measure(&app, &group, "rotating", false, 1, 100).await;
    drop(app);

    // Use a fresh process-local data state so earlier misses cannot affect the
    // scored result. Suppress asynchronous feedback by marking recent interest.
    sqlx::query(
        r#"
        INSERT INTO pool_member_scores (id,pool_kind,pool_id,member_kind,member_id,capability,
            scope_kind,score,hard_state,score_reason,last_ranked_at,updated_at,last_scheduled_at)
        SELECT 's-'||n,'provider_key_pool','provider-pool','provider_api_key','k-'||n,
            'account','account',(n*37)%10000,
            CASE WHEN n%17=0 THEN 'cooldown' WHEN n%11=0 THEN 'unknown' ELSE 'available' END,
            '{}'::jsonb,1000000-(n%503),1000000,EXTRACT(EPOCH FROM now())::bigint
        FROM generate_series(1,$1::int) n
    "#,
    )
    .bind(count)
    .execute(&db)
    .await
    .unwrap();
    sqlx::query("ANALYZE pool_member_scores")
        .execute(&db)
        .await
        .unwrap();
    let config = GatewayDataConfig::from_postgres_url(postgres.database_url(), false)
        .with_encryption_key(aether_crypto::DEVELOPMENT_ENCRYPTION_KEY);
    let data = GatewayDataState::from_config(config).unwrap();
    let app = AppState::new().unwrap().with_data_state_for_tests(data);
    measure(&app, &group, "ranked", true, 1, 100).await;
    measure(&app, &group, "ranked", true, 8, 400).await;
    drop(app);
    db.close().await;
    postgres.stop().unwrap();
}

async fn measure(
    app: &AppState,
    group: &EligibleLocalExecutionCandidate,
    name: &str,
    ranked: bool,
    concurrency: usize,
    samples: usize,
) {
    use futures_util::{stream, StreamExt};
    let run = |sample: usize| async move {
        let started = Instant::now();
        let mut cursor =
            PoolKeyCursor::new(PlannerAppState::new(app), group.clone(), None, None, None);
        assert!(matches!(
            cursor.pool_key_order,
            StoredPoolKeyCandidateOrder::LoadBalance { .. }
        ));
        let candidate = cursor.next_key().await.unwrap_or_else(|| {
            panic!(
                "no eligible account mode={name} concurrency={concurrency} sample={sample} \
                 elapsed_ms={} order={:?} score_offset={} scanned={} skips={:?} database={:?}",
                started.elapsed().as_millis(),
                cursor.pool_key_order,
                cursor.score_next_offset,
                cursor.scan.scanned_keys(),
                cursor.skip_reason_counts,
                app.data.database_pool_summary(),
            )
        });
        let elapsed = started.elapsed();
        assert!(candidate.candidate.key_id.starts_with("k-"));
        assert_eq!(cursor.score_next_offset > 0, ranked);
        assert!(cursor.scan.scanned_keys() <= 64);
        elapsed.as_secs_f64() * 1000.0
    };
    let first = run(0).await;
    let before = pool_stage_totals();
    let started = Instant::now();
    let mut times = stream::iter(1..=samples)
        .map(run)
        .buffer_unordered(concurrency)
        .collect::<Vec<_>>()
        .await;
    let rate = samples as f64 / started.elapsed().as_secs_f64();
    times.sort_unstable_by(f64::total_cmp);
    let percentile = |pct: usize| times[(samples * pct).div_ceil(100) - 1];
    eprintln!("pool_cursor {name} concurrency={concurrency} n={samples} first={first:.3}ms p50={:.3}ms p95={:.3}ms p99={:.3}ms cursors/s={rate:.1}",
        percentile(50), percentile(95), percentile(99));
    // Aggregate observations are truncated to whole milliseconds by the
    // gateway. Stages can overlap, so they should not be added together.
    for (stage, total) in pool_stage_totals() {
        let elapsed = total.saturating_sub(before.get(&stage).copied().unwrap_or(0));
        if elapsed > 0 {
            eprintln!("pool_stage {name} concurrency={concurrency} stage={stage} sum_ms={elapsed} n={samples}");
        }
    }
}

fn pool_stage_totals() -> std::collections::BTreeMap<String, u64> {
    crate::observability::stage_metrics::gateway_stage_metric_samples()
        .into_iter()
        .filter(|sample| sample.name == "gateway_stage_latency_sum_ms")
        .filter_map(|sample| {
            let label = sample
                .labels
                .into_iter()
                .find(|label| label.key == "stage" && label.value.starts_with("pool_"))?;
            Some((label.value, sample.value))
        })
        .collect()
}
