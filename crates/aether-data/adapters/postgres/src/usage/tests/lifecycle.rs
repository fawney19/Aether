use super::*;

#[tokio::test]
async fn pending_batch_is_opt_in_and_rejects_non_pending_before_connecting() {
    let repository = lazy_usage_repository();
    assert!(UsageWriteRepository::supports_pending_usage_batch(
        &repository
    ));

    let mut streaming = fast_clear_usage_record(
        "req-invalid-pending-batch",
        "provider-invalid-pending-batch",
        1_700_000_000,
        false,
        UsageBodyCaptureState::Inline,
        None,
    );
    streaming.status = "streaming".to_string();
    let err = repository
        .upsert_pending_many(vec![streaming])
        .await
        .expect_err("non-pending lifecycle rows must be rejected before database access");
    assert!(err
        .to_string()
        .contains("pending usage batch requires pending status"));
}

#[tokio::test]
#[ignore = "requires AETHER_TEST_DATABASE_URL and PostgreSQL migrations"]
async fn live_full_http_capture_round_trips_for_direct_and_batch_writes() {
    let factory = PostgresPoolFactory::new(PostgresPoolConfig {
        database_url: std::env::var("AETHER_TEST_DATABASE_URL").unwrap(),
        min_connections: 1,
        max_connections: 2,
        acquire_timeout_ms: 10_000,
        idle_timeout_ms: 30_000,
        max_lifetime_ms: 60_000,
        statement_cache_capacity: 64,
        require_ssl: false,
    })
    .unwrap();
    let repository = SqlxUsageReadRepository::new(factory.connect_lazy().unwrap());
    crate::run_migrations(repository.pool()).await.unwrap();

    for write_mode in 0..3 {
        use aether_data_contracts::repository::usage::{
            usage_json_heap_estimate, UsageCaptureMemoryBudget,
        };
        let batch = write_mode != 0;
        let budget = Arc::new(UsageCaptureMemoryBudget::new(4 * 1024 * 1024));
        let retain_capture = |usage: &mut UpsertUsageRecord| {
            let bytes = [
                usage.request_body.as_ref(),
                usage.provider_request_body.as_ref(),
                usage.response_body.as_ref(),
                usage.client_response_body.as_ref(),
            ]
            .into_iter()
            .flatten()
            .map(|body| std::mem::size_of::<serde_json::Value>() + usage_json_heap_estimate(body))
            .sum();
            assert!(usage.capture_retention.reserve(Arc::clone(&budget), bytes));
            bytes
        };
        let request_id = format!("req-full-capture-{}", uuid::Uuid::new_v4().simple());
        let now_unix_secs = Utc::now().timestamp() as u64;
        let mut pending = fast_clear_usage_record(
            &request_id,
            "full-capture-test",
            now_unix_secs,
            false,
            UsageBodyCaptureState::Inline,
            None,
        );
        pending.request_headers =
            Some(json!({"content-type": "application/json", "authorization": "Bearer private"}));
        pending.request_body =
            Some(json!({"messages": [{"role": "user", "content": "original request"}]}));
        pending.request_body_state = Some(UsageBodyCaptureState::Inline);
        pending.provider_request_body = Some(json!({"input": "provider request"}));
        pending.response_body = Some(json!("pending response"));
        pending.response_body_state = Some(UsageBodyCaptureState::Inline);
        pending.client_response_body = Some(json!("pending client response"));
        pending.client_response_body_state = Some(UsageBodyCaptureState::Inline);
        let pending_bytes = retain_capture(&mut pending);
        if batch {
            let records = if write_mode == 2 {
                vec![pending.clone(), pending.clone()]
            } else {
                vec![pending.clone()]
            };
            repository.upsert_pending_many(records).await.unwrap();
        } else {
            repository.upsert(pending.clone()).await.unwrap();
        }
        assert_eq!(budget.retained_bytes(), pending_bytes);
        for (field, expected) in [
            (UsageBodyField::RequestBody, pending.request_body.as_ref()),
            (
                UsageBodyField::ProviderRequestBody,
                pending.provider_request_body.as_ref(),
            ),
            (UsageBodyField::ResponseBody, pending.response_body.as_ref()),
            (
                UsageBodyField::ClientResponseBody,
                pending.client_response_body.as_ref(),
            ),
        ] {
            assert_eq!(
                repository
                    .resolve_body_ref(&usage_body_ref(&request_id, field))
                    .await
                    .unwrap()
                    .as_ref(),
                expected,
                "batch={batch}, field={field:?}"
            );
        }

        let mut terminal = fast_clear_usage_record(
            &request_id,
            "full-capture-test",
            now_unix_secs,
            true,
            UsageBodyCaptureState::None,
            None,
        );
        terminal.provider_request_body_state = None;
        terminal.response_headers =
            Some(json!({"content-type": "text/event-stream", "set-cookie": "private"}));
        terminal.response_body = Some(json!(format!(
            "data: {}\n\ndata: [DONE]\n\n",
            "streamed text".repeat(8192)
        )));
        terminal.response_body_state = Some(UsageBodyCaptureState::Inline);
        terminal.client_response_body = Some(json!({"output": "final response"}));
        terminal.client_response_body_state = Some(UsageBodyCaptureState::Inline);
        let terminal_bytes = retain_capture(&mut terminal);
        repository.upsert(terminal.clone()).await.unwrap();
        assert_eq!(budget.retained_bytes(), pending_bytes + terminal_bytes);
        assert_eq!(budget.downgraded_total(), 0);

        let stored = repository
            .find_by_request_id_shallow(&request_id)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(
            stored.request_headers,
            Some(json!({"content-type": "application/json", "authorization": "Bearer private"}))
        );
        assert_eq!(
            stored.response_headers,
            Some(json!({"content-type": "text/event-stream", "set-cookie": "private"}))
        );
        for (field, expected) in [
            (UsageBodyField::RequestBody, pending.request_body.as_ref()),
            (
                UsageBodyField::ProviderRequestBody,
                pending.provider_request_body.as_ref(),
            ),
            (
                UsageBodyField::ResponseBody,
                terminal.response_body.as_ref(),
            ),
            (
                UsageBodyField::ClientResponseBody,
                terminal.client_response_body.as_ref(),
            ),
        ] {
            assert_eq!(
                stored.body_state(field),
                Some(UsageBodyCaptureState::Reference)
            );
            assert_eq!(
                stored.body_ref(field),
                Some(usage_body_ref(&request_id, field).as_str())
            );
            assert_eq!(
                repository
                    .resolve_body_ref(stored.body_ref(field).unwrap())
                    .await
                    .unwrap()
                    .as_ref(),
                expected,
                "batch={batch}, field={field:?}"
            );
        }
        let legacy_content_present: bool = sqlx::query_scalar("SELECT request_body IS NOT NULL OR request_headers IS NOT NULL OR response_body IS NOT NULL FROM usage WHERE request_id = $1")
            .bind(&request_id).fetch_one(repository.pool()).await.unwrap();
        assert!(!legacy_content_present);
        sqlx::query("DELETE FROM usage WHERE request_id = $1")
            .bind(&request_id)
            .execute(repository.pool())
            .await
            .unwrap();
        drop(pending);
        drop(terminal);
        assert_eq!(budget.retained_bytes(), 0);
    }
}

