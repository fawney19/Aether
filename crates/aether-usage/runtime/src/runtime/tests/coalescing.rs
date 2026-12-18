use super::*;

#[tokio::test]
async fn accepted_first_byte_remains_current_after_coalescer_ttl() {
    let coalescer = LifecycleEventCoalescer::default();
    let request_id = "req-first-byte-persistence-after-ttl";
    let generation = coalescer
        .mark_first_byte(request_id)
        .await
        .expect("first-byte generation");
    {
        let shard = &coalescer.shards[coalescer.shard_index(request_id)];
        let mut entries = shard.entries.lock().await;
        entries
            .get_mut(request_id)
            .expect("first-byte marker")
            .first_byte_seen_at = Some(Instant::now() - Duration::from_secs(31));
    }
    *coalescer.shards[coalescer.shard_index(request_id)]
        .next_compaction_at
        .lock()
        .expect("coalescer compaction deadline") = Some(Instant::now() - Duration::from_secs(1));
    coalescer
        .register("req-trigger-unrelated-compaction".to_string())
        .await
        .expect("unrelated lifecycle generation");

    assert!(
        coalescer
            .first_byte_is_current(request_id, generation)
            .await,
        "the coalescer TTL must not become a persistence deadline"
    );
    coalescer.cancel(request_id).await;
    assert!(
        !coalescer
            .first_byte_is_current(request_id, generation)
            .await,
        "a terminal marker must still cancel the accepted first-byte write"
    );
}

#[tokio::test]
async fn completed_first_byte_marker_expires_after_coalescer_ttl() {
    let coalescer = LifecycleEventCoalescer::default();
    let request_id = "req-first-byte-completed-marker-ttl";
    let generation = coalescer
        .mark_first_byte(request_id)
        .await
        .expect("first-byte generation");
    coalescer.complete_first_byte(request_id, generation).await;
    {
        let shard = &coalescer.shards[coalescer.shard_index(request_id)];
        let mut entries = shard.entries.lock().await;
        entries
            .get_mut(request_id)
            .expect("completed first-byte marker")
            .first_byte_seen_at = Some(Instant::now() - Duration::from_secs(31));
    }

    assert!(
        coalescer.mark_first_byte(request_id).await.is_some(),
        "completed first-byte markers should only deduplicate for the configured TTL"
    );
}

#[tokio::test]
async fn lifecycle_coalescer_hard_bounds_large_burst_without_repeated_compaction() {
    const CAPACITY: usize = 32;
    const BURST: usize = CAPACITY * 4;
    let coalescer = LifecycleEventCoalescer::new(CAPACITY);
    for shard in &coalescer.shards {
        *shard
            .next_compaction_at
            .lock()
            .expect("coalescer compaction deadline") =
            Some(Instant::now() + Duration::from_secs(60));
    }

    let mut accepted = 0;
    for index in 0..BURST {
        if coalescer
            .mark_first_byte(&format!("req-coalescer-burst-{index}"))
            .await
            .is_some()
        {
            accepted += 1;
        }
    }
    assert_eq!(accepted, CAPACITY);
    assert_eq!(coalescer.entry_count.load(Ordering::Acquire), CAPACITY);
    assert_eq!(coalescer.admission.available_permits(), 0);
    assert_eq!(
        coalescer.rejected_total.load(Ordering::Acquire),
        (BURST - CAPACITY) as u64
    );
    assert_eq!(coalescer.compact_total.load(Ordering::Acquire), 0);

    for shard in &coalescer.shards {
        *shard
            .next_compaction_at
            .lock()
            .expect("coalescer compaction deadline") =
            Some(Instant::now() - Duration::from_secs(1));
    }
    let mut compacted_shards = 0_u64;
    let now = Instant::now();
    for (shard_index, shard) in coalescer.shards.iter().enumerate() {
        let mut entries = shard.entries.lock().await;
        compacted_shards += u64::from(!entries.is_empty());
        coalescer.compact_if_due(shard_index, &mut entries, now);
    }

    assert_eq!(
        coalescer.compact_total.load(Ordering::Acquire),
        compacted_shards
    );
    assert_eq!(
        coalescer
            .compact_entries_scanned_total
            .load(Ordering::Acquire),
        CAPACITY as u64
    );
    assert_eq!(
        coalescer.entry_count.load(Ordering::Acquire),
        CAPACITY,
        "in-flight first-byte markers must not be evicted by TTL compaction"
    );
}

