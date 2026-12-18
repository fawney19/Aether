use super::*;

#[tokio::test]
async fn pool_key_cursor_simulates_large_lru_pool_with_lazy_pages_and_dynamic_skips() {
    const KEY_COUNT: usize = 2048;
    let provider_config = Some(json!({
        "pool_advanced": {
            "lru_enabled": true,
            "rate_limit_cooldown_seconds": 300
        }
    }));
    let (provider, endpoint, keys, rows) = large_pool_fixture(KEY_COUNT, provider_config.clone());
    let catalog = Arc::new(InMemoryProviderCatalogReadRepository::seed(
        vec![provider],
        vec![endpoint],
        keys,
    ));
    let data_state =
        GatewayDataState::with_provider_catalog_and_minimal_candidate_selection_for_tests(
            catalog.clone(),
            Arc::new(InMemoryMinimalCandidateSelectionReadRepository::seed(rows)),
        )
        .with_cached_provider_catalog_reader_for_tests(catalog)
        .with_encryption_key_for_tests(aether_crypto::DEVELOPMENT_ENCRYPTION_KEY);
    let app = AppState::new()
        .expect("state should build")
        .with_data_state_for_tests(data_state);
    let group = sample_eligible_candidate(
        "provider-pool",
        "endpoint-1",
        "pool-group",
        10,
        provider_config.clone(),
    );
    let pool_config = pool_config_for_candidate(&group).expect("pool config should parse");
    for key_id in ["key-00000", "key-00001"] {
        record_provider_pool_error(
            app.runtime_state.as_ref(),
            "provider-pool",
            key_id,
            &pool_config,
            429,
            None,
            None,
        )
        .await;
    }

    let mut cursor = PoolKeyCursor::new(PlannerAppState::new(&app), group, None, None, None);
    assert_eq!(
        cursor.scan.window().window_size,
        aether_scheduling_dispatch::DEFAULT_POOL_WINDOW_SIZE
    );
    assert_eq!(
        cursor.scan.window().page_size,
        aether_scheduling_dispatch::DEFAULT_POOL_PAGE_SIZE
    );
    assert_eq!(
        cursor.scan.window().max_scan,
        aether_scheduling_dispatch::DEFAULT_POOL_MAX_SCAN
    );

    let mut returned_ids = Vec::new();
    for _ in 0..10 {
        let candidate = cursor
            .next_key()
            .await
            .expect("large pool should return first page candidates");
        if returned_ids.is_empty() {
            let cached = app
                .read_provider_transport_snapshot_arc(
                    &candidate.candidate.provider_id,
                    &candidate.candidate.endpoint_id,
                    &candidate.candidate.key_id,
                )
                .await
                .unwrap()
                .expect("snapshot should be cached");
            assert!(Arc::ptr_eq(&cached, &candidate.transport));
        }
        returned_ids.push(candidate.candidate.key_id.clone());
        assert!(candidate.orchestration.pool_key_lease.is_none());
    }
    assert_eq!(returned_ids.first().map(String::as_str), Some("key-00002"));
    assert_eq!(returned_ids.last().map(String::as_str), Some("key-00011"));
    assert_eq!(cursor.scan.scanned_keys(), 64);
    assert!(
        cursor.queued_candidates.len() <= cursor.scan.window().window_size as usize,
        "cursor should only retain the current page window"
    );

    record_provider_pool_error(
        app.runtime_state.as_ref(),
        "provider-pool",
        "key-00014",
        &pool_config,
        429,
        None,
        None,
    )
    .await;

    let candidate = cursor
        .next_key()
        .await
        .expect("cursor should keep the frozen window despite later runtime changes");
    assert_eq!(candidate.candidate.key_id, "key-00012");
    returned_ids.push(candidate.candidate.key_id.clone());
    assert!(candidate.orchestration.pool_key_lease.is_none());

    while let Some(candidate) = cursor.next_key().await {
        returned_ids.push(candidate.candidate.key_id.clone());
        assert!(candidate.orchestration.pool_key_lease.is_none());
    }

    let max_returned_windows = aether_scheduling_dispatch::DEFAULT_POOL_MAX_SCAN
        / aether_scheduling_dispatch::DEFAULT_POOL_PAGE_SIZE;
    assert!(
        returned_ids.len()
            <= (max_returned_windows * aether_scheduling_dispatch::DEFAULT_POOL_WINDOW_SIZE)
                as usize,
        "cursor should only return bounded frozen windows per request"
    );
    assert_eq!(returned_ids.len(), 127);
    assert_eq!(returned_ids.last().map(String::as_str), Some("key-00463"));
    assert_eq!(cursor.scan.scanned_keys(), 512);
    assert_eq!(cursor.skip_reason_counts.get("pool_cooldown"), Some(&3));
    assert!(!cursor
        .skip_reason_counts
        .contains_key("pool_key_lease_busy"));
    for skipped in ["key-00000", "key-00001", "key-00014"] {
        assert!(
            !returned_ids.iter().any(|key_id| key_id == skipped),
            "{skipped} should have been skipped"
        );
    }
    assert!(
        returned_ids.iter().any(|key_id| key_id == "key-00015"),
        "key-00015 should not be blocked by request-scoped leases"
    );
}

