use super::*;

#[tokio::test]
async fn repository_constructs_from_lazy_pool() {
    let factory = PostgresPoolFactory::new(PostgresPoolConfig {
        database_url: "postgres://localhost/aether".to_string(),
        min_connections: 1,
        max_connections: 4,
        acquire_timeout_ms: 1_000,
        idle_timeout_ms: 5_000,
        max_lifetime_ms: 30_000,
        statement_cache_capacity: 64,
        require_ssl: false,
    })
    .expect("factory should build");

    let pool = factory.connect_lazy().expect("pool should build");
    let repository = SqlxUsageReadRepository::new(pool);
    let _ = repository.pool();
    let _ = repository.transaction_runner();
}

#[test]
fn api_key_leaderboard_user_filter_keeps_aggregates_with_historical_identity_evidence() {
    let source = include_str!("../read/leaderboard.rs");
    let aggregate_path = source
        .split("async fn summarize_usage_leaderboard_from_daily_aggregates")
        .nth(1)
        .and_then(|tail| {
            tail.split("pub async fn summarize_usage_leaderboard")
                .next()
        })
        .expect("daily aggregate leaderboard path should be present");

    assert!(aggregate_path.contains("api_keys.user_id = "));
    assert!(aggregate_path.contains("api_keys.id IS NULL"));
    assert!(aggregate_path.contains("stats_daily_api_key.api_key_id IN ("));
    assert!(aggregate_path.contains("FROM usage AS identity_usage"));
    assert!(aggregate_path.contains("identity_usage.user_id = "));
    assert!(aggregate_path.contains("GROUP BY identity_usage.api_key_id"));
}

#[tokio::test]
async fn validates_upsert_before_hitting_database() {
    let factory = PostgresPoolFactory::new(PostgresPoolConfig {
        database_url: "postgres://localhost/aether".to_string(),
        min_connections: 1,
        max_connections: 4,
        acquire_timeout_ms: 1_000,
        idle_timeout_ms: 5_000,
        max_lifetime_ms: 30_000,
        statement_cache_capacity: 64,
        require_ssl: false,
    })
    .expect("factory should build");

    let pool = factory.connect_lazy().expect("pool should build");
    let repository = SqlxUsageReadRepository::new(pool);
    let result = repository
        .upsert(UpsertUsageRecord {
            capture_retention: Default::default(),
            request_id: "".to_string(),
            user_id: None,
            api_key_id: None,
            username: None,
            api_key_name: None,
            provider_name: "openai".to_string(),
            model: "gpt-5".to_string(),
            target_model: None,
            provider_id: None,
            provider_endpoint_id: None,
            provider_api_key_id: None,
            request_type: Some("chat".to_string()),
            api_format: Some("openai:chat".to_string()),
            api_family: Some("openai".to_string()),
            endpoint_kind: Some("chat".to_string()),
            endpoint_api_format: Some("openai:chat".to_string()),
            provider_api_family: Some("openai".to_string()),
            provider_endpoint_kind: Some("chat".to_string()),
            has_format_conversion: Some(false),
            is_stream: Some(false),
            input_tokens: Some(10),
            output_tokens: Some(20),
            total_tokens: Some(30),
            cache_creation_input_tokens: None,
            cache_creation_ephemeral_5m_input_tokens: None,
            cache_creation_ephemeral_1h_input_tokens: None,
            cache_read_input_tokens: None,
            cache_creation_cost_usd: None,
            cache_read_cost_usd: None,
            output_price_per_1m: None,
            total_cost_usd: None,
            actual_total_cost_usd: None,
            status_code: Some(200),
            error_message: None,
            error_category: None,
            response_time_ms: Some(100),
            first_byte_time_ms: None,
            status: "completed".to_string(),
            billing_status: "pending".to_string(),
            request_headers: None,
            request_body: None,
            request_body_ref: None,
            provider_request_headers: None,
            provider_request_body: None,
            provider_request_body_ref: None,
            response_headers: None,
            response_body: None,
            response_body_ref: None,
            client_response_headers: None,
            client_response_body: None,
            client_response_body_ref: None,
            request_body_state: None,
            provider_request_body_state: None,
            response_body_state: None,
            client_response_body_state: None,
            candidate_id: None,
            candidate_index: None,
            key_name: None,
            planner_kind: None,
            route_family: None,
            route_kind: None,
            execution_path: None,
            local_execution_runtime_miss_reason: None,
            request_metadata: None,
            finalized_at_unix_secs: None,
            created_at_unix_ms: Some(100),
            updated_at_unix_secs: 101,
        })
        .await;

    assert!(result.is_err());
}

