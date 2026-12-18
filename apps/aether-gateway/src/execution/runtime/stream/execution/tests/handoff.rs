use super::*;

struct BlockingStreamingRequestCandidateRepository {
    inner: InMemoryRequestCandidateRepository,
    block_streaming: AtomicBool,
    streaming_started: Notify,
    release_streaming: Notify,
}

impl Default for BlockingStreamingRequestCandidateRepository {
    fn default() -> Self {
        Self {
            inner: InMemoryRequestCandidateRepository::default(),
            block_streaming: AtomicBool::new(true),
            streaming_started: Notify::new(),
            release_streaming: Notify::new(),
        }
    }
}

#[async_trait]
impl RequestCandidateReadRepository for BlockingStreamingRequestCandidateRepository {
    async fn list_by_request_id(
        &self,
        request_id: &str,
    ) -> Result<Vec<StoredRequestCandidate>, DataLayerError> {
        self.inner.list_by_request_id(request_id).await
    }

    async fn list_recent(
        &self,
        limit: usize,
    ) -> Result<Vec<StoredRequestCandidate>, DataLayerError> {
        self.inner.list_recent(limit).await
    }

    async fn list_by_provider_id(
        &self,
        provider_id: &str,
        limit: usize,
    ) -> Result<Vec<StoredRequestCandidate>, DataLayerError> {
        self.inner.list_by_provider_id(provider_id, limit).await
    }

    async fn list_finalized_by_endpoint_ids_since(
        &self,
        endpoint_ids: &[String],
        since_unix_secs: u64,
        limit: usize,
    ) -> Result<Vec<StoredRequestCandidate>, DataLayerError> {
        self.inner
            .list_finalized_by_endpoint_ids_since(endpoint_ids, since_unix_secs, limit)
            .await
    }

    async fn count_finalized_statuses_by_endpoint_ids_since(
        &self,
        endpoint_ids: &[String],
        since_unix_secs: u64,
    ) -> Result<Vec<PublicHealthStatusCount>, DataLayerError> {
        self.inner
            .count_finalized_statuses_by_endpoint_ids_since(endpoint_ids, since_unix_secs)
            .await
    }

    async fn aggregate_finalized_timeline_by_endpoint_ids_since(
        &self,
        endpoint_ids: &[String],
        since_unix_secs: u64,
        until_unix_secs: u64,
        segments: u32,
    ) -> Result<Vec<PublicHealthTimelineBucket>, DataLayerError> {
        self.inner
            .aggregate_finalized_timeline_by_endpoint_ids_since(
                endpoint_ids,
                since_unix_secs,
                until_unix_secs,
                segments,
            )
            .await
    }
}

#[async_trait]
impl RequestCandidateWriteRepository for BlockingStreamingRequestCandidateRepository {
    async fn upsert(
        &self,
        candidate: UpsertRequestCandidateRecord,
    ) -> Result<StoredRequestCandidate, DataLayerError> {
        if candidate.status == RequestCandidateStatus::Streaming
            && self.block_streaming.swap(false, Ordering::AcqRel)
        {
            self.streaming_started.notify_one();
            self.release_streaming.notified().await;
        }
        self.inner.upsert(candidate).await
    }

    async fn delete_created_before(
        &self,
        created_before_unix_secs: u64,
        limit: usize,
    ) -> Result<usize, DataLayerError> {
        self.inner
            .delete_created_before(created_before_unix_secs, limit)
            .await
    }
}

fn stage_metric_count(stage: &str) -> u64 {
    crate::observability::stage_metrics::gateway_stage_metric_samples()
        .into_iter()
        .find(|sample| {
            sample.name == "gateway_stage_latency_count"
                && sample
                    .labels
                    .iter()
                    .any(|label| label.key == "stage" && label.value == stage)
        })
        .map(|sample| sample.value)
        .unwrap_or_default()
}

#[derive(Clone)]
struct BlockingUsageAccess {
    policy_started: Arc<Notify>,
    release_policy: Arc<Notify>,
}

#[async_trait]
impl UsageRecordWriter for BlockingUsageAccess {
    async fn upsert_usage_record(
        &self,
        _record: UpsertUsageRecord,
    ) -> Result<Option<StoredRequestUsageAudit>, DataLayerError> {
        Ok(None)
    }
}

