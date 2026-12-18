//! Reconcile the same four requests with a single upstream and with a scored
//! account pool. Check the selected account, wallet and reports on loopback.
use std::time::Duration;

use aether_analytics::{channel_report, daily_report, Breakdown, Calendar, DailyQuery, Scope, Usd};
use aether_crypto::{encrypt_python_fernet_plaintext, DEVELOPMENT_ENCRYPTION_KEY};
use aether_data_contracts::repository::usage::UsageReadRepository;
use aether_data_runtime::repository::usage::SqlxUsageReadRepository;
use aether_gateway::{build_router_with_state, AppState, GatewayDataConfig, UsageRuntimeConfig};
use aether_testing_harness::{
    prepare_aether_postgres_schema, ManagedPostgresServer, SpawnedServer,
};
use axum::response::{IntoResponse, Response};
use axum::{routing::post, Json, Router};
use chrono::{TimeDelta, Timelike, Utc};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use sqlx::{query, query_scalar, PgPool};

type TestResult = Result<(), Box<dyn std::error::Error>>;
const LOCAL_KEY: &str = "sk-charging-daily-test";
const MODEL: &str = "gpt-5-mini";

#[derive(Clone, Copy)]
enum Accounts {
    Single,
    ScoredPool,
}

async fn upstream(Json(body): Json<Value>) -> Response {
    assert_eq!(body["model"], MODEL);
    assert_eq!(body["messages"][0]["role"], "user");
    assert!(body.get("input").is_none());
    let usage = json!({"prompt_tokens":1,"completion_tokens":1,"total_tokens":2});
    if body["stream"] == true {
        let mut sse = String::new();
        for chunk in [
            json!({"choices":[{"index":0,"delta":{"role":"assistant","content":"ok"},"finish_reason":null}]}),
            json!({"choices":[{"index":0,"delta":{},"finish_reason":"stop"}]}),
            json!({"choices":[],"usage":usage}),
        ] {
            let mut message = json!({"id":"chatcmpl-test","model":MODEL,"created":1700000000,"object":"chat.completion.chunk"});
            message
                .as_object_mut()
                .unwrap()
                .extend(chunk.as_object().unwrap().clone());
            sse.push_str(&format!("data: {message}\n\n"));
        }
        sse.push_str("data: [DONE]\n\n");
        return ([("content-type", "text/event-stream")], sse).into_response();
    }
    Json(json!({
        "id":"chatcmpl-test","object":"chat.completion","model":MODEL,"created":1700000000,
        "choices":[{"index":0,"message":{"role":"assistant","content":"ok"},"finish_reason":"stop"}],
        "usage":usage
    })).into_response()
}