#[test]
fn dashboard_daily_aggregate_split_keeps_partial_days_raw() {
    let start_utc = Utc
        .with_ymd_and_hms(2026, 4, 20, 13, 15, 0)
        .single()
        .unwrap();
    let end_utc = Utc
        .with_ymd_and_hms(2026, 4, 23, 4, 45, 0)
        .single()
        .unwrap();
    let cutoff_utc = Utc.with_ymd_and_hms(2026, 4, 23, 0, 0, 0).single().unwrap();

    let split = split_dashboard_daily_aggregate_range(start_utc, end_utc, cutoff_utc);

    assert_eq!(
        split,
        AggregateRangeSplit {
            raw_leading: Some((
                Utc.with_ymd_and_hms(2026, 4, 20, 13, 15, 0)
                    .single()
                    .unwrap(),
                Utc.with_ymd_and_hms(2026, 4, 21, 0, 0, 0).single().unwrap(),
            )),
            aggregate: Some((
                Utc.with_ymd_and_hms(2026, 4, 21, 0, 0, 0).single().unwrap(),
                Utc.with_ymd_and_hms(2026, 4, 23, 0, 0, 0).single().unwrap(),
            )),
            raw_trailing: Some((
                Utc.with_ymd_and_hms(2026, 4, 23, 0, 0, 0).single().unwrap(),
                Utc.with_ymd_and_hms(2026, 4, 23, 4, 45, 0)
                    .single()
                    .unwrap(),
            )),
        }
    );
}

#[test]
fn dashboard_hourly_aggregate_split_keeps_partial_hours_raw() {
    let start_utc = Utc
        .with_ymd_and_hms(2026, 4, 20, 10, 15, 0)
        .single()
        .unwrap();
    let end_utc = Utc
        .with_ymd_and_hms(2026, 4, 20, 15, 30, 0)
        .single()
        .unwrap();
    let cutoff_utc = Utc
        .with_ymd_and_hms(2026, 4, 20, 15, 0, 0)
        .single()
        .unwrap();

    let split = split_dashboard_hourly_aggregate_range(start_utc, end_utc, cutoff_utc);

    assert_eq!(
        split,
        AggregateRangeSplit {
            raw_leading: Some((
                Utc.with_ymd_and_hms(2026, 4, 20, 10, 15, 0)
                    .single()
                    .unwrap(),
                Utc.with_ymd_and_hms(2026, 4, 20, 11, 0, 0)
                    .single()
                    .unwrap(),
            )),
            aggregate: Some((
                Utc.with_ymd_and_hms(2026, 4, 20, 11, 0, 0)
                    .single()
                    .unwrap(),
                Utc.with_ymd_and_hms(2026, 4, 20, 15, 0, 0)
                    .single()
                    .unwrap(),
            )),
            raw_trailing: Some((
                Utc.with_ymd_and_hms(2026, 4, 20, 15, 0, 0)
                    .single()
                    .unwrap(),
                Utc.with_ymd_and_hms(2026, 4, 20, 15, 30, 0)
                    .single()
                    .unwrap(),
            )),
        }
    );
}

#[test]
fn usage_sql_does_not_require_updated_at_column() {
    assert!(!crate::usage::read::requests::FIND_BY_REQUEST_ID_SQL
        .contains("COALESCE(updated_at, created_at)"));
    assert!(!crate::usage::read::audits::LIST_USAGE_AUDITS_PREFIX
        .contains("COALESCE(updated_at, created_at)"));
    assert!(!crate::usage::write::upsert::UPSERT_SQL.contains("\n  updated_at\n"));
    assert!(!crate::usage::write::upsert::UPSERT_SQL.contains("updated_at = CASE"));
}

#[test]
fn usage_sql_preserves_nonzero_lifecycle_updated_revision() {
    for sql in [
        crate::usage::read::requests::FIND_BY_REQUEST_ID_SQL,
        crate::usage::read::requests::FIND_BY_ID_SQL,
        crate::usage::read::audits::LIST_USAGE_AUDITS_PREFIX,
        crate::usage::read::audits::LIST_RECENT_USAGE_AUDITS_PREFIX,
    ] {
        assert!(sql
            .contains("COALESCE(\n    NULLIF(\"usage\".updated_at_unix_secs, 0),\n    GREATEST("));
        assert!(
            !sql.contains("GREATEST(\n    COALESCE(NULLIF(\"usage\".updated_at_unix_secs, 0), 0),")
        );
    }
}