#[async_trait]
impl UsageSettlementWriter for BlockingUsageAccess {
    fn has_usage_settlement_writer(&self) -> bool {
        false
    }

    async fn settle_usage(
        &self,
        _input: UsageSettlementInput,
    ) -> Result<Option<StoredUsageSettlement>, DataLayerError> {
        Ok(None)
    }
}

#[async_trait]
impl UsageBillingEventEnricher for BlockingUsageAccess {
    async fn enrich_usage_event(&self, _event: &mut UsageEvent) -> Result<(), DataLayerError> {
        Ok(())
    }
}

#[async_trait]
impl UsageRuntimeAccess for BlockingUsageAccess {
    fn has_usage_writer(&self) -> bool {
        true
    }

    fn has_usage_worker_queue(&self) -> bool {
        false
    }

    fn usage_worker_queue(&self) -> Option<Arc<dyn aether_runtime_state::RuntimeQueueStore>> {
        None
    }

    fn supports_first_byte_usage_fast_path(&self) -> bool {
        false
    }

    async fn body_capture_policy(&self) -> Result<UsageBodyCapturePolicy, DataLayerError> {
        self.policy_started.notify_one();
        self.release_policy.notified().await;
        Ok(UsageBodyCapturePolicy::default())
    }
}

#[tokio::test]
async fn inline_first_chunk_does_not_wait_for_candidate_streaming_persistence() {
    let request_id = "req-inline-first-chunk-candidate-handoff";
    let request_candidate_repository =
        Arc::new(BlockingStreamingRequestCandidateRepository::default());
    let usage_repository = Arc::new(InMemoryUsageReadRepository::default());
    let state = AppState::new()
        .expect("app state should build")
        .with_data_state_for_tests(
            crate::data::GatewayDataState::with_request_candidate_and_usage_repository_for_tests(
                Arc::clone(&request_candidate_repository),
                Arc::clone(&usage_repository),
            ),
        )
        .with_usage_runtime_for_tests(UsageRuntimeConfig {
            enabled: true,
            ..UsageRuntimeConfig::default()
        });
    let plan = codex_cyber_policy_plan(request_id);
    let lifecycle_seed = aether_usage_runtime::build_lifecycle_usage_seed(&plan, None);
    let request_candidate_status_snapshot =
        crate::dispatch::candidates::runtime::snapshot_local_request_candidate_status(&plan, None);
    let stream_started_at = Instant::now();
    let finalizer = DirectPassthroughFinalizer::new(DirectPassthroughFinalizerCore {
        state,
        trace_id: "trace-inline-first-chunk-candidate-handoff".to_string(),
        report_kind: None,
        report_context: None,
        lifecycle_seed,
        direct_stream_finalize_kind: None,
        stream_started_at,
        stage_trace: RequestStageTrace::from_env(),
        request_diagnostics: None,
        request_id_for_log: request_id.to_string(),
        candidate_id: plan.candidate_id.clone(),
        request_candidate_status_snapshot,
        deferred_request_candidate_status_record: None,
        candidate_started_unix_secs: crate::infrastructure::clock::current_unix_ms(),
        status_code: 200,
        headers: BTreeMap::new(),
        stream_usage_report_context: None,
        stream_usage_observer: None,
        stream_usage_observer_buffered: StreamUsageObservationBuffer::new(
            DEFAULT_USAGE_RESPONSE_BODY_CAPTURE_LIMIT_BYTES,
        ),
        provider_error_inspection: ProviderStreamErrorInspection::default(),
        max_stream_body_buffer_bytes: DEFAULT_USAGE_RESPONSE_BODY_CAPTURE_LIMIT_BYTES,
        provider_buffered_body: StreamBodyCapture::default(),
        buffered_body: StreamBodyCapture::default(),
        provider_body_truncated: false,
        client_body_truncated: false,
        client_stream_completion_tracker: ClientVisibleStreamCompletionTracker::default(),
        requires_anthropic_message_stop: false,
        client_visible_stream_completed: false,
        usage_stream_telemetry: Some(ExecutionTelemetry {
            ttfb_ms: Some(7),
            elapsed_ms: Some(7),
            upstream_bytes: Some(2),
        }),
        telemetry: None,
        provider_stream_bytes: 2,
        client_stream_bytes: 0,
        last_client_chunk_elapsed_ms: 0,
        pending_recorded: false,
        stream_started_recorded: false,
        terminal_failure: None,
        _provider_pool_in_flight_guard: None,
        _upstream_target_permit: None,
        plan,
    });
    let mut body_state = DirectPassthroughInlineBodyState {
        finalizer: Some(finalizer),
        upstream: None,
        upstream_control_filter: None,
        upstream_started_at: stream_started_at,
        stream_first_byte_timeout: None,
        stream_idle_timeout: None,
        observed_first_body_poll: true,
        observed_first_client_yield: false,
        upstream_done: false,
        control_filter_flushed: false,
        terminal_error_sent: false,
        finalized: false,
    };
    let first_yield_count = stage_metric_count("stream_first_client_yield");

    body_state.prepare_client_chunk_yield(&Bytes::from_static(b"hi"));

    assert!(body_state.observed_first_client_yield);
    assert!(
        stage_metric_count("stream_first_client_yield") > first_yield_count,
        "the first-yield metric must be recorded before candidate persistence completes"
    );
    tokio::time::timeout(
        Duration::from_secs(1),
        request_candidate_repository.streaming_started.notified(),
    )
    .await
    .expect("candidate streaming persistence should be handed off");
    assert!(
        request_candidate_repository
            .list_by_request_id(request_id)
            .await
            .expect("candidate read should succeed")
            .is_empty(),
        "the first chunk must return while candidate persistence is still blocked"
    );

    let live_usage = tokio::time::timeout(Duration::from_secs(2), async {
        loop {
            if let Some(usage) = usage_repository
                .find_by_request_id(request_id)
                .await
                .expect("usage read should succeed")
            {
                if usage.status == "streaming" {
                    break usage;
                }
            }
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("ordered usage lifecycle should reach streaming independently");
    assert_eq!(live_usage.billing_status, "pending");
    assert_eq!(live_usage.first_byte_time_ms, Some(7));

    request_candidate_repository.release_streaming.notify_one();
    let candidate = tokio::time::timeout(Duration::from_secs(1), async {
        loop {
            if let Some(candidate) = request_candidate_repository
                .list_by_request_id(request_id)
                .await
                .expect("candidate read should succeed")
                .into_iter()
                .next()
            {
                break candidate;
            }
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("candidate handoff should finish after release");
    assert_eq!(candidate.status, RequestCandidateStatus::Streaming);

    if let Some(mut finalizer) = body_state.finalizer.take() {
        finalizer.core.take();
    }
}

#[tokio::test]
async fn frame_stream_records_deferred_pending_before_waiting_for_headers() {
    let request_id = "req-frame-stream-deferred-pending";
    let usage_repository = Arc::new(InMemoryUsageReadRepository::default());
    let state = AppState::new()
        .expect("app state should build")
        .with_data_state_for_tests(
            crate::data::GatewayDataState::with_usage_repository_for_tests(Arc::clone(
                &usage_repository,
            )),
        )
        .with_usage_runtime_for_tests(UsageRuntimeConfig {
            enabled: true,
            ..UsageRuntimeConfig::default()
        });
    let plan = codex_cyber_policy_plan(request_id);
    let release_headers = Arc::new(Notify::new());
    let release_headers_for_stream = Arc::clone(&release_headers);
    let frame_stream = stream! {
        release_headers_for_stream.notified().await;
        yield Ok::<Bytes, std::io::Error>(ndjson_frame(StreamFrame {
            frame_type: StreamFrameType::Headers,
            payload: StreamFramePayload::Headers {
                status_code: 200,
                headers: BTreeMap::from([(
                    "content-type".to_string(),
                    "text/event-stream".to_string(),
                )]),
                response_observation: None,
            },
        }));
    }
    .boxed();
    let state_for_execution = state.clone();
    let execution = tokio::spawn(async move {
        execute_stream_from_frame_stream(
            &state_for_execution,
            plan,
            "trace-frame-stream-deferred-pending",
            &test_decision(),
            "openai_responses_stream",
            None,
            Some(json!({
                "provider_api_format": "openai:responses",
                "client_api_format": "openai:responses",
            })),
            crate::infrastructure::clock::current_unix_ms(),
            Instant::now(),
            RequestStageTrace::from_env(),
            false,
            frame_stream,
            None,
        )
        .await
    });

    let pending = tokio::time::timeout(Duration::from_secs(1), async {
        loop {
            if let Some(usage) = usage_repository
                .find_by_request_id(request_id)
                .await
                .expect("usage should read")
            {
                break usage;
            }
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("deferred pending usage should be recorded before headers");

    assert_eq!(pending.status, "pending");
    assert_eq!(pending.billing_status, "pending");
    assert!(
        !execution.is_finished(),
        "frame execution should still be waiting for upstream headers"
    );

    execution.abort();
    let _ = execution.await;
}

#[tokio::test]
async fn sync_terminal_handoff_survives_cancellation_during_admission_backpressure() {
    let blocker_request_id = "req-sync-terminal-admission-blocker";
    let target_request_id = "req-sync-terminal-handoff-cancelled";
    let usage_repository = Arc::new(InMemoryUsageReadRepository::default());
    let state = AppState::new()
        .expect("app state should build")
        .with_data_state_for_tests(
            crate::data::GatewayDataState::with_usage_repository_for_tests(Arc::clone(
                &usage_repository,
            )),
        )
        .with_usage_runtime_for_tests(UsageRuntimeConfig {
            enabled: true,
            terminal_submission_max_in_flight: 1,
            ..UsageRuntimeConfig::default()
        });
    let policy_started = Arc::new(Notify::new());
    let release_policy = Arc::new(Notify::new());
    let blocker = BlockingUsageAccess {
        policy_started: Arc::clone(&policy_started),
        release_policy: Arc::clone(&release_policy),
    };

    state
        .usage_runtime
        .submit_terminal_event(
            &blocker,
            UsageEvent::new(
                UsageEventType::Completed,
                blocker_request_id,
                UsageEventData {
                    provider_name: "test".to_string(),
                    model: "test-model".to_string(),
                    status_code: Some(200),
                    ..UsageEventData::default()
                },
            ),
        )
        .await;
    tokio::time::timeout(Duration::from_secs(1), policy_started.notified())
        .await
        .expect("first terminal submission should be blocked in body policy");

    let plan = codex_cyber_policy_plan(target_request_id);
    let payload = build_stream_sync_payload(
        "trace-sync-terminal-handoff-cancelled",
        "openai_responses_stream".to_string(),
        Some(json!({
            "request_id": target_request_id,
            "provider_api_format": "openai:responses",
            "client_api_format": "openai:responses"
        })),
        500,
        BTreeMap::new(),
        Some(json!({"error": "synthetic terminal failure"})),
        None,
        None,
    );
    let state_for_handoff = state.clone();
    let child_started = Arc::new(Notify::new());
    let release_child = Arc::new(Notify::new());
    let child_started_for_handoff = Arc::clone(&child_started);
    let release_child_for_handoff = Arc::clone(&release_child);
    let handoff = tokio::spawn(async move {
        record_sync_terminal_usage_with_handoff_after_spawn(
            &state_for_handoff,
            &plan,
            payload.report_context.as_ref(),
            &payload,
            async move {
                child_started_for_handoff.notify_one();
                release_child_for_handoff.notified().await;
            },
        )
        .await;
    });
    tokio::time::timeout(Duration::from_secs(1), child_started.notified())
        .await
        .expect("detached terminal child should start before cancellation");

    handoff.abort();
    if let Err(err) = handoff.await {
        assert!(err.is_cancelled(), "terminal handoff task should not panic");
    }
    release_child.notify_one();
    tokio::time::timeout(Duration::from_secs(1), async {
        loop {
            if state
                .usage_runtime
                .metrics_snapshot()
                .terminal_submission_pending
                >= 2
            {
                break;
            }
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("second terminal submission should reach the ordered backlog");

    release_policy.notify_one();
    tokio::time::timeout(Duration::from_secs(2), async {
        loop {
            if state
                .usage_runtime
                .metrics_snapshot()
                .terminal_submission_pending
                == 0
                && state
                    .usage_runtime
                    .metrics_snapshot()
                    .lifecycle_submission_pending
                    == 0
            {
                break;
            }
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("detached terminal handoff should release admission");

    let record = tokio::time::timeout(Duration::from_secs(2), async {
        loop {
            if let Some(record) = usage_repository
                .find_by_request_id(target_request_id)
                .await
                .expect("usage repository read should succeed")
            {
                break record;
            }
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("detached terminal handoff should persist the target row");
    assert_eq!(record.status, "failed");
    assert_eq!(record.billing_status, "void");
}