async fn seed(pool: &PgPool, mock: &str, reset_zone: &str) -> TestResult {
    sqlx::raw_sql(r#"
        INSERT INTO users(id,username,email_verified) VALUES ('owner','owner',true);
        INSERT INTO wallets(id,user_id,balance,gift_balance,limit_mode,created_at,updated_at)
        VALUES ('wallet','owner',0.0009,0.5,'finite',now(),now());
        INSERT INTO user_preferences(id,user_id,allow_wallet_overage) VALUES ('prefs','owner',true);
        INSERT INTO billing_plans(id,title,price_amount,duration_unit,duration_value,entitlements_json,created_at,updated_at)
        VALUES ('plan','Test plan',3,'month',1,'[]',now(),now());
        INSERT INTO payment_orders(id,order_no,wallet_id,user_id,amount_usd,payment_method,created_at)
        VALUES ('order','order','wallet','owner',1,'test',now());
        INSERT INTO routing_groups(id,name,version,is_system_default,enabled,config_json,created_at,updated_at)
        VALUES ('route','system-default',1,true,true,'{"rules":[],"default_policy":{"priority_mode":"provider","scheduling_mode":"cache_affinity"},"billing_multiplier":0.8}',1,1);
        INSERT INTO providers(id,name,provider_type,enable_format_conversion)
        VALUES ('provider','Local','openai',true);
        INSERT INTO global_models(id,name,default_price_per_request,supported_capabilities)
        VALUES ('global','gpt-5-mini',0.001,'{"chat":true,"streaming":true}');
        INSERT INTO models(id,provider_id,global_model_id,provider_model_name,price_per_request,supports_streaming)
        VALUES ('model','provider','global','gpt-5-mini',0.001,true);
    "#).execute(pool).await?;
    query(
        r#"INSERT INTO user_plan_entitlements(
               id,user_id,plan_id,payment_order_id,starts_at,expires_at,
               entitlements_snapshot,created_at,updated_at)
           VALUES ('grant','owner','plan','order',now()-interval '1 hour',
                   now()+interval '1 day',$1,now(),now())"#,
    )
    .bind(json!([{"type":"daily_quota","daily_quota_usd":0.00115,"reset_timezone":reset_zone}]))
    .execute(pool)
    .await?;
    query(
        r#"INSERT INTO api_keys(id,user_id,name,key_hash,allowed_api_formats)
           VALUES ('key','owner','Local',$1,'["openai:chat","openai:responses"]')"#,
    )
    .bind(format!("{:x}", Sha256::digest(LOCAL_KEY)))
    .execute(pool)
    .await?;
    query(
        "INSERT INTO provider_endpoints(id,provider_id,base_url,api_format,api_family,endpoint_kind)
         VALUES ('endpoint','provider',$1,'openai:chat','openai','chat_completions')",
    )
    .bind(format!("{mock}/v1"))
    .execute(pool)
    .await?;
    query(
        r#"INSERT INTO provider_api_keys(
               id,name,provider_id,auth_type,api_key,api_formats,rate_multipliers,total_tokens,total_cost_usd)
           VALUES ('upstream','Local','provider','api_key',$1,'["openai:chat"]','{"openai:chat":0.5}',0,0)"#,
    )
    .bind(encrypt_python_fernet_plaintext(DEVELOPMENT_ENCRYPTION_KEY, "local-only")?)
    .execute(pool)
    .await?;
    Ok(())
}

async fn seed_scored_pool(pool: &PgPool) -> TestResult {
    // A direct selection would pick the unscored original account first.
    // Give it a different cost so bypassing the pool also breaks reconciliation.
    sqlx::raw_sql(
        r#"
        UPDATE providers SET config='{"pool_advanced":{"probing_enabled":false,
            "scheduling_presets":[{"preset":"load_balance","enabled":true}]}}'
        WHERE id='provider';
        INSERT INTO provider_api_keys(
            id,name,provider_id,is_active,auth_type,api_key,api_formats,rate_multipliers,
            total_tokens,total_cost_usd,internal_priority)
        SELECT 'pooled-'||n,'Pooled-'||n,provider_id,n<>1,auth_type,api_key,api_formats,
               rate_multipliers,0,0,10
        FROM provider_api_keys CROSS JOIN generate_series(1,128) n WHERE id='upstream';
        UPDATE provider_api_keys SET internal_priority=1,rate_multipliers='{"openai:chat":2}'
        WHERE id='upstream';
        INSERT INTO pool_member_scores(
            id,pool_kind,pool_id,member_kind,member_id,capability,scope_kind,score,
            hard_state,score_reason,last_ranked_at,updated_at,last_scheduled_at)
        SELECT 'score-'||n,'provider_key_pool','provider','provider_api_key','pooled-'||n,
               'account','account',1000-n,CASE WHEN n=2 THEN 'cooldown' ELSE 'available' END,
               '{}'::jsonb,1,1,EXTRACT(EPOCH FROM now())::bigint
        FROM generate_series(1,128) n;
    "#,
    )
    .execute(pool)
    .await?;
    Ok(())
}

async fn request(
    client: &reqwest::Client,
    gateway: &str,
    convert: bool,
    stream: bool,
) -> TestResult {
    let (path, body) = if convert {
        (
            "responses",
            json!({"model":MODEL,"input":"hello","max_output_tokens":12,"stream":stream}),
        )
    } else {
        (
            "chat/completions",
            json!({"model":MODEL,"messages":[{"role":"user","content":"hello"}],"max_tokens":12,"stream":stream}),
        )
    };
    let response = client
        .post(format!("{gateway}/v1/{path}"))
        .bearer_auth(LOCAL_KEY)
        .json(&body)
        .send()
        .await?;
    let status = response.status();
    let text = response.text().await?;
    assert_eq!(status, 200, "{path} stream={stream} {text}");
    if stream {
        assert!(
            text.contains(if convert {
                "response.completed"
            } else {
                "[DONE]"
            }),
            "{text}"
        );
        let data: Vec<Value> = text
            .lines()
            .filter_map(|line| line.strip_prefix("data:"))
            .map(str::trim)
            .filter(|line| !line.is_empty() && *line != "[DONE]")
            .map(serde_json::from_str)
            .collect::<Result<_, _>>()?;
        let field = if convert {
            "/delta"
        } else {
            "/choices/0/delta/content"
        };
        assert!(
            data.iter()
                .any(|v| v.pointer(field).and_then(Value::as_str) == Some("ok")),
            "{text}"
        );
    } else {
        let value: Value = serde_json::from_str(&text)?;
        if convert {
            assert_eq!(value["object"], "response");
            assert_eq!(value["output"][0]["content"][0]["text"], "ok");
        } else {
            assert_eq!(value["choices"][0]["message"]["content"], "ok");
        }
    }
    Ok(())
}