#[test]
fn usage_sql_summarizes_tokens_by_api_key_ids_in_database() {
    let sql = crate::usage::read::totals::SUMMARIZE_TOTAL_TOKENS_BY_API_KEY_IDS_SQL;
    assert!(sql.contains("GROUP BY api_key_id"));
    assert!(sql.contains("ANY($1::TEXT[])"));
    assert!(sql.contains("GREATEST(COALESCE(total_tokens, 0), 0)"));
    assert!(sql.contains(")::BIGINT AS total_tokens"));
    assert!(!sql.contains("COALESCE(input_tokens, 0) + COALESCE(output_tokens, 0)"));

    let source = include_str!("../read/totals.rs");
    let implementation = source
        .split("pub async fn summarize_total_tokens_by_api_key_ids")
        .nth(1)
        .and_then(|tail| {
            tail.split("pub async fn summarize_usage_totals_by_user_ids")
                .next()
        })
        .expect("API-key total-token summary implementation should be present");
    assert!(implementation.contains("SUM(GREATEST(COALESCE(total_tokens, 0), 0))"));
    assert!(implementation.contains(")::BIGINT AS total_tokens"));
    assert!(!implementation.contains("COALESCE(input_tokens, 0) + COALESCE(output_tokens, 0)"));
}

#[test]
fn usage_sql_summarizes_usage_by_provider_api_key_ids_in_database() {
    assert!(
        crate::usage::read::totals::SUMMARIZE_USAGE_BY_PROVIDER_API_KEY_IDS_SQL
            .contains("FROM provider_api_keys")
    );
    assert!(
        crate::usage::read::totals::SUMMARIZE_USAGE_BY_PROVIDER_API_KEY_IDS_SQL
            .contains("COALESCE(request_count, 0) > 0")
    );
    assert!(
        crate::usage::read::totals::SUMMARIZE_USAGE_BY_PROVIDER_API_KEY_IDS_SQL
            .contains("ANY($1::TEXT[])")
    );
}

#[test]
fn usage_sql_rebuilds_provider_key_window_usage_into_status_snapshot() {
    assert!(
        crate::usage::counters::queries::REBUILD_PROVIDER_API_KEY_CODEX_WINDOW_USAGE_STATS_SQL
            .contains("UPDATE provider_api_keys AS keys")
    );
    assert!(
        crate::usage::counters::queries::REBUILD_PROVIDER_API_KEY_CODEX_WINDOW_USAGE_STATS_SQL
            .contains("usage_billing_facts")
    );
    assert!(
        crate::usage::counters::queries::REBUILD_PROVIDER_API_KEY_CODEX_WINDOW_USAGE_STATS_SQL
            .contains("provider_type', ''))) = 'codex'")
    );
    assert!(
        crate::usage::counters::queries::REBUILD_PROVIDER_API_KEY_CODEX_WINDOW_USAGE_STATS_SQL
            .contains("'{quota,windows}'")
    );
    assert!(
        crate::usage::counters::queries::REBUILD_PROVIDER_API_KEY_CODEX_WINDOW_USAGE_STATS_SQL
            .contains("'{usage}'")
    );
    assert!(
        crate::usage::counters::queries::REBUILD_PROVIDER_API_KEY_CODEX_WINDOW_USAGE_STATS_SQL
            .contains("WHEN '5h' THEN 300")
    );
    assert!(
        crate::usage::counters::queries::REBUILD_PROVIDER_API_KEY_CODEX_WINDOW_USAGE_STATS_SQL
            .contains("WHEN 'weekly' THEN 10080")
    );
}

#[test]
fn usage_sql_serializes_request_id_upserts_before_reading_previous_usage() {
    assert!(
        crate::usage::write::locking::LOCK_USAGE_REQUEST_ID_SQL.contains("pg_advisory_xact_lock")
    );
    assert!(
        crate::usage::write::locking::LOCK_USAGE_REQUEST_ID_SQL.contains("hashtext($1)::BIGINT")
    );
    assert!(include_str!("../write/upsert.rs")
        .contains("lock_usage_request_id_in_tx(tx, &usage.request_id).await?;"));
}

#[test]
fn usage_sql_moves_shared_counter_updates_behind_outbox() {
    let source = concat!(
        include_str!("../write/upsert.rs"),
        "\n",
        include_str!("../counters/flush.rs"),
        "\n",
        include_str!("../counters/outbox.rs"),
        "\n",
        include_str!("../counters/aggregation.rs")
    );
    assert!(
        crate::usage::counters::queries::INSERT_USAGE_COUNTER_DELTA_SQL
            .contains("usage_counter_deltas")
    );
    assert!(
        crate::usage::counters::queries::CLAIM_USAGE_COUNTER_DELTAS_SQL
            .contains("FOR UPDATE SKIP LOCKED")
    );
    assert!(
        crate::usage::counters::queries::MARK_USAGE_COUNTER_DELTAS_PROCESSED_SQL
            .contains("processed_at = NOW()")
    );
    assert!(
        crate::usage::counters::queries::TRY_LOCK_USAGE_COUNTER_FLUSH_SQL
            .contains("pg_try_advisory_xact_lock")
    );
    assert!(source.contains("enqueue_api_key_usage_delta_in_tx("));
    assert!(source.contains("enqueue_provider_api_key_usage_delta_in_tx("));
    assert!(source.contains("enqueue_model_usage_delta_in_tx("));
    assert!(source.contains("apply_provider_api_key_main_usage_delta_in_tx("));
    assert!(source.contains("USAGE_COUNTER_KIND_PROVIDER_MONTHLY"));
    assert!(source.contains("apply_provider_monthly_usage_delta_in_tx("));
}