#[tokio::test]
async fn buffered_snapshots_preserve_input_order_and_bound_concurrency() {
    use super::super::eligibility::{ordered_snapshots, SNAPSHOT_CONCURRENCY};
    use futures_util::{poll, StreamExt};
    use std::cell::Cell;
    use tokio::sync::Notify;

    let started = Cell::new(0);
    let finished = Cell::new(0);
    let gate = Notify::new();
    let size = SNAPSHOT_CONCURRENCY * 3;
    let items: Vec<_> = (0..size).collect();
    let mut stream = ordered_snapshots(items, |i| {
        let (started, finished, gate) = (&started, &finished, &gate);
        async move {
            started.set(started.get() + 1);
            if i == 0 {
                gate.notified().await;
            }
            finished.set(finished.get() + 1);
            i
        }
    });
    assert!(poll!(stream.next()).is_pending());
    assert_eq!(started.get(), SNAPSHOT_CONCURRENCY);
    assert_eq!(finished.get(), SNAPSHOT_CONCURRENCY - 1);
    gate.notify_one();
    assert_eq!(
        stream.collect::<Vec<_>>().await,
        (0..size).collect::<Vec<_>>()
    );
}

#[tokio::test]
async fn load_balance_cursor_continues_from_the_last_raw_row_even_if_filtered() {
    let config = Some(json!({
        "pool_advanced": {
            "scheduling_presets": [{"preset": "load_balance", "enabled": true}]
        }
    }));
    let (provider, endpoint, mut keys, rows) = large_pool_fixture(145, config.clone());
    let repository = Arc::new(InMemoryMinimalCandidateSelectionReadRepository::seed(rows));
    use aether_data_contracts::repository::candidate_selection::{
        MinimalCandidateSelectionReadRepository, StoredPoolKeyCandidateRowsQuery,
    };
    let order = StoredPoolKeyCandidateOrder::LoadBalance {
        seed: "key-00030".into(),
    };
    let expected = repository
        .list_pool_key_rows_for_group(&StoredPoolKeyCandidateRowsQuery {
            api_format: "openai:chat".to_string(),
            provider_id: "provider-pool".to_string(),
            endpoint_id: "endpoint-1".to_string(),
            model_id: "model-1".to_string(),
            selected_provider_model_name: "gpt-5".to_string(),
            order: order.clone(),
            offset: 0,
            limit: 145,
        })
        .await
        .unwrap();
    let boundary = &expected[63].key_id;
    keys.retain(|key| key.id != *boundary);
    let catalog = Arc::new(InMemoryProviderCatalogReadRepository::seed(
        vec![provider],
        vec![endpoint],
        keys,
    ));
    let data_state =
        GatewayDataState::with_provider_catalog_and_minimal_candidate_selection_for_tests(
            catalog.clone(),
            repository,
        )
        .with_cached_provider_catalog_reader_for_tests(catalog)
        .with_encryption_key_for_tests(aether_crypto::DEVELOPMENT_ENCRYPTION_KEY);
    let app = AppState::new()
        .unwrap()
        .with_data_state_for_tests(data_state);
    let group = sample_eligible_candidate("provider-pool", "endpoint-1", "pool-group", 10, config);
    let mut cursor = PoolKeyCursor::new(PlannerAppState::new(&app), group, None, None, None);
    cursor.pool_key_order = order;
    cursor.score_phase_exhausted = true;
    let mut returned = Vec::new();
    for size in [63, 64, 17] {
        let items = cursor.next_page_candidates().await.unwrap();
        assert_eq!(items.len(), size);
        returned.extend(items.into_iter().map(|item| item.candidate.key_id));
    }
    assert!(cursor.next_page_candidates().await.is_none());
    assert_eq!(cursor.next_offset, 0);
    assert_eq!(cursor.scan.scanned_keys(), 145);
    assert_eq!(
        returned,
        expected
            .iter()
            .filter(|row| row.key_id != *boundary)
            .map(|row| row.key_id.clone())
            .collect::<Vec<_>>()
    );
    assert_eq!(
        cursor.skip_reason_counts.get("transport_snapshot_missing"),
        Some(&1)
    );
}