#[tokio::test]
#[ignore = "requires AETHER_TEST_DATABASE_URL and PostgreSQL migrations"]
async fn live_stale_terminal_event_is_a_full_transaction_noop() {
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
    let request_id = format!("req-stale-terminal-{suffix}");
    let provider_name = format!("stale-provider-{suffix}");
    let now_unix_secs = Utc::now().timestamp().max(2) as u64;
    let mut newer = fast_clear_usage_record(
        &request_id,
        &provider_name,
        now_unix_secs,
        true,
        UsageBodyCaptureState::None,
        None,
    );
    newer.candidate_id = Some("candidate-new".to_string());
    newer.route_kind = Some("route-new".to_string());
    newer.total_cost_usd = Some(0.5);
    newer.actual_total_cost_usd = Some(0.4);
    repository
        .upsert(newer)
        .await
        .expect("newer terminal usage should upsert");

    let counter_rows_before: i64 = sqlx::query_scalar(
        "SELECT COUNT(*)::BIGINT FROM usage_counter_deltas WHERE request_id = $1",
    )
    .bind(&request_id)
    .fetch_one(repository.pool())
    .await
    .expect("counter rows should count");
    let routing_before = sqlx::query(
        "SELECT candidate_id, route_kind FROM usage_routing_snapshots WHERE request_id = $1",
    )
    .bind(&request_id)
    .fetch_one(repository.pool())
    .await
    .expect("routing snapshot should load");
    let routing_before = (
        routing_before
            .try_get::<Option<String>, _>("candidate_id")
            .unwrap(),
        routing_before
            .try_get::<Option<String>, _>("route_kind")
            .unwrap(),
    );
    let settlement_before = sqlx::query(
        "SELECT billing_status, billing_total_cost_usd::DOUBLE PRECISION AS billing_total_cost_usd FROM usage_settlement_snapshots WHERE request_id = $1",
    )
    .bind(&request_id)
    .fetch_one(repository.pool())
    .await
    .expect("settlement snapshot should load");
    let settlement_before = (
        settlement_before
            .try_get::<String, _>("billing_status")
            .unwrap(),
        settlement_before
            .try_get::<Option<f64>, _>("billing_total_cost_usd")
            .unwrap(),
    );

    let mut stale = fast_clear_usage_record(
        &request_id,
        &provider_name,
        now_unix_secs - 2,
        true,
        UsageBodyCaptureState::None,
        None,
    );
    stale.status = "failed".to_string();
    stale.billing_status = "void".to_string();
    stale.status_code = Some(503);
    stale.total_cost_usd = Some(99.0);
    stale.actual_total_cost_usd = Some(98.0);
    stale.candidate_id = Some("candidate-stale".to_string());
    stale.route_kind = Some("route-stale".to_string());
    let stored = repository
        .upsert(stale)
        .await
        .expect("stale terminal usage should be ignored");

    assert_eq!(stored.status, "completed");
    assert_eq!(stored.billing_status, "pending");
    assert_eq!(stored.status_code, Some(200));
    assert_eq!(stored.total_cost_usd, 0.5);
    assert_eq!(stored.routing_candidate_id(), Some("candidate-new"));
    assert_eq!(stored.routing_route_kind(), Some("route-new"));

    let counter_rows_after: i64 = sqlx::query_scalar(
        "SELECT COUNT(*)::BIGINT FROM usage_counter_deltas WHERE request_id = $1",
    )
    .bind(&request_id)
    .fetch_one(repository.pool())
    .await
    .expect("counter rows should count");
    let routing_after = sqlx::query(
        "SELECT candidate_id, route_kind FROM usage_routing_snapshots WHERE request_id = $1",
    )
    .bind(&request_id)
    .fetch_one(repository.pool())
    .await
    .expect("routing snapshot should load");
    let routing_after = (
        routing_after
            .try_get::<Option<String>, _>("candidate_id")
            .unwrap(),
        routing_after
            .try_get::<Option<String>, _>("route_kind")
            .unwrap(),
    );
    let settlement_after = sqlx::query(
        "SELECT billing_status, billing_total_cost_usd::DOUBLE PRECISION AS billing_total_cost_usd FROM usage_settlement_snapshots WHERE request_id = $1",
    )
    .bind(&request_id)
    .fetch_one(repository.pool())
    .await
    .expect("settlement snapshot should load");
    let settlement_after = (
        settlement_after
            .try_get::<String, _>("billing_status")
            .unwrap(),
        settlement_after
            .try_get::<Option<f64>, _>("billing_total_cost_usd")
            .unwrap(),
    );
    assert_eq!(counter_rows_after, counter_rows_before);
    assert_eq!(routing_after, routing_before);
    assert_eq!(settlement_after, settlement_before);
}