#[test]
fn usage_sql_exposes_counter_outbox_health() {
    assert!(
        crate::usage::counters::queries::READ_USAGE_COUNTER_HEALTH_SQL.contains("pending_rows")
    );
    assert!(
        crate::usage::counters::queries::READ_USAGE_COUNTER_HEALTH_SQL
            .contains("oldest_pending_created_at_unix_secs")
    );
    assert!(
        crate::usage::counters::queries::READ_USAGE_COUNTER_HEALTH_SQL
            .contains("latest_processed_at_unix_secs")
    );
    assert!(
        crate::usage::counters::queries::READ_PENDING_USAGE_COUNTER_DELTAS_BY_KIND_SQL
            .contains("GROUP BY kind")
    );
}

#[test]
fn usage_counter_pending_health_does_not_scan_processed_history() {
    let sql = crate::usage::counters::queries::READ_USAGE_COUNTER_PENDING_HEALTH_SQL;
    assert!(sql.contains("COUNT(*)::BIGINT AS pending_rows"));
    assert!(sql.contains("MIN(created_at)"));
    assert!(sql.contains("WHERE processed_at IS NULL"));
    assert!(sql.contains("GROUP BY kind"));
    assert!(!sql.contains("processed_at IS NOT NULL"));
}

#[test]
fn usage_sql_rebuild_matches_online_api_key_usage_semantics() {
    let sql = normalize_newlines(crate::usage::counters::queries::REBUILD_API_KEY_USAGE_STATS_SQL);
    assert!(sql.contains("COUNT(*)::BIGINT"));
    assert!(sql.contains("GREATEST(\n        COALESCE(total_tokens, 0),"));
    assert!(!sql.contains("COALESCE(input_tokens, 0) + COALESCE(output_tokens, 0)"));
    assert!(sql.contains("AND BTRIM(api_key_id) <> ''"));
    assert!(sql.contains("AND status NOT IN ('pending', 'streaming')"));
}

#[test]
fn usage_sql_rebuild_matches_online_provider_key_usage_semantics() {
    let sql = normalize_newlines(
        crate::usage::counters::queries::REBUILD_PROVIDER_API_KEY_USAGE_STATS_SQL,
    );
    assert!(sql.contains("COUNT(*)::BIGINT"));
    assert!(sql.contains("NULLIF(BTRIM(error_message), '') IS NULL"));
    assert!(sql.contains("GREATEST(\n          COALESCE(total_tokens, 0),"));
    assert!(!sql.contains("COALESCE(input_tokens, 0) + COALESCE(output_tokens, 0)"));
    assert!(sql.contains("AND BTRIM(provider_api_key_id) <> ''"));
    assert!(sql.contains("WHEN status NOT IN ('pending', 'streaming')"));
    assert!(sql.contains("WHEN status IN ('pending', 'streaming') THEN 0"));
}

#[test]
fn usage_sql_supports_recent_usage_audits_query() {
    assert!(crate::usage::read::audits::LIST_RECENT_USAGE_AUDITS_PREFIX.contains("FROM \"usage\""));
}

#[test]
fn usage_sql_reads_http_audits_for_single_record_fetches() {
    assert!(crate::usage::read::requests::FIND_BY_REQUEST_ID_SQL
        .contains("LEFT JOIN usage_http_audits"));
    assert!(crate::usage::read::requests::FIND_BY_ID_SQL.contains("LEFT JOIN usage_http_audits"));
    assert!(crate::usage::read::requests::FIND_BY_REQUEST_ID_SQL.contains("http_request_body_ref"));
    assert!(crate::usage::read::requests::FIND_BY_ID_SQL.contains("http_client_response_body_ref"));
    for sql in [
        crate::usage::read::requests::FIND_BY_REQUEST_ID_SQL,
        crate::usage::read::requests::FIND_BY_ID_SQL,
    ] {
        for field in [
            "request_body",
            "provider_request_body",
            "response_body",
            "client_response_body",
        ] {
            assert!(sql.contains(&format!(
                "usage_http_audits.{field}_state AS http_{field}_state"
            )));
        }
    }
}

#[test]
fn usage_sql_single_record_fetches_preserve_full_request_metadata() {
    for sql in [
        crate::usage::read::requests::FIND_BY_REQUEST_ID_SQL,
        crate::usage::read::requests::FIND_BY_ID_SQL,
    ] {
        assert!(
            sql.contains("\n  \"usage\".request_metadata,\n"),
            "single-record usage detail queries must preserve the full request metadata, \
             including WebSocket and Live session summaries"
        );
        assert!(
            !sql.contains("END AS request_metadata"),
            "bounded list metadata projection must not leak into detail queries"
        );
    }
}