#[test]
fn converted_and_streamed_requests_reconcile_with_wallet_and_daily_reports() {
    run_scenario(Accounts::Single);
}

#[test]
fn scored_pool_requests_reconcile_with_wallet_and_daily_reports() {
    run_scenario(Accounts::ScoredPool);
}

fn run_scenario(accounts: Accounts) {
    // The unoptimized router and stream conversion futures share a thread.
    // Match the gateway test stack without depending on the caller's environment.
    let thread = std::thread::Builder::new()
        .name("charging-daily".into())
        .stack_size(16 * 1024 * 1024)
        .spawn(move || {
            tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .unwrap()
                .block_on(check_daily_charges(accounts))
                .unwrap();
        })
        .unwrap();
    if let Err(panic) = thread.join() {
        std::panic::resume_unwind(panic);
    }
}

async fn check_daily_charges(accounts: Accounts) -> TestResult {
    let db = ManagedPostgresServer::start().await?;
    prepare_aether_postgres_schema(db.database_url()).await?;
    let pool = PgPool::connect(db.database_url()).await?;
    let mock =
        SpawnedServer::start(Router::new().route("/v1/chat/completions", post(upstream))).await?;
    // Keep the four requests and their daily quota well away from midnight.
    // Advance the reporting clock to query this day as a completed period.
    let now = Utc::now();
    let (day, zone) = if (6..18).contains(&now.hour()) {
        (now.date_naive(), "UTC")
    } else {
        ((now + TimeDelta::hours(12)).date_naive(), "Etc/GMT-12")
    };
    let calendar = Calendar::new(&day.to_string(), zone, now + TimeDelta::days(2))?;
    seed(&pool, mock.base_url(), zone).await?;
    if matches!(accounts, Accounts::ScoredPool) {
        seed_scored_pool(&pool).await?;
    }
    let config = GatewayDataConfig::from_postgres_url(db.database_url(), false)
        .with_encryption_key(DEVELOPMENT_ENCRYPTION_KEY);
    let state = AppState::new()?
        .with_data_config_and_background_isolation(config, false)?
        .with_usage_runtime_config(UsageRuntimeConfig {
            enabled: true,
            ..Default::default()
        })?;
    state.ensure_system_default_routing_group().await?;
    let server = SpawnedServer::start(build_router_with_state(state)).await?;
    let client = reqwest::Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(30))
        .build()?;
    let send = |convert, stream| request(&client, server.base_url(), convert, stream);
    tokio::try_join!(
        send(false, false),
        send(false, true),
        send(true, false),
        send(true, true)
    )?;
    tokio::time::timeout(Duration::from_secs(30), async {
        loop {
            let complete: i64 = query_scalar(
                "SELECT count(*) FROM usage_settlement_snapshots
                 WHERE billing_status='settled' AND allocation_status='complete'",
            )
            .fetch_one(&pool)
            .await?;
            if complete >= 4 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        Ok::<_, sqlx::Error>(())
    })
    .await??;
    check_allocations(&pool, accounts).await?;
    // Neither customer charges nor procurement costs should follow a new price.
    sqlx::raw_sql(
        r#"UPDATE routing_groups SET config_json='{"billing_multiplier":1.5}';
        UPDATE models SET price_per_request=7;
        UPDATE provider_api_keys SET rate_multipliers='{"openai:chat":2}'"#,
    )
    .execute(&pool)
    .await?;
    for projection in [false, true] {
        let repo =
            SqlxUsageReadRepository::new(pool.clone()).with_overview_projection_reads(projection);
        check_reports(&repo, &calendar).await?;
    }
    drop(server);
    pool.close().await;
    Ok(())
}