#[tokio::test]
#[ignore = "requires AETHER_TEST_DATABASE_URL and PostgreSQL migrations"]
async fn live_terminal_none_capture_clears_fast_from_detail_and_lightweight_lists() {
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
    let request_id = format!("req-fast-clear-{suffix}");
    let provider_name = format!("fast-clear-{suffix}");
    let now_unix_secs = Utc::now().timestamp().max(0) as u64;

    let mut pending_record = fast_clear_usage_record(
        &request_id,
        &provider_name,
        now_unix_secs,
        false,
        UsageBodyCaptureState::Inline,
        Some("priority"),
    );
    pending_record.candidate_id = Some("candidate-a".to_string());
    pending_record.candidate_index = Some(1);
    pending_record.key_name = Some("key-a".to_string());
    pending_record.planner_kind = Some("planner-a".to_string());
    pending_record.route_family = Some("route-family-a".to_string());
    pending_record.route_kind = Some("route-kind-a".to_string());
    pending_record.execution_path = Some("path-a".to_string());
    pending_record.local_execution_runtime_miss_reason = Some("miss-a".to_string());
    pending_record.request_metadata = Some(json!({
        "trace_id": "trace-a",
        "provider_service_tier": "priority",
        "provider_actual_service_tier": "priority",
        "billing_snapshot": {
            "schema_version": "2.0",
            "status": "complete",
            "resolved_variables": {
                "input_price_per_1m": 30.0,
                "output_price_per_1m": 150.0
            }
        },
        "settlement_snapshot": {
            "schema_version": "2.0",
            "pricing_snapshot": {
                "pricing_source": "processing_tier",
                "service_tier": "priority"
            },
            "billing_plan_snapshot": {
                "rule_id": "fast-rule",
                "rule_version": "1"
            }
        },
        "billing_dimensions": {"service_tier": "priority"},
        "rate_multiplier": 2.0,
        "input_price_per_1m": 30.0,
        "output_price_per_1m": 150.0
    }));
    let pending = repository
        .upsert(pending_record)
        .await
        .expect("pending usage should persist");
    assert_eq!(pending.provider_service_tier().as_deref(), Some("priority"));

    let mut terminal_record = fast_clear_usage_record(
        &request_id,
        &provider_name,
        now_unix_secs,
        true,
        UsageBodyCaptureState::None,
        None,
    );
    terminal_record.provider_id = Some("final-provider-id".to_string());
    terminal_record.provider_endpoint_id = Some("final-endpoint-id".to_string());
    terminal_record.provider_api_key_id = Some("final-key-id".to_string());
    terminal_record.target_model = None;
    let terminal = repository
        .upsert(terminal_record)
        .await
        .expect("terminal usage should persist");
    assert_eq!(terminal.provider_service_tier(), None);

    let stored = repository
        .find_by_request_id(&request_id)
        .await
        .expect("detail lookup should succeed")
        .expect("usage should exist");
    assert_eq!(
        stored.provider_request_body_state,
        Some(UsageBodyCaptureState::None)
    );
    assert_eq!(stored.provider_service_tier(), None);
    assert_eq!(stored.provider_actual_service_tier(), None);
    let stored_metadata = stored
        .request_metadata
        .as_ref()
        .and_then(serde_json::Value::as_object)
        .expect("terminal audit metadata should remain");
    assert_eq!(
        stored_metadata
            .get("trace_id")
            .and_then(serde_json::Value::as_str),
        Some("trace-a")
    );
    for stale_key in [
        "provider_actual_service_tier",
        "billing_snapshot",
        "settlement_snapshot",
        "billing_dimensions",
        "rate_multiplier",
        "input_price_per_1m",
        "output_price_per_1m",
        "candidate_id",
    ] {
        assert!(
            stored_metadata.get(stale_key).is_none(),
            "terminal metadata retained stale key {stale_key}"
        );
    }
    assert_eq!(stored.settlement_rate_multiplier(), None);
    assert_eq!(stored.settlement_input_price_per_1m(), None);
    assert_eq!(stored.settlement_output_price_per_1m(), None);

    let settlement_row = sqlx::query(
        "SELECT settlement_snapshot, billing_dimensions, CAST(rate_multiplier AS DOUBLE PRECISION) AS rate_multiplier, CAST(input_price_per_1m AS DOUBLE PRECISION) AS input_price_per_1m, CAST(output_price_per_1m AS DOUBLE PRECISION) AS output_price_per_1m FROM usage_settlement_snapshots WHERE request_id = $1",
    )
    .bind(&request_id)
    .fetch_one(repository.pool())
    .await
    .expect("settlement snapshot row should be readable");
    assert!(settlement_row
        .try_get::<Option<serde_json::Value>, _>("settlement_snapshot")
        .expect("settlement snapshot should decode")
        .is_none());
    assert!(settlement_row
        .try_get::<Option<serde_json::Value>, _>("billing_dimensions")
        .expect("billing dimensions should decode")
        .is_none());
    assert!(settlement_row
        .try_get::<Option<f64>, _>("rate_multiplier")
        .expect("rate multiplier should decode")
        .is_none());
    assert!(settlement_row
        .try_get::<Option<f64>, _>("input_price_per_1m")
        .expect("input price should decode")
        .is_none());
    assert!(settlement_row
        .try_get::<Option<f64>, _>("output_price_per_1m")
        .expect("output price should decode")
        .is_none());

    let physical_metadata = sqlx::query_scalar::<_, Option<serde_json::Value>>(
        "SELECT request_metadata FROM \"usage\" WHERE request_id = $1",
    )
    .bind(&request_id)
    .fetch_one(repository.pool())
    .await
    .expect("physical metadata should be readable")
    .expect("clear tombstone should be stored");
    assert!(physical_metadata.get("provider_service_tier").is_none());

    let physical_body = sqlx::query(
        "SELECT provider_request_body, provider_request_body_compressed FROM \"usage\" WHERE request_id = $1",
    )
    .bind(&request_id)
    .fetch_one(repository.pool())
    .await
    .expect("physical body columns should be readable");
    assert!(physical_body
        .try_get::<Option<serde_json::Value>, _>("provider_request_body")
        .expect("provider body column should decode")
        .is_none());
    assert!(physical_body
        .try_get::<Option<Vec<u8>>, _>("provider_request_body_compressed")
        .expect("compressed provider body column should decode")
        .is_none());

    let physical_http = sqlx::query(
        "SELECT provider_request_body_ref, provider_request_body_state FROM usage_http_audits WHERE request_id = $1",
    )
    .bind(&request_id)
    .fetch_one(repository.pool())
    .await
    .expect("HTTP audit row should be readable");
    assert!(physical_http
        .try_get::<Option<String>, _>("provider_request_body_ref")
        .expect("provider body ref should decode")
        .is_none());
    assert_eq!(
        physical_http
            .try_get::<Option<String>, _>("provider_request_body_state")
            .expect("provider body state should decode")
            .as_deref(),
        Some("none")
    );
    let physical_blob_count = sqlx::query_scalar::<_, i64>(
        "SELECT COUNT(*) FROM usage_body_blobs WHERE request_id = $1 AND body_field = 'provider_request_body'",
    )
    .bind(&request_id)
    .fetch_one(repository.pool())
    .await
    .expect("provider body blob count should be readable");
    assert_eq!(physical_blob_count, 0);

    // A late pending candidate must not resurrect the terminal capture, metadata, or detached
    // blob after the final state has been written.
    let mut late_record = fast_clear_usage_record(
        &request_id,
        "late-provider",
        now_unix_secs + 2,
        false,
        UsageBodyCaptureState::Inline,
        Some("priority"),
    );
    late_record.model = "late-model".to_string();
    late_record.target_model = Some("late-target".to_string());
    late_record.provider_id = Some("late-provider-id".to_string());
    late_record.provider_endpoint_id = Some("late-endpoint-id".to_string());
    late_record.provider_api_key_id = Some("late-key-id".to_string());
    late_record.endpoint_api_format = Some("late:format".to_string());
    late_record.candidate_id = Some("late-candidate".to_string());
    let late = repository
        .upsert(late_record)
        .await
        .expect("late pending usage should be accepted without regressing capture");
    assert_eq!(late.provider_service_tier(), None);
    assert_eq!(late.provider_name, provider_name);
    assert_eq!(late.model, "gpt-5");
    assert_eq!(late.target_model, None);
    assert_eq!(late.provider_id.as_deref(), Some("final-provider-id"));
    assert_eq!(
        late.provider_endpoint_id.as_deref(),
        Some("final-endpoint-id")
    );
    assert_eq!(late.provider_api_key_id.as_deref(), Some("final-key-id"));
    assert_eq!(late.endpoint_api_format.as_deref(), Some("openai:chat"));
    assert_eq!(late.candidate_id, None);
    let late_blob_count = sqlx::query_scalar::<_, i64>(
        "SELECT COUNT(*) FROM usage_body_blobs WHERE request_id = $1 AND body_field = 'provider_request_body'",
    )
    .bind(&request_id)
    .fetch_one(repository.pool())
    .await
    .expect("late provider body blob count should be readable");
    assert_eq!(late_blob_count, 0);

    let list_item = repository
        .list_usage_audits(&UsageAuditListQuery {
            provider_name: Some(provider_name.clone()),
            limit: Some(10),
            newest_first: true,
            ..UsageAuditListQuery::default()
        })
        .await
        .expect("usage list should succeed")
        .into_iter()
        .find(|item| item.request_id == request_id)
        .expect("usage list should contain the test row");
    assert_eq!(list_item.provider_request_body_state, None);
    assert_eq!(list_item.provider_service_tier(), None);
    assert_eq!(list_item.target_model, None);
    assert_eq!(list_item.candidate_id, None);
    assert_eq!(list_item.candidate_index, None);
    assert_eq!(list_item.key_name, None);
    assert_eq!(list_item.planner_kind, None);
    assert_eq!(list_item.route_family, None);
    assert_eq!(list_item.route_kind, None);
    assert_eq!(list_item.execution_path, None);
    assert_eq!(list_item.local_execution_runtime_miss_reason, None);

    let recent_item = repository
        .list_recent_usage_audits(None, 20)
        .await
        .expect("recent usage list should succeed")
        .into_iter()
        .find(|item| item.request_id == request_id)
        .expect("recent usage list should contain the test row");
    assert_eq!(recent_item.provider_request_body_state, None);
    assert_eq!(recent_item.provider_service_tier(), None);

    sqlx::query("DELETE FROM \"usage\" WHERE request_id = $1")
        .bind(&request_id)
        .execute(repository.pool())
        .await
        .expect("test usage should be removed");

    for (index, state, incoming_tier, expected_tier) in [
        ("disabled", UsageBodyCaptureState::Disabled, None, None),
        ("truncated", UsageBodyCaptureState::Truncated, None, None),
        (
            "unavailable",
            UsageBodyCaptureState::Unavailable,
            None,
            None,
        ),
        (
            "none-stale-metadata",
            UsageBodyCaptureState::None,
            Some("priority"),
            None,
        ),
        (
            "disabled-preserved",
            UsageBodyCaptureState::Disabled,
            Some("priority"),
            Some("priority"),
        ),
        (
            "truncated-preserved",
            UsageBodyCaptureState::Truncated,
            Some("priority"),
            Some("priority"),
        ),
    ] {
        let request_id = format!("req-fast-clear-{suffix}-{index}");
        let provider_name = format!("fast-clear-{suffix}-{index}");
        repository
            .upsert(fast_clear_usage_record(
                &request_id,
                &provider_name,
                now_unix_secs,
                false,
                UsageBodyCaptureState::Inline,
                Some("priority"),
            ))
            .await
            .expect("typed-state pending usage should persist");
        let terminal = repository
            .upsert(fast_clear_usage_record(
                &request_id,
                &provider_name,
                now_unix_secs + 1,
                true,
                state,
                incoming_tier,
            ))
            .await
            .expect("typed-state terminal usage should persist");
        assert_eq!(
            terminal.provider_service_tier().as_deref(),
            expected_tier,
            "state={state:?} should use only same-source metadata"
        );
        let list_item = repository
            .list_usage_audits(&UsageAuditListQuery {
                provider_name: Some(provider_name.clone()),
                limit: Some(10),
                newest_first: true,
                ..UsageAuditListQuery::default()
            })
            .await
            .expect("typed-state list should succeed")
            .into_iter()
            .find(|item| item.request_id == request_id)
            .expect("typed-state row should be listed");
        assert_eq!(list_item.provider_service_tier().as_deref(), expected_tier);
        sqlx::query("DELETE FROM \"usage\" WHERE request_id = $1")
            .bind(&request_id)
            .execute(repository.pool())
            .await
            .expect("typed-state test usage should be removed");
    }
}