#[test]
fn usage_sql_reads_routing_snapshots_for_single_record_fetches() {
    assert!(crate::usage::read::requests::FIND_BY_REQUEST_ID_SQL
        .contains("LEFT JOIN usage_routing_snapshots"));
    assert!(
        crate::usage::read::requests::FIND_BY_ID_SQL.contains("LEFT JOIN usage_routing_snapshots")
    );
    assert!(crate::usage::read::requests::FIND_BY_REQUEST_ID_SQL.contains("routing_candidate_id"));
    assert!(
        crate::usage::read::requests::FIND_BY_REQUEST_ID_SQL.contains("routing_candidate_index")
    );
    assert!(crate::usage::read::requests::FIND_BY_ID_SQL
        .contains("routing_local_execution_runtime_miss_reason"));
}

#[test]
fn usage_sql_reads_settlement_snapshots_for_single_record_fetches() {
    assert!(crate::usage::read::requests::FIND_BY_REQUEST_ID_SQL
        .contains("LEFT JOIN usage_settlement_snapshots"));
    assert!(crate::usage::read::requests::FIND_BY_ID_SQL
        .contains("LEFT JOIN usage_settlement_snapshots"));
    assert!(crate::usage::read::requests::FIND_BY_REQUEST_ID_SQL
        .contains("settlement_billing_snapshot_schema_version"));
    assert!(crate::usage::read::requests::FIND_BY_ID_SQL.contains("settlement_price_per_request"));
    for sql in [
        crate::usage::read::requests::FIND_BY_REQUEST_ID_SQL,
        crate::usage::read::requests::FIND_BY_ID_SQL,
        crate::usage::read::audits::LIST_USAGE_AUDITS_PREFIX,
        crate::usage::read::audits::LIST_RECENT_USAGE_AUDITS_PREFIX,
    ] {
        assert!(sql.contains("CAST(\"usage\".input_tokens AS INTEGER) AS input_tokens"));
        assert!(sql.contains(
            "usage_settlement_snapshots.billing_input_tokens AS settlement_billing_input_tokens"
        ));
        assert!(sql.contains(
            "WHEN usage_settlement_snapshots.billing_effective_input_tokens IS NOT NULL"
        ));
        assert!(
            sql.contains("WHEN usage_settlement_snapshots.billing_total_input_context IS NOT NULL")
        );
        assert!(sql.contains("NULLIF(GREATEST(COALESCE(\"usage\".total_tokens, 0), 0), 0)"));
        assert!(!sql.contains("THEN COALESCE(usage_settlement_snapshots.billing_input_tokens, 0)"));
        assert!(sql.contains("usage_settlement_snapshots.billing_cache_creation_5m_tokens"));
        assert!(sql.contains(
            "CAST(usage_settlement_snapshots.billing_total_cost_usd AS DOUBLE PRECISION)"
        ));
    }
}

#[test]
fn usage_sql_qualifies_shared_usage_columns_for_single_record_fetches() {
    for sql in [
        crate::usage::read::requests::FIND_BY_REQUEST_ID_SQL,
        crate::usage::read::requests::FIND_BY_ID_SQL,
    ] {
        assert!(sql.contains("\"usage\".request_id"));
        assert!(
                sql.contains(
                    "COALESCE(usage_settlement_snapshots.billing_status, \"usage\".billing_status) AS billing_status"
                )
            );
        assert!(sql
            .contains("CAST(usage_settlement_snapshots.output_price_per_1m AS DOUBLE PRECISION)"));
        assert!(sql.contains("EXTRACT(EPOCH FROM \"usage\".created_at)"));
        assert!(sql.contains("usage_settlement_snapshots.finalized_at"));
        assert!(!sql.contains("CAST(EXTRACT(EPOCH FROM created_at) AS BIGINT)"));
        assert!(!sql.contains("CAST(output_price_per_1m AS DOUBLE PRECISION)"));
    }

    assert!(crate::usage::read::requests::FIND_BY_REQUEST_ID_SQL
        .contains("WHERE \"usage\".request_id = $1"));
    assert!(crate::usage::read::requests::FIND_BY_ID_SQL.contains("WHERE \"usage\".id = $1"));
}