#[tokio::test]
async fn terminal_marker_evicts_completed_coalescer_entry_at_capacity() {
    const CAPACITY: usize = 2;
    let coalescer = LifecycleEventCoalescer::new(CAPACITY);
    let first_request_id = "req-coalescer-completed-first";
    let second_request_id = "req-coalescer-completed-second";

    let first_generation = coalescer
        .mark_first_byte(first_request_id)
        .await
        .expect("first completed marker should be admitted");
    coalescer
        .complete_first_byte(first_request_id, first_generation)
        .await;
    let second_generation = coalescer
        .mark_first_byte(second_request_id)
        .await
        .expect("second completed marker should be admitted");
    coalescer
        .complete_first_byte(second_request_id, second_generation)
        .await;
    assert_eq!(coalescer.admission.available_permits(), 0);

    let terminal_request_id = "req-coalescer-terminal-at-capacity";
    coalescer.cancel(terminal_request_id).await;

    let entries = coalescer.shards.iter().fold(0, |count, shard| {
        count
            + shard
                .entries
                .try_lock()
                .expect("coalescer shards should be unlocked after cancellation")
                .len()
    });
    assert_eq!(entries, CAPACITY);
    assert_eq!(coalescer.entry_count.load(Ordering::Acquire), CAPACITY);
    assert_eq!(coalescer.admission.available_permits(), 0);
    assert!(
        coalescer.shards[coalescer.shard_index(terminal_request_id)]
            .entries
            .lock()
            .await
            .contains_key(terminal_request_id),
        "a terminal marker should replace a completed marker when the cap is full"
    );
}

#[tokio::test]
async fn completed_first_byte_markers_do_not_throttle_new_intermediates_at_capacity() {
    const CAPACITY: usize = 2;
    let coalescer = LifecycleEventCoalescer::new(CAPACITY);
    for request_id in ["req-completed-cap-first", "req-completed-cap-second"] {
        let generation = coalescer
            .mark_first_byte(request_id)
            .await
            .expect("completed first-byte marker should be admitted");
        coalescer.complete_first_byte(request_id, generation).await;
    }
    assert_eq!(coalescer.admission.available_permits(), 0);

    assert!(
        coalescer
            .mark_first_byte("req-new-first-byte-at-capacity")
            .await
            .is_some(),
        "a new first byte should replace a completed tombstone"
    );
    assert!(
        coalescer
            .register("req-new-delayed-at-capacity".to_string())
            .await
            .is_some(),
        "a new delayed intermediate should replace the remaining completed tombstone"
    );
    assert_eq!(coalescer.entry_count.load(Ordering::Acquire), CAPACITY);
    assert_eq!(coalescer.admission.available_permits(), 0);
    assert_eq!(coalescer.rejected_total.load(Ordering::Acquire), 0);
}

#[tokio::test]
async fn terminal_marker_evicts_delayed_intermediate_at_capacity() {
    const CAPACITY: usize = 2;
    let coalescer = LifecycleEventCoalescer::new(CAPACITY);
    let delayed_request_ids = ["req-delayed-capacity-first", "req-delayed-capacity-second"];
    for request_id in delayed_request_ids {
        coalescer
            .register(request_id.to_string())
            .await
            .expect("delayed intermediate should be admitted");
    }
    assert_eq!(coalescer.admission.available_permits(), 0);

    let terminal_request_id = "req-terminal-replaces-delayed";
    coalescer.cancel(terminal_request_id).await;

    assert!(
        coalescer.shards[coalescer.shard_index(terminal_request_id)]
            .entries
            .lock()
            .await
            .contains_key(terminal_request_id),
        "terminal admission must displace a delayed intermediate when the cap is full"
    );
    let retained_delayed = async {
        let mut retained = 0;
        for request_id in delayed_request_ids {
            if coalescer.shards[coalescer.shard_index(request_id)]
                .entries
                .lock()
                .await
                .contains_key(request_id)
            {
                retained += 1;
            }
        }
        retained
    }
    .await;
    assert_eq!(retained_delayed, CAPACITY - 1);
    assert_eq!(coalescer.entry_count.load(Ordering::Acquire), CAPACITY);
    assert_eq!(coalescer.admission.available_permits(), 0);
}