async fn check_allocations(pool: &PgPool, accounts: Accounts) -> TestResult {
    let counts: (i64, i64, i64, i64) = sqlx::query_as(
        "SELECT count(*), count(*) FILTER (WHERE has_format_conversion),
                count(*) FILTER (WHERE is_stream),
                count(*) FILTER (WHERE quota_covered_amount_usd+wallet_debit_amount_usd=0.0008
                    AND billing_actual_total_cost_usd=0.0005)
         FROM usage JOIN usage_settlement_snapshots USING(request_id)",
    )
    .fetch_one(pool)
    .await?;
    assert_eq!(counts, (4, 2, 2, 4));
    if matches!(accounts, Accounts::ScoredPool) {
        // The first score is stale (disabled key) and the second is cooling
        // down. All four requests must use eligible members of the first page.
        let selected: i64 = query_scalar(
            "SELECT count(*) FROM usage
             WHERE provider_api_key_id IN (
                 SELECT 'pooled-'||n FROM generate_series(3,65) n
             )",
        )
        .fetch_one(pool)
        .await?;
        assert_eq!(
            selected, 4,
            "unexpected selection outside the eligible score page"
        );
    }
    let correct: bool = query_scalar(
        "SELECT balance=0 AND gift_balance=0.49885 AND total_consumed=0.00205
             AND (SELECT sum(amount_usd) FROM entitlement_usage_ledgers)=0.00115
         FROM wallets WHERE id='wallet'",
    )
    .fetch_one(pool)
    .await?;
    assert!(correct);
    Ok(())
}

async fn check_reports(repo: &SqlxUsageReadRepository, calendar: &Calendar) -> TestResult {
    let usd = |value: &str| Some(value.parse::<Usd>().unwrap());
    for (scope, group_by) in [
        (Scope::Personal("owner".into()), Breakdown::Model),
        (Scope::Personal("owner".into()), Breakdown::ApiKey),
        (Scope::Installation, Breakdown::Provider),
        (Scope::Installation, Breakdown::Member),
        (Scope::Installation, Breakdown::Project),
        (Scope::Installation, Breakdown::Department),
    ] {
        let query = DailyQuery {
            scope,
            group_by,
            calendar: calendar.clone(),
        };
        let report = daily_report(&query, repo.daily_insights(&query).await?);
        let day = report.series.last().unwrap();
        let t = &day.totals;
        assert!(day.complete && !day.history_gap);
        assert_eq!(
            (t.requests, t.succeeded, t.settled, t.allocated, t.priced),
            (4, 4, 4, 4, 4)
        );
        assert_eq!(t.rated, usd("0.004"));
        assert_eq!(t.billable, usd("0.0032"));
        assert_eq!(t.quota, usd("0.00115"));
        assert_eq!(t.recharge, usd("0.0009"));
        assert_eq!(t.gift, usd("0.00115"));
        assert_eq!(t.wallet_debit, usd("0.00205"));
        assert_eq!(t.overdraft, usd("0"));
        assert_eq!(report.budget.spent, t.billable);
        assert_eq!(
            report
                .groups
                .iter()
                .map(|g| g.current.requests)
                .sum::<u64>(),
            4
        );
        assert_eq!(
            Usd::checked_sum(report.groups.iter().filter_map(|g| g.current.billable)),
            t.billable
        );
        assert_eq!(report.change.map(|c| c.delta), t.billable);
    }
    let other = DailyQuery {
        scope: Scope::Personal("no-usage".into()),
        group_by: Breakdown::Model,
        calendar: calendar.clone(),
    };
    let empty = daily_report(&other, repo.daily_insights(&other).await?);
    assert_eq!(empty.series.last().unwrap().totals.requests, 0);
    assert!(empty.groups.is_empty());
    let channels = channel_report(calendar, repo.channel_insights(calendar).await?);
    let total = channels.series.last().unwrap();
    assert_eq!((total.final_success, total.cost_samples), (4, 4));
    assert_eq!((total.first_attempts, total.first_success), (4, 4));
    assert_eq!((total.recovered, total.missing_trace), (0, 0));
    assert_eq!(total.upstream_cost, usd("0.002"));
    Ok(())
}