#[test]
fn usage_sql_uses_json_null_placeholders_for_usage_payload_columns() {
    assert!(crate::usage::read::audits::LIST_USAGE_AUDITS_PREFIX
        .contains("NULL::json AS request_headers"));
    assert!(crate::usage::read::audits::LIST_USAGE_AUDITS_PREFIX
        .contains("NULL::json AS provider_request_body"));
    assert!(crate::usage::read::audits::LIST_USAGE_AUDITS_PREFIX
        .contains("NULL::bytea AS request_body_compressed"));
    assert!(crate::usage::read::audits::LIST_USAGE_AUDITS_PREFIX
        .contains("NULL::varchar AS http_request_body_ref"));
    assert!(crate::usage::read::audits::LIST_USAGE_AUDITS_PREFIX
        .contains("NULL::varchar AS http_request_body_state"));
    assert!(crate::usage::read::audits::LIST_USAGE_AUDITS_PREFIX
        .contains("NULL::varchar AS http_client_response_body_state"));
    assert!(crate::usage::read::audits::LIST_USAGE_AUDITS_PREFIX
        .contains("usage_routing_snapshots.candidate_id"));
    assert!(crate::usage::read::audits::LIST_USAGE_AUDITS_PREFIX
        .contains("usage_routing_snapshots.candidate_index"));
    assert!(crate::usage::read::audits::LIST_USAGE_AUDITS_PREFIX
        .contains("request_metadata->>'candidate_index'"));
    assert!(crate::usage::read::audits::LIST_USAGE_AUDITS_PREFIX
        .contains("LEFT JOIN usage_routing_snapshots"));
    assert!(crate::usage::read::audits::LIST_USAGE_AUDITS_PREFIX
        .contains("LEFT JOIN usage_settlement_snapshots"));
    assert!(crate::usage::read::audits::LIST_USAGE_AUDITS_PREFIX
        .contains("settlement_billing_snapshot_schema_version"));
    assert!(crate::usage::read::audits::LIST_RECENT_USAGE_AUDITS_PREFIX
        .contains("NULL::json AS request_headers"));
    assert!(crate::usage::read::audits::LIST_RECENT_USAGE_AUDITS_PREFIX
        .contains("NULL::json AS provider_request_body"));
    assert!(crate::usage::read::audits::LIST_RECENT_USAGE_AUDITS_PREFIX
        .contains("NULL::bytea AS client_response_body_compressed"));
    assert!(crate::usage::read::audits::LIST_RECENT_USAGE_AUDITS_PREFIX
        .contains("NULL::varchar AS http_client_response_body_ref"));
    assert!(crate::usage::read::audits::LIST_RECENT_USAGE_AUDITS_PREFIX
        .contains("NULL::varchar AS http_request_body_state"));
    assert!(crate::usage::read::audits::LIST_RECENT_USAGE_AUDITS_PREFIX
        .contains("NULL::varchar AS http_client_response_body_state"));
    assert!(crate::usage::read::audits::LIST_RECENT_USAGE_AUDITS_PREFIX
        .contains("usage_routing_snapshots.candidate_index"));
    assert!(crate::usage::read::audits::LIST_RECENT_USAGE_AUDITS_PREFIX
        .contains("request_metadata->>'candidate_index'"));
    assert!(crate::usage::read::audits::LIST_RECENT_USAGE_AUDITS_PREFIX
        .contains("LEFT JOIN usage_routing_snapshots"));
    assert!(crate::usage::read::audits::LIST_RECENT_USAGE_AUDITS_PREFIX
        .contains("usage_routing_snapshots.execution_path"));
    assert!(crate::usage::read::audits::LIST_RECENT_USAGE_AUDITS_PREFIX
        .contains("LEFT JOIN usage_settlement_snapshots"));
    assert!(crate::usage::read::audits::LIST_RECENT_USAGE_AUDITS_PREFIX
        .contains("settlement_price_per_request"));
    for sql in [
        crate::usage::read::audits::LIST_USAGE_AUDITS_PREFIX,
        crate::usage::read::audits::LIST_RECENT_USAGE_AUDITS_PREFIX,
    ] {
        assert!(sql.contains("jsonb_strip_nulls(jsonb_build_object("));
        assert!(!sql.contains("jsonb_typeof(\"usage\".provider_request_body::jsonb)"));
        assert!(!sql.contains("\"usage\".provider_request_body->"));
        assert!(!sql.contains("jsonb_typeof(\"usage\".provider_request_body)"));
        assert!(sql.contains("'client_ip'"));
        assert!(sql.contains("request_metadata->>'client_ip'"));
        assert!(sql.contains("'user_agent'"));
        assert!(sql.contains("request_metadata->>'user_agent'"));
        assert!(sql.contains("request_metadata->>'requested_reasoning_effort'"));
        assert!(sql.contains("request_metadata->>'provider_reasoning_effort'"));
        assert!(sql.contains("request_metadata->>'provider_service_tier'"));
        assert!(sql.contains("request_metadata->>'provider_actual_service_tier'"));
        assert!(sql.contains("request_metadata->>'provider_response_model'"));
        assert!(sql.contains("'provider_response_model'"));
        assert!(sql.contains("request_metadata->>'websocket_mode'"));
        assert!(sql.contains("'websocket_mode'"));
        assert!(sql.contains("AS client_family"));
        assert!(sql.contains("request_metadata->'client_session_affinity'->>'client_family'"));
        assert!(sql.contains("request_metadata->>'client_family'"));
        assert!(sql.contains("CAST(\"usage\".input_tokens AS INTEGER) AS input_tokens"));
        assert!(sql.contains(
            "usage_settlement_snapshots.billing_input_tokens AS settlement_billing_input_tokens"
        ));
        assert!(sql.contains("usage_settlement_snapshots.billing_cache_creation_1h_tokens"));
        assert!(sql.contains(
            "CAST(usage_settlement_snapshots.billing_total_cost_usd AS DOUBLE PRECISION)"
        ));
    }
    assert!(!crate::usage::read::audits::LIST_USAGE_AUDITS_PREFIX.contains("NULL::jsonb"));
    assert!(!crate::usage::read::audits::LIST_RECENT_USAGE_AUDITS_PREFIX.contains("NULL::jsonb"));
}