#[tokio::test]
async fn terminal_marker_does_not_evict_active_terminal_marker() {
    let coalescer = LifecycleEventCoalescer::new(1);
    let active_terminal_request_id = "req-active-terminal-marker";
    coalescer.cancel(active_terminal_request_id).await;

    let rejected_terminal_request_id = "req-terminal-marker-rejected-at-capacity";
    coalescer.cancel(rejected_terminal_request_id).await;

    assert!(
        coalescer.shards[coalescer.shard_index(active_terminal_request_id)]
            .entries
            .lock()
            .await
            .contains_key(active_terminal_request_id),
        "an active terminal marker must retain its TTL protection"
    );
    assert!(
        !coalescer.shards[coalescer.shard_index(rejected_terminal_request_id)]
            .entries
            .lock()
            .await
            .contains_key(rejected_terminal_request_id),
        "a new marker must not replace an active terminal marker"
    );
    assert_eq!(coalescer.entry_count.load(Ordering::Acquire), 1);
    assert_eq!(coalescer.admission.available_permits(), 0);
    assert_eq!(coalescer.rejected_total.load(Ordering::Acquire), 1);
}

#[tokio::test]
async fn terminal_event_cancels_delayed_lifecycle_enqueue() {
    let config = UsageRuntimeConfig {
        enabled: true,
        queue_terminal_events: true,
        queue_lifecycle_events: true,
        lifecycle_enqueue_delay_ms: 50,
        stream_key: "usage:events:test:pending-cancel".to_string(),
        consumer_group: "usage_consumers_test_pending_cancel".to_string(),
        consumer_block_ms: 1,
        ..UsageRuntimeConfig::default()
    };
    let queue_runner: Arc<dyn RuntimeQueueStore> =
        Arc::new(RuntimeState::memory(MemoryRuntimeStateConfig::default()));
    let queue = UsageQueue::new(Arc::clone(&queue_runner), config.clone())
        .expect("usage queue should build");
    queue
        .ensure_consumer_group()
        .await
        .expect("consumer group should initialize");
    let store = CloneQueueConfiguredUsageStore {
        records: Arc::new(Mutex::new(Vec::new())),
        queue: queue_runner,
    };
    let runtime = UsageRuntime::new(config).expect("usage runtime should build");
    runtime
        .enqueue_or_write_lifecycle(
            &store,
            UsageEvent::new(
                UsageEventType::Pending,
                "req-lifecycle-cancel",
                UsageEventData {
                    provider_name: "openai".to_string(),
                    model: "gpt-5".to_string(),
                    ..UsageEventData::default()
                },
            ),
        )
        .await;
    runtime
        .record_terminal_event(
            &store,
            UsageEvent::new(
                UsageEventType::Completed,
                "req-lifecycle-cancel",
                UsageEventData {
                    provider_name: "openai".to_string(),
                    model: "gpt-5".to_string(),
                    total_tokens: Some(12),
                    status_code: Some(200),
                    ..UsageEventData::default()
                },
            ),
        )
        .await;

    sleep(Duration::from_millis(80)).await;
    let entries = queue
        .read_group("usage-test-consumer-cancel")
        .await
        .expect("queue read should succeed");
    assert_eq!(entries.len(), 1);
    let event = UsageEvent::from_stream_fields(&entries[0].fields)
        .expect("queued usage event should parse");
    assert_eq!(event.request_id, "req-lifecycle-cancel");
    assert_eq!(event.event_type, UsageEventType::Completed);
}
