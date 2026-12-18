use super::*;

#[tokio::test]
#[ignore = "requires AETHER_TEST_DATABASE_URL and PostgreSQL migrations"]
async fn live_pending_batch_persists_auxiliary_state_and_preserves_terminal_conflicts() {
    let database_url = std::env::var("AETHER_TEST_DATABASE_URL")
        .expect("AETHER_TEST_DATABASE_URL must point at the test database");
    let factory = PostgresPoolFactory::new(PostgresPoolConfig {
        database_url,
        min_connections: 1,
        max_connections: 2,
        acquire_timeout_ms: 10_000,
        idle_timeout_ms: 30_000,
        max_lifetime_ms: 60_000,
        statement_cache_capacity: 64,
        require_ssl: false,
    })
    .expect("factory should build");
    let repository =
        SqlxUsageReadRepository::new(factory.connect_lazy().expect("lazy pool should build"));
    crate::run_migrations(repository.pool())
        .await
        .expect("test database migrations should succeed");

    let suffix = uuid::Uuid::new_v4().simple().to_string();
    let rich_request_id = format!("req-pending-batch-rich-{suffix}");
    let simple_request_id = format!("req-pending-batch-simple-{suffix}");
    let terminal_request_id = format!("req-pending-batch-terminal-{suffix}");
    let streaming_request_id = format!("req-pending-batch-streaming-{suffix}");
    let provider_name = format!("pending-batch-provider-{suffix}");
    let user_id = uuid::Uuid::new_v4().to_string();
    let api_key_id = uuid::Uuid::new_v4().to_string();
    let provider_id = uuid::Uuid::new_v4().to_string();
    let provider_endpoint_id = uuid::Uuid::new_v4().to_string();
    let provider_key_id = uuid::Uuid::new_v4().to_string();
    let now_unix_secs = Utc::now().timestamp().max(0) as u64;

    let mut terminal = fast_clear_usage_record(
        &terminal_request_id,
        &provider_name,
        now_unix_secs,
        true,
        UsageBodyCaptureState::None,
        None,
    );
    terminal.candidate_id = Some("terminal-candidate".to_string());
    terminal.request_metadata = Some(json!({"terminal": true}));
    repository
        .upsert(terminal)
        .await
        .expect("terminal conflict seed should persist");
    repository
        .upsert(first_byte_usage_record(
            &streaming_request_id,
            &provider_name,
            now_unix_secs,
            Some(json!({"streaming": true})),
        ))
        .await
        .expect("streaming conflict seed should persist");

    let mut rich = fast_clear_usage_record(
        &rich_request_id,
        &provider_name,
        now_unix_secs,
        false,
        UsageBodyCaptureState::Inline,
        None,
    );
    rich.user_id = Some(user_id);
    rich.api_key_id = Some(api_key_id);
    rich.provider_id = Some(provider_id);
    rich.provider_endpoint_id = Some(provider_endpoint_id);
    rich.provider_api_key_id = Some(provider_key_id.clone());
    rich.request_headers = Some(json!({"x-request": "request-value"}));
    rich.request_body = Some(json!({"messages": [{"role": "user", "content": "hello"}]}));
    rich.request_body_state = Some(UsageBodyCaptureState::Inline);
    rich.provider_request_headers = Some(json!({"x-provider": "provider-value"}));
    rich.provider_request_body = Some(json!({"model": "gpt-5", "input": "hello"}));
    rich.provider_request_body_state = Some(UsageBodyCaptureState::Inline);
    rich.response_headers = Some(json!({"x-upstream": "upstream-value"}));
    rich.response_body = Some(json!({"phase": "pending"}));
    rich.response_body_state = Some(UsageBodyCaptureState::Inline);
    rich.client_response_headers = Some(json!({"x-client": "client-value"}));
    rich.client_response_body = Some(json!({"phase": "pending-client"}));
    rich.client_response_body_state = Some(UsageBodyCaptureState::Inline);
    rich.candidate_id = Some("rich-candidate".to_string());
    rich.candidate_index = Some(7);
    rich.key_name = Some("rich-key".to_string());
    rich.planner_kind = Some("rich-planner".to_string());
    rich.route_family = Some("rich-family".to_string());
    rich.route_kind = Some("rich-route".to_string());
    rich.execution_path = Some("rich-path".to_string());
    rich.local_execution_runtime_miss_reason = Some("rich-miss".to_string());
    rich.request_metadata = Some(json!({
        "trace_id": "rich-trace",
        "rate_multiplier": 0.75,
        "billing_snapshot_schema_version": "billing-v1",
        "settlement_snapshot": {"schema_version": "settlement-v1", "status": "pending"}
    }));

    let simple = fast_clear_usage_record(
        &simple_request_id,
        &provider_name,
        now_unix_secs,
        false,
        UsageBodyCaptureState::Inline,
        None,
    );
    let mut late_pending = fast_clear_usage_record(
        &terminal_request_id,
        "late-pending-provider",
        now_unix_secs + 1,
        false,
        UsageBodyCaptureState::Inline,
        None,
    );
    late_pending.candidate_id = Some("late-pending-candidate".to_string());
    late_pending.request_metadata = Some(json!({"late_pending": true}));
    let mut late_streaming_pending = fast_clear_usage_record(
        &streaming_request_id,
        "late-streaming-pending-provider",
        now_unix_secs + 1,
        false,
        UsageBodyCaptureState::Inline,
        None,
    );
    late_streaming_pending.status_code = None;
    late_streaming_pending.first_byte_time_ms = None;

    repository
        .upsert_pending_many(vec![rich, simple, late_pending, late_streaming_pending])
        .await
        .expect("pending usage batch should persist");

    let base_rows = sqlx::query(
        "SELECT request_id, status, billing_status, provider_name, status_code, first_byte_time_ms, request_metadata FROM \"usage\" WHERE request_id = ANY($1)",
    )
    .bind(vec![
        rich_request_id.clone(),
        simple_request_id.clone(),
        terminal_request_id.clone(),
        streaming_request_id.clone(),
    ])
    .fetch_all(repository.pool())
    .await
    .expect("pending batch base rows should be readable");
    assert_eq!(base_rows.len(), 4);
    let rich_base = base_rows
        .iter()
        .find(|row| row.try_get::<String, _>("request_id").unwrap() == rich_request_id)
        .expect("rich base row should exist");
    assert_eq!(rich_base.try_get::<String, _>("status").unwrap(), "pending");
    assert_eq!(
        rich_base.try_get::<String, _>("billing_status").unwrap(),
        "pending"
    );
    assert_eq!(
        rich_base
            .try_get::<serde_json::Value, _>("request_metadata")
            .unwrap()
            .get("trace_id"),
        Some(&json!("rich-trace"))
    );
    let terminal_base = base_rows
        .iter()
        .find(|row| row.try_get::<String, _>("request_id").unwrap() == terminal_request_id)
        .expect("terminal base row should exist");
    assert_eq!(
        terminal_base.try_get::<String, _>("status").unwrap(),
        "completed"
    );
    assert_eq!(
        terminal_base.try_get::<String, _>("provider_name").unwrap(),
        provider_name,
        "late pending must not replace terminal provider state"
    );
    let streaming_base = base_rows
        .iter()
        .find(|row| row.try_get::<String, _>("request_id").unwrap() == streaming_request_id)
        .expect("streaming base row should exist");
    assert_eq!(
        streaming_base.try_get::<String, _>("status").unwrap(),
        "streaming"
    );
    assert_eq!(
        streaming_base
            .try_get::<Option<i32>, _>("status_code")
            .unwrap(),
        Some(200),
        "late pending must not clear the streaming response status"
    );
    assert_eq!(
        streaming_base
            .try_get::<Option<i32>, _>("first_byte_time_ms")
            .unwrap(),
        Some(12),
        "late pending must not clear the first-byte observation"
    );

    let http_count = sqlx::query_scalar::<_, i64>(
        "SELECT COUNT(*)::BIGINT FROM usage_http_audits WHERE request_id = $1",
    )
    .bind(&rich_request_id)
    .fetch_one(repository.pool())
    .await
    .expect("HTTP audit count should be readable");
    assert_eq!(http_count, 1);
    let blob_count = sqlx::query_scalar::<_, i64>(
        "SELECT COUNT(*)::BIGINT FROM usage_body_blobs WHERE request_id = $1",
    )
    .bind(&rich_request_id)
    .fetch_one(repository.pool())
    .await
    .expect("body blob count should be readable");
    assert_eq!(blob_count, 4);
    let captured = repository
        .find_by_request_id_shallow(&rich_request_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        captured.request_headers,
        Some(json!({"x-request": "request-value"}))
    );
    assert_eq!(
        repository
            .resolve_body_ref(captured.body_ref(UsageBodyField::RequestBody).unwrap())
            .await
            .unwrap(),
        Some(json!({"messages": [{"role": "user", "content": "hello"}]}))
    );

    let routing = sqlx::query(
        "SELECT candidate_id, candidate_index, selected_provider_api_key_id FROM usage_routing_snapshots WHERE request_id = $1",
    )
    .bind(&rich_request_id)
    .fetch_one(repository.pool())
    .await
    .expect("rich routing snapshot should exist");
    assert_eq!(
        routing
            .try_get::<Option<String>, _>("candidate_id")
            .unwrap()
            .as_deref(),
        Some("rich-candidate")
    );
    assert_eq!(
        routing
            .try_get::<Option<i32>, _>("candidate_index")
            .unwrap(),
        Some(7)
    );
    assert_eq!(
        routing
            .try_get::<Option<String>, _>("selected_provider_api_key_id")
            .unwrap()
            .as_deref(),
        Some(provider_key_id.as_str())
    );

    let settlement = sqlx::query(
        "SELECT billing_status, CAST(rate_multiplier AS DOUBLE PRECISION) AS rate_multiplier, settlement_snapshot FROM usage_settlement_snapshots WHERE request_id = $1",
    )
    .bind(&rich_request_id)
    .fetch_one(repository.pool())
    .await
    .expect("rich settlement snapshot should exist");
    assert_eq!(
        settlement.try_get::<String, _>("billing_status").unwrap(),
        "pending"
    );
    assert_eq!(
        settlement
            .try_get::<Option<f64>, _>("rate_multiplier")
            .unwrap(),
        Some(0.75)
    );
    assert!(settlement
        .try_get::<Option<serde_json::Value>, _>("settlement_snapshot")
        .unwrap()
        .is_some());

    let counter = sqlx::query(
        "SELECT request_count_delta, target_id, candidate_last_used_at_unix_secs, usage_created_at_unix_secs FROM usage_counter_deltas WHERE request_id = $1 AND kind = 'provider_api_key' AND processed_at IS NULL",
    )
    .bind(&rich_request_id)
    .fetch_one(repository.pool())
    .await
    .expect("pending provider counter delta should exist");
    assert_eq!(counter.try_get::<i64, _>("request_count_delta").unwrap(), 1);
    assert_eq!(
        counter.try_get::<String, _>("target_id").unwrap(),
        provider_key_id
    );
    assert_eq!(
        counter
            .try_get::<Option<i64>, _>("candidate_last_used_at_unix_secs")
            .unwrap(),
        counter
            .try_get::<Option<i64>, _>("usage_created_at_unix_secs")
            .unwrap()
    );

    let request_ids = vec![
        rich_request_id,
        simple_request_id,
        terminal_request_id,
        streaming_request_id,
    ];
    sqlx::query("DELETE FROM usage_counter_deltas WHERE request_id = ANY($1)")
        .bind(&request_ids)
        .execute(repository.pool())
        .await
        .expect("pending batch counter deltas should be removed");
    sqlx::query("DELETE FROM \"usage\" WHERE request_id = ANY($1)")
        .bind(&request_ids)
        .execute(repository.pool())
        .await
        .expect("pending batch usage rows should be removed");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "requires AETHER_TEST_DATABASE_URL and PostgreSQL migrations"]