#[test]
fn usage_sql_list_queries_project_bounded_live_and_realtime_metadata() {
    for sql in [
        crate::usage::read::audits::LIST_USAGE_AUDITS_PREFIX,
        crate::usage::read::audits::LIST_RECENT_USAGE_AUDITS_PREFIX,
    ] {
        assert!(sql.contains("'websocket_transport'"));
        assert!(
            sql.contains("NULLIF(BTRIM(\"usage\".request_metadata->>'websocket_transport'), '')")
        );

        for key in ["usage_available", "usage_pricing_available"] {
            assert!(sql.contains(format!("'{key}'").as_str()));
            assert!(sql.contains(
                format!("WHEN (\"usage\".request_metadata->>'{key}') IN ('true', 'false')")
                    .as_str()
            ));
            assert!(sql.contains(
                format!("THEN (\"usage\".request_metadata->>'{key}')::boolean").as_str()
            ));
        }

        for key in ["live_session", "realtime_session"] {
            assert!(sql.contains(format!("'{key}'").as_str()));
            assert!(sql.contains(
                format!("WHEN json_typeof(\"usage\".request_metadata->'{key}') = 'object'")
                    .as_str()
            ));
            assert!(sql.contains(format!("THEN \"usage\".request_metadata->'{key}'").as_str()));
        }

        assert!(sql.contains("END AS request_metadata"));
        assert!(!sql.contains("\n  \"usage\".request_metadata,\n"));
    }
}

#[test]
fn usage_sql_list_queries_project_boolean_chat_pii_redaction() {
    for sql in [
        crate::usage::read::audits::LIST_USAGE_AUDITS_PREFIX,
        crate::usage::read::audits::LIST_RECENT_USAGE_AUDITS_PREFIX,
    ] {
        assert!(sql.contains(
            "OR json_typeof(\"usage\".request_metadata->'chat_pii_redaction') = 'boolean'"
        ));
        assert!(sql.contains(
            "WHEN json_typeof(\"usage\".request_metadata->'chat_pii_redaction') = 'boolean'"
        ));
        assert!(sql.contains("THEN \"usage\".request_metadata->'chat_pii_redaction'"));
        assert!(
            !sql.contains("request_metadata->>'chat_pii_redaction'"),
            "list queries must not coerce a string redaction marker into a boolean"
        );
    }
}

