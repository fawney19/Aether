use super::*;

#[test]
fn from_env_defaults_to_async_with_sync_full_fallback() {
    let _mode = EnvGuard::unset(super::super::config::MODE_ENV);
    let _full = EnvGuard::unset(super::super::config::QUEUE_FULL_ENV);
    let _db_batch = EnvGuard::unset(super::super::config::DB_BATCH_SIZE_ENV);

    let config = RequestCandidateQueueConfig::from_env();

    assert_eq!(config.mode, super::super::RequestCandidateWriteMode::Async);
    assert_eq!(
        config.full_policy,
        super::super::RequestCandidateQueueFullPolicy::Sync
    );
    assert_eq!(config.db_batch_size, 512);
}

#[test]
fn candidate_background_runtime_threads_are_bounded() {
    assert_eq!(parse_request_candidate_background_runtime_threads(None), 1);
    assert_eq!(
        parse_request_candidate_background_runtime_threads(Some("0")),
        1
    );
    assert_eq!(
        parse_request_candidate_background_runtime_threads(Some("3")),
        3
    );
    assert_eq!(
        parse_request_candidate_background_runtime_threads(Some("999")),
        8
    );
    assert_eq!(
        parse_request_candidate_background_runtime_threads(Some("not-a-number")),
        1
    );
}

#[tokio::test]
async fn candidate_queue_tasks_run_on_dedicated_runtime() {
    let thread_name = spawn_on_request_candidate_background_runtime(async {
        std::thread::current()
            .name()
            .unwrap_or_default()
            .to_string()
    })
    .await
    .expect("candidate background task should complete");

    assert_eq!(thread_name, "aether-candidate-queue");
}

#[test]
fn compact_merges_same_slot_without_losing_terminal_fields() {
    let mut first_success = record("req", 0, 0, RequestCandidateStatus::Success);
    first_success.provider_id = Some("provider-a".to_string());
    first_success.extra_data = Some(serde_json::json!({"first": true}));
    let mut second_success = record("req", 0, 0, RequestCandidateStatus::Success);
    second_success.latency_ms = Some(123);
    second_success.extra_data = Some(serde_json::json!({"second": true}));

    let compacted = compact_records_for_flush(vec![
        record("req", 0, 0, RequestCandidateStatus::Pending),
        first_success,
        record("req", 0, 1, RequestCandidateStatus::Failed),
        second_success,
    ]);

    assert_eq!(compacted.normal.len(), 0);
    assert_eq!(compacted.pending.len(), 1);
    assert_eq!(compacted.streaming.len(), 0);
    assert_eq!(compacted.terminal.len(), 2);
    assert_eq!(
        compacted.pending[0].record.status,
        RequestCandidateStatus::Pending
    );
    assert_eq!(compacted.pending[0].source_count, 1);
    assert_eq!(
        compacted.terminal[0].record.status,
        RequestCandidateStatus::Success
    );
    assert_eq!(compacted.terminal[0].source_count, 2);
    assert_eq!(
        compacted.terminal[0].record.provider_id.as_deref(),
        Some("provider-a")
    );
    assert_eq!(compacted.terminal[0].record.latency_ms, Some(123));
    assert_eq!(
        compacted.terminal[0].record.extra_data,
        Some(serde_json::json!({"first": true, "second": true}))
    );
    assert_eq!(
        compacted.terminal[1].record.status,
        RequestCandidateStatus::Failed
    );
    assert_eq!(compacted.terminal[1].source_count, 1);
}

#[test]
fn compact_splits_lifecycle_stages_in_monotonic_order() {
    let compacted = compact_records_for_flush(vec![
        record("req", 0, 0, RequestCandidateStatus::Success),
        record("req", 0, 0, RequestCandidateStatus::Streaming),
        record("req", 0, 0, RequestCandidateStatus::Unused),
    ]);

    assert_eq!(compacted.normal.len(), 1);
    assert_eq!(compacted.pending.len(), 0);
    assert_eq!(compacted.streaming.len(), 1);
    assert_eq!(compacted.terminal.len(), 1);
    assert_eq!(
        compacted.normal[0].record.status,
        RequestCandidateStatus::Unused
    );
    assert_eq!(compacted.normal[0].source_count, 1);
    assert_eq!(
        compacted.streaming[0].record.status,
        RequestCandidateStatus::Streaming
    );
    assert_eq!(compacted.streaming[0].source_count, 1);
    assert_eq!(
        compacted.terminal[0].record.status,
        RequestCandidateStatus::Success
    );
    assert_eq!(compacted.terminal[0].source_count, 1);
}