async fn live_pending_batch_and_terminal_upserts_count_each_provider_request_once() {
    const REQUESTS: usize = 32;
    const MAX_CONNECTIONS: u32 = 16;

    let database_url = std::env::var("AETHER_TEST_DATABASE_URL")
        .expect("AETHER_TEST_DATABASE_URL must point at the test database");
    let factory = PostgresPoolFactory::new(PostgresPoolConfig {
        database_url,
        min_connections: 1,
        max_connections: MAX_CONNECTIONS,
        acquire_timeout_ms: 10_000,
        idle_timeout_ms: 30_000,
        max_lifetime_ms: 60_000,
        statement_cache_capacity: 64,
        require_ssl: false,
    })
    .expect("factory should build");
    let repository =
        SqlxUsageReadRepository::new(factory.connect_lazy().expect("lazy pool should build"));
    crate::run_migrations(repository.pool())
        .await
        .expect("test database migrations should succeed");

    let suffix = uuid::Uuid::new_v4().simple().to_string();
    let provider_name = format!("pending-terminal-race-provider-{suffix}");
    let provider_key_id = uuid::Uuid::new_v4().to_string();
    let now_unix_secs = Utc::now().timestamp().max(0) as u64;
    let request_ids = (0..REQUESTS)
        .map(|index| format!("req-pending-terminal-race-{index}-{suffix}"))
        .collect::<Vec<_>>();
    let pending_rows = request_ids
        .iter()
        .map(|request_id| {
            let mut row = fast_clear_usage_record(
                request_id,
                &provider_name,
                now_unix_secs,
                false,
                UsageBodyCaptureState::Inline,
                None,
            );
            row.provider_api_key_id = Some(provider_key_id.clone());
            row
        })
        .collect::<Vec<_>>();
    let terminal_rows = request_ids
        .iter()
        .map(|request_id| {
            let mut row = fast_clear_usage_record(
                request_id,
                &provider_name,
                now_unix_secs + 1,
                true,
                UsageBodyCaptureState::None,
                None,
            );
            row.provider_api_key_id = Some(provider_key_id.clone());
            row
        })
        .collect::<Vec<_>>();

    let start = Arc::new(tokio::sync::Barrier::new(3));
    let pending_repository = repository.clone();
    let pending_start = Arc::clone(&start);
    let pending = tokio::spawn(async move {
        pending_start.wait().await;
        pending_repository.upsert_pending_many(pending_rows).await
    });
    let terminal_repository = repository.clone();
    let terminal_start = Arc::clone(&start);
    let terminal = tokio::spawn(async move {
        terminal_start.wait().await;
        let mut writes = tokio::task::JoinSet::new();
        // Race all 32 rows against the pending batch within the database
        // concurrency budget. Leave one slot for the batch. Starting 33
        // preparations at once can trip the separate admission limit before
        // the transactions reach the request locks this test exercises.
        let slots = Arc::new(tokio::sync::Semaphore::new((MAX_CONNECTIONS - 1) as usize));
        for row in terminal_rows {
            let repository = terminal_repository.clone();
            let slots = Arc::clone(&slots);
            writes.spawn(async move {
                let _slot = slots
                    .acquire()
                    .await
                    .expect("terminal write slots stay open");
                repository.upsert(row).await
            });
        }
        while let Some(result) = writes.join_next().await {
            result.expect("terminal upsert task should not panic")?;
        }
        Ok::<(), aether_data_contracts::DataLayerError>(())
    });
    start.wait().await;
    tokio::time::timeout(std::time::Duration::from_secs(20), async {
        pending
            .await
            .expect("pending batch task should not panic")
            .expect("pending batch should commit");
        terminal
            .await
            .expect("terminal tasks should not panic")
            .expect("terminal upserts should commit");
    })
    .await
    .expect("stable request locks must avoid deadlock");

    let rows = sqlx::query(
        r#"SELECT request_id, COALESCE(SUM(request_count_delta), 0)::BIGINT AS request_count
           FROM usage_counter_deltas
           WHERE request_id = ANY($1) AND kind = 'provider_api_key' AND target_id = $2
           GROUP BY request_id"#,
    )
    .bind(&request_ids)
    .bind(&provider_key_id)
    .fetch_all(repository.pool())
    .await
    .expect("provider request contributions should be readable");
    assert_eq!(rows.len(), REQUESTS);
    for row in rows {
        assert_eq!(row.try_get::<i64, _>("request_count").unwrap(), 1);
    }

    sqlx::query("DELETE FROM usage_counter_deltas WHERE request_id = ANY($1)")
        .bind(&request_ids)
        .execute(repository.pool())
        .await
        .expect("race counter deltas should be removed");
    sqlx::query("DELETE FROM \"usage\" WHERE request_id = ANY($1)")
        .bind(&request_ids)
        .execute(repository.pool())
        .await
        .expect("race usage rows should be removed");
}