/// Execute the metadata projection from both production list queries. A temporary table
/// keeps this independent of migrations and avoids writing any business records.
#[tokio::test]
#[ignore = "requires AETHER_TEST_DATABASE_URL"]
async fn live_usage_list_metadata_preserves_boolean_chat_pii_redaction() {
    let factory = PostgresPoolFactory::new(PostgresPoolConfig {
        database_url: std::env::var("AETHER_TEST_DATABASE_URL")
            .expect("AETHER_TEST_DATABASE_URL must point at the test database"),
        min_connections: 1,
        max_connections: 1,
        acquire_timeout_ms: 10_000,
        idle_timeout_ms: 30_000,
        max_lifetime_ms: 60_000,
        statement_cache_capacity: 64,
        require_ssl: false,
    })
    .expect("pool factory should build");
    let pool = factory.connect_lazy().expect("lazy pool should build");
    let mut conn = pool.acquire().await.expect("connection should acquire");
    sqlx::query("CREATE TEMP TABLE usage_list_metadata_probe (request_metadata json)")
        .execute(&mut *conn)
        .await
        .expect("metadata probe table should build");

    for (path, prefix) in [
        ("list", crate::usage::read::audits::LIST_USAGE_AUDITS_PREFIX),
        (
            "recent",
            crate::usage::read::audits::LIST_RECENT_USAGE_AUDITS_PREFIX,
        ),
    ] {
        // Extract the entire outer CASE, including its gate, instead of duplicating the
        // production expression. Omitting the marker from either branch must fail.
        let projection = prefix
            .split_once("NULL::bytea AS client_response_body_compressed,\n")
            .and_then(|(_, tail)| tail.split_once("  END AS request_metadata,"))
            .map(|(projection, _)| projection)
            .expect("list metadata projection should be present");
        let sql = format!(
            "SELECT {projection} END AS request_metadata \
             FROM usage_list_metadata_probe AS \"usage\""
        );

        // Test the marker alone (the outer CASE gate), and alongside another retained
        // key (the inner value check). A missing marker must not become an explicit false.
        for user_agent in [None, Some("metadata-probe")] {
            for (label, marker, expected_marker) in [
                ("true", Some(json!(true)), Some(true)),
                ("false", Some(json!(false)), Some(false)),
                ("string true", Some(json!("true")), None),
                ("string false", Some(json!("false")), None),
                ("number", Some(json!(1)), None),
                ("null", Some(json!(null)), None),
                ("object", Some(json!({})), None),
                ("array", Some(json!([true])), None),
                ("missing", None, None),
            ] {
                let mut metadata = json!({"private_probe": "must not appear in list metadata"});
                let mut expected = serde_json::Map::new();
                if let Some(marker) = marker {
                    metadata["chat_pii_redaction"] = marker;
                }
                if let Some(marker) = expected_marker {
                    expected.insert("chat_pii_redaction".into(), json!(marker));
                }
                if let Some(user_agent) = user_agent {
                    metadata["user_agent"] = json!(user_agent);
                    expected.insert("user_agent".into(), json!(user_agent));
                }
                sqlx::query("TRUNCATE usage_list_metadata_probe")
                    .execute(&mut *conn)
                    .await
                    .expect("probe table should reset");
                sqlx::query("INSERT INTO usage_list_metadata_probe VALUES ($1)")
                    .bind(metadata)
                    .execute(&mut *conn)
                    .await
                    .expect("metadata probe should insert");
                let projected: Option<serde_json::Value> = sqlx::query_scalar(&sql)
                    .fetch_one(&mut *conn)
                    .await
                    .expect("production list metadata projection should execute");
                let expected = (!expected.is_empty()).then(|| json!(expected));
                assert_eq!(
                    projected, expected,
                    "{path} projection changed {label} marker with user_agent={user_agent:?}"
                );
            }
        }
    }

    drop(conn);
    pool.close().await;
}

#[test]
fn usage_sql_admin_record_filters_are_pushed_into_postgres_queries() {
    let source = concat!(
        include_str!("../read/audits.rs"),
        "\n",
        include_str!("../read/filters.rs")
    );
    assert!(source.contains("push_postgres_usage_client_family_filter"));
    assert!(source.contains("request_metadata->'client_session_affinity'->>'client_family'"));
    assert!(source.contains("request_metadata->>'client_family'"));
    assert!(source.contains("exclude_unknown_model_or_provider"));
    assert!(source.contains("NOT IN ('unknown', 'unknow')"));
    assert_eq!(
        source
            .matches("push_postgres_usage_websocket_filter(")
            .count(),
        5,
        "the WebSocket filter must cover list/count and keyword list/count"
    );
}

#[test]
fn usage_sql_websocket_filter_compares_json_metadata_without_boolean_casts() {
    let mut builder = QueryBuilder::<Postgres>::new("SELECT * FROM usage");
    let mut has_where = false;
    push_postgres_usage_websocket_filter(&mut builder, &mut has_where, Some(true));

    assert!(has_where);
    assert!(builder
        .sql()
        .contains("LOWER(COALESCE(\"usage\".request_metadata->>'websocket_mode', 'false'))"));
    assert!(!builder.sql().contains("::boolean"));
}

#[test]
fn usage_sql_keyword_search_error_filter_keeps_where_state_before_keywords() {
    let source = include_str!("../read/audits.rs");
    let function = source
        .split("pub async fn list_usage_audits_by_keyword_search")
        .nth(1)
        .and_then(|tail| tail.split("pub async fn count_usage_audits").next())
        .expect("keyword search function should be present");
    let error_filter = function
        .split("if query.error_only")
        .nth(1)
        .and_then(|tail| tail.split("for (index, keyword)").next())
        .expect("error filter should precede keyword loop");

    assert!(error_filter.contains("has_where = true;"));
}

#[test]
fn usage_sql_reads_list_output_price_from_settlement_snapshots_before_legacy_usage_column() {
    assert!(crate::usage::read::audits::LIST_USAGE_AUDITS_PREFIX
        .contains("CAST(usage_settlement_snapshots.output_price_per_1m AS DOUBLE PRECISION)"));
    assert!(crate::usage::read::audits::LIST_RECENT_USAGE_AUDITS_PREFIX
        .contains("CAST(usage_settlement_snapshots.output_price_per_1m AS DOUBLE PRECISION)"));
}
