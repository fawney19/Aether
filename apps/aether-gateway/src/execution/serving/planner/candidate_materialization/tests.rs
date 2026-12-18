use std::collections::VecDeque;
use std::sync::Arc;

use aether_data_contracts::repository::candidates::RequestCandidateStatus;
use aether_data_runtime::repository::auth::InMemoryAuthApiKeySnapshotRepository;
use aether_data_runtime::repository::auth::StoredAuthApiKeySnapshot;
use aether_data_runtime::repository::candidate_selection::InMemoryMinimalCandidateSelectionReadRepository;
use aether_data_runtime::repository::candidates::InMemoryRequestCandidateRepository;
use aether_data_runtime::repository::provider_catalog::InMemoryProviderCatalogReadRepository;
use aether_provider_transport::snapshot::{
    GatewayProviderTransportEndpoint, GatewayProviderTransportKey, GatewayProviderTransportProvider,
};
use aether_scheduling_selection::{
    build_scheduler_affinity_cache_key_for_api_key_id, SchedulerMinimalCandidateSelectionCandidate,
    SchedulerPriorityMode, SchedulerRankingMode, SchedulerRankingOutcome,
};
use serde_json::json;

use super::*;
use crate::data::GatewayDataState;
use crate::dispatch::scheduler::affinity::SCHEDULER_AFFINITY_TTL;
use crate::execution::orchestration::LocalExecutionCandidateMetadata;

fn sample_candidate(key_id: &str) -> SchedulerMinimalCandidateSelectionCandidate {
    SchedulerMinimalCandidateSelectionCandidate {
        provider_id: "provider-1".to_string(),
        provider_name: "provider-1".to_string(),
        provider_type: "codex".to_string(),
        provider_priority: 10,
        endpoint_id: "endpoint-1".to_string(),
        endpoint_api_format: "openai:chat".to_string(),
        key_id: key_id.to_string(),
        key_name: key_id.to_string(),
        key_auth_type: "api_key".to_string(),
        key_internal_priority: 10,
        key_global_priority_for_format: Some(10),
        key_capabilities: None,
        model_id: "model-1".to_string(),
        global_model_id: "global-model-1".to_string(),
        global_model_name: "gpt-5".to_string(),
        selected_provider_model_name: "gpt-5".to_string(),
        supports_streaming: true,
        mapping_matched_model: None,
    }
}

fn sample_transport(
    key_id: &str,
    provider_config: Option<serde_json::Value>,
) -> Arc<crate::execution::serving::GatewayProviderTransportSnapshot> {
    Arc::new(
        crate::execution::serving::GatewayProviderTransportSnapshot {
            provider: GatewayProviderTransportProvider {
                id: "provider-1".to_string(),
                name: "provider-1".to_string(),
                provider_type: "codex".to_string(),
                website: None,
                is_active: true,
                keep_priority_on_conversion: false,
                enable_format_conversion: false,
                concurrent_limit: None,
                max_retries: None,
                proxy: None,
                request_timeout_secs: None,
                stream_first_byte_timeout_secs: None,
                config: provider_config,
            },
            endpoint: GatewayProviderTransportEndpoint {
                id: "endpoint-1".to_string(),
                provider_id: "provider-1".to_string(),
                api_format: "openai:chat".to_string(),
                api_family: Some("openai".to_string()),
                endpoint_kind: Some("chat".to_string()),
                is_active: true,
                base_url: "https://example.com".to_string(),
                header_rules: None,
                body_rules: None,
                max_retries: None,
                custom_path: None,
                config: None,
                format_acceptance_config: None,
                proxy: None,
            },
            key: GatewayProviderTransportKey {
                id: key_id.to_string(),
                provider_id: "provider-1".to_string(),
                name: key_id.to_string(),
                auth_type: "api_key".to_string(),
                is_active: true,
                api_formats: Some(vec!["openai:chat".to_string()]),
                auth_type_by_format: None,
                allow_auth_channel_mismatch_formats: None,

                allowed_models: None,
                capabilities: None,
                rate_multipliers: None,
                global_priority_by_format: None,
                expires_at_unix_secs: None,
                proxy: None,
                fingerprint: None,
                upstream_metadata: None,
                decrypted_api_key: "secret".to_string(),
                decrypted_auth_config: None,
            },
        },
    )
}

fn sample_eligible(key_id: &str, pool_key_index: Option<u32>) -> EligibleLocalExecutionCandidate {
    EligibleLocalExecutionCandidate {
        kind: LocalExecutionCandidateKind::SingleKey,
        candidate: sample_candidate(key_id),
        transport: sample_transport(
            key_id,
            pool_key_index.map(|_| json!({ "pool_advanced": {} })),
        ),
        provider_api_format: "openai:chat".to_string(),
        orchestration: LocalExecutionCandidateMetadata {
            candidate_group_id: pool_key_index.map(|_| "pool-group".to_string()),
            pool_key_index,
            pool_key_lease: None,
            scheduler_affinity_epoch: None,
            // These tests cover persistence shape, not same-key retries.
            sticky_key_attempts: Some(1),
        },
        ranking: None,
    }
}

fn sample_auth_snapshot() -> GatewayAuthApiKeySnapshot {
    GatewayAuthApiKeySnapshot::from_stored(
        StoredAuthApiKeySnapshot::new(
            "user-1".to_string(),
            "alice".to_string(),
            Some("alice@example.com".to_string()),
            "user".to_string(),
            "local".to_string(),
            true,
            false,
            None,
            None,
            None,
            "api-key-1".to_string(),
            Some("default".to_string()),
            true,
            false,
            false,
            Some(60),
            Some(5),
            Some(4_102_444_800),
            None,
            None,
            None,
        )
        .expect("stored auth snapshot should build"),
        0,
    )
}

fn no_extra_data(_: &EligibleLocalExecutionCandidate) -> Option<Value> {
    None
}

fn identity_skipped_candidate(
    candidate: SkippedLocalExecutionCandidate,
) -> SkippedLocalExecutionCandidate {
    candidate
}

#[tokio::test]
async fn auth_concurrency_wait_paged_scan_retries_once_at_original_deadline() {
    let now = current_unix_ms();
    let active = serde_json::from_value(json!({
        "id": "active-candidate",
        "request_id": "active-request",
        "api_key_id": "api-key-1",
        "candidate_index": 0,
        "retry_index": 0,
        "status": "pending",
        "is_cached": false,
        "created_at_unix_ms": now,
        "started_at_unix_ms": now
    }))
    .expect("active candidate should build");
    let repository = Arc::new(InMemoryRequestCandidateRepository::seed([active]));
    let app = AppState::new()
        .expect("state should build")
        .with_data_state_for_tests(
            GatewayDataState::with_request_candidate_repository_for_tests(repository),
        );
    let mut auth_snapshot = sample_auth_snapshot();
    auth_snapshot.api_key_concurrent_limit = Some(1);
    let page_cursor = LocalCandidatePreselectionPageCursor::new(
        PlannerAppState::new(&app),
        &crate::state::system_features::ModelDirectivePolicySnapshot::default(),
        "openai:chat",
        "gpt-5",
        None,
        true,
        None,
        &auth_snapshot,
        None,
        None,
        None,
        false,
        LocalCandidatePreselectionKeyMode::ProviderEndpointKeyModel,
        true,
        Some("trace-auth-wait"),
    )
    .await;
    let mut cursor = RequestedModelAttemptPageCursor {
        state: PlannerAppState::new(&app),
        trace_id: "trace-auth-wait".to_string(),
        client_api_format: "openai:chat".to_string(),
        requested_model: "gpt-5".to_string(),
        auth_snapshot,
        client_session_affinity: None,
        required_capabilities: None,
        routing_policy: None,
        sticky_session_token: None,
        request_auth_channel: None,
        skipped_user_id: "user-1".to_string(),
        skipped_api_key_id: "api-key-1".to_string(),
        skipped_required_capabilities: None,
        skipped_error_context: "test auth wait",
        record_runtime_miss_diagnostic: false,
        resolution_mode: LocalCandidateResolutionMode::Standard,
        decorate_skipped_candidate: Arc::new(identity_skipped_candidate),
        page_cursor,
        pending_items: VecDeque::new(),
        skipped_provider_ids: BTreeSet::new(),
        skipped_endpoint_ids: BTreeSet::new(),
        skipped_credential_ids: BTreeSet::new(),
        candidate_count: 0,
        next_candidate_index: 0,
        remembered_affinity: false,
        scheduler_cache_affinity_enabled: false,
        auth_api_key_concurrency_wait_deadline: None,
        deferred_error: None,
    };

    let started = Instant::now();
    let mut scan_restarts = 0;
    while cursor
        .wait_for_auth_api_key_concurrency_retry()
        .await
        .expect("auth wait should succeed")
    {
        scan_restarts += 1;
    }
    assert_eq!(
        scan_restarts, 1,
        "blocked polls must not restart page scans"
    );
    assert!(started.elapsed() >= AUTH_API_KEY_CONCURRENCY_WAIT_BUDGET);
    let original_deadline = cursor.auth_api_key_concurrency_wait_deadline;
    assert!(!cursor
        .wait_for_auth_api_key_concurrency_retry()
        .await
        .expect("expired auth wait should succeed"));
    assert_eq!(
        cursor.auth_api_key_concurrency_wait_deadline,
        original_deadline
    );
}

#[tokio::test]
async fn pool_group_keys_are_not_persisted_as_available_before_attempt() {
    let repository = Arc::new(InMemoryRequestCandidateRepository::default());
    let app = AppState::new()
        .expect("state should build")
        .with_data_state_for_tests(
            GatewayDataState::with_request_candidate_repository_for_tests(Arc::clone(&repository)),
        )
        .without_request_candidate_queue_for_tests();

    let attempts = persist_available_local_execution_candidates(
        PlannerAppState::new(&app),
        "trace-pool-lazy",
        "user-1",
        "api-key-1",
        None,
        vec![
            sample_eligible("pool-key", Some(0)),
            sample_eligible("pool-key-internal", Some(1)),
            sample_eligible("normal-key", None),
        ],
        "persist should not fail",
        |_| None,
    )
    .await;

    assert_eq!(attempts.len(), 3);
    let stored = app
        .read_request_candidates_by_request_id("trace-pool-lazy")
        .await
        .expect("request candidates should read");
    assert_eq!(stored.len(), 1);
    assert_eq!(stored[0].key_id.as_deref(), Some("normal-key"));
    assert_eq!(stored[0].candidate_index, 2);
    assert!(stored[0]
        .extra_data
        .as_ref()
        .and_then(|value| value.get("dispatch_ref"))
        .is_none());
}

#[test]
fn materialization_port_ignores_scheduler_affinity_when_cache_affinity_disabled() {
    let app = AppState::new().expect("state should build");
    let auth_snapshot = sample_auth_snapshot();
    let port = GatewayLocalCandidateMaterializationPort {
        state: PlannerAppState::new(&app),
        trace_id: "trace-affinity-disabled",
        client_api_format: "openai:chat",
        requested_model: Some("gpt-5"),
        auth_snapshot: Some(&auth_snapshot),
        client_session_affinity: None,
        required_capabilities: None,
        routing_policy: None,
        sticky_session_token: None,
        request_auth_channel: None,
        persistence_policy: LocalCandidatePersistencePolicy {
            available: LocalAvailableCandidatePersistenceContext {
                user_id: "user-1",
                api_key_id: "api-key-1",
                required_capabilities: None,
                error_context: "test available",
            },
            skipped: LocalSkippedCandidatePersistenceContext {
                user_id: "user-1",
                api_key_id: "api-key-1",
                required_capabilities: None,
                error_context: "test skipped",
                record_runtime_miss_diagnostic: false,
            },
        },
        resolution_mode: LocalCandidateResolutionMode::Standard,
        scheduler_cache_affinity_enabled: false,
        build_available_extra_data: no_extra_data,
        decorate_skipped_candidate: identity_skipped_candidate,
    };
    let candidate = sample_eligible("key-a", None);
    let cache_key =
        build_scheduler_affinity_cache_key_for_api_key_id("api-key-1", "openai:chat", "gpt-5")
            .expect("scheduler affinity cache key should build");

    aether_ai_serving::AiCandidateMaterializationPort::remember_first_candidate_affinity(
        &port,
        &[candidate],
    );

    assert!(app
        .read_scheduler_affinity_target(cache_key.as_str(), SCHEDULER_AFFINITY_TTL)
        .is_none());
}

#[tokio::test]
async fn resolved_candidate_page_cache_requires_fixed_order_or_explicit_affinity() {
    let app = AppState::new().expect("state should build");
    let auth_snapshot = sample_auth_snapshot();
    let model_directive_policy =
        crate::state::system_features::ModelDirectivePolicySnapshot::default();
    let mut page_cursor = LocalCandidatePreselectionPageCursor::new(
        PlannerAppState::new(&app),
        &model_directive_policy,
        "openai:chat",
        "gpt-5",
        None,
        true,
        None,
        &auth_snapshot,
        None,
        None,
        None,
        false,
        LocalCandidatePreselectionKeyMode::ProviderEndpointKeyModel,
        true,
        Some("trace-no-session-affinity"),
    )
    .await;
    page_cursor.mark_priority_page_emitted_for_tests();
    let cursor = RequestedModelAttemptPageCursor {
        state: PlannerAppState::new(&app),
        trace_id: "trace-no-session-affinity".to_string(),
        client_api_format: "openai:chat".to_string(),
        requested_model: "gpt-5".to_string(),
        auth_snapshot: auth_snapshot.clone(),
        client_session_affinity: None,
        required_capabilities: None,
        routing_policy: None,
        sticky_session_token: None,
        request_auth_channel: None,
        skipped_user_id: "user-1".to_string(),
        skipped_api_key_id: "api-key-1".to_string(),
        skipped_required_capabilities: None,
        skipped_error_context: "test skipped",
        record_runtime_miss_diagnostic: false,
        resolution_mode: LocalCandidateResolutionMode::Standard,
        decorate_skipped_candidate: Arc::new(identity_skipped_candidate),
        page_cursor,
        pending_items: VecDeque::new(),
        skipped_provider_ids: BTreeSet::new(),
        skipped_endpoint_ids: BTreeSet::new(),
        skipped_credential_ids: BTreeSet::new(),
        candidate_count: 0,
        next_candidate_index: 0,
        remembered_affinity: false,
        scheduler_cache_affinity_enabled: false,
        auth_api_key_concurrency_wait_deadline: None,
        deferred_error: None,
    };

    assert!(!should_cache_resolved_candidate_page(&cursor));

    let sticky_cursor = RequestedModelAttemptPageCursor {
        sticky_session_token: Some("sticky-token".to_string()),
        ..cursor
    };

    assert!(!should_cache_resolved_candidate_page(&sticky_cursor));

    let mut page_cursor = LocalCandidatePreselectionPageCursor::new(
        PlannerAppState::new(&app),
        &model_directive_policy,
        "openai:chat",
        "gpt-5",
        None,
        true,
        None,
        &auth_snapshot,
        None,
        Some(&ClientSessionAffinity::from_session_key("chat-session-1")),
        None,
        false,
        LocalCandidatePreselectionKeyMode::ProviderEndpointKeyModel,
        true,
        Some("trace-session-affinity"),
    )
    .await;
    page_cursor.mark_priority_page_emitted_for_tests();
    let cursor = RequestedModelAttemptPageCursor {
        client_session_affinity: Some(ClientSessionAffinity::from_session_key("chat-session-1")),
        page_cursor,
        sticky_session_token: None,
        ..sticky_cursor
    };

    assert!(should_cache_resolved_candidate_page(&cursor));

    let fixed_order_app = AppState::new().expect("state should build");
    let fixed_order_policy = ResolvedRoutingPolicy {
        billing_multiplier: 1.0,
        group_name: None,
        group_id: Some("routing-group-fixed-order".to_string()),
        group_version: Some(1),
        selection_source: "test".to_string(),
        requested_model: "gpt-5".to_string(),
        resolved_model: "gpt-5".to_string(),
        priority_mode: aether_scheduling_routing::RoutingSetPriorityMode::Provider,
        scheduling_mode: aether_scheduling_routing::RoutingSchedulingMode::FixedOrder,
        keep_priority_on_conversion: false,
        sticky_key_attempts: aether_scheduling_routing::DEFAULT_STICKY_KEY_ATTEMPTS,
        execution_policy: Default::default(),
        ranking_overlay: Default::default(),
        mutation_plan: Default::default(),
        pool_policy_overrides: Default::default(),
        matched_rules: Vec::new(),
    };
    let mut page_cursor = LocalCandidatePreselectionPageCursor::new(
        PlannerAppState::new(&fixed_order_app),
        &model_directive_policy,
        "openai:chat",
        "gpt-5",
        None,
        true,
        None,
        &auth_snapshot,
        Some(&fixed_order_policy),
        None,
        None,
        false,
        LocalCandidatePreselectionKeyMode::ProviderEndpointKeyModel,
        true,
        Some("trace-fixed-order"),
    )
    .await;
    page_cursor.mark_priority_page_emitted_for_tests();
    let cursor = RequestedModelAttemptPageCursor {
        state: PlannerAppState::new(&fixed_order_app),
        trace_id: "trace-fixed-order".to_string(),
        client_api_format: "openai:chat".to_string(),
        requested_model: "gpt-5".to_string(),
        auth_snapshot,
        client_session_affinity: None,
        required_capabilities: None,
        routing_policy: Some(fixed_order_policy),
        sticky_session_token: None,
        request_auth_channel: None,
        skipped_user_id: "user-1".to_string(),
        skipped_api_key_id: "api-key-1".to_string(),
        skipped_required_capabilities: None,
        skipped_error_context: "test skipped",
        record_runtime_miss_diagnostic: false,
        resolution_mode: LocalCandidateResolutionMode::Standard,
        decorate_skipped_candidate: Arc::new(identity_skipped_candidate),
        page_cursor,
        pending_items: VecDeque::new(),
        skipped_provider_ids: BTreeSet::new(),
        skipped_endpoint_ids: BTreeSet::new(),
        skipped_credential_ids: BTreeSet::new(),
        candidate_count: 0,
        next_candidate_index: 0,
        remembered_affinity: false,
        scheduler_cache_affinity_enabled: false,
        auth_api_key_concurrency_wait_deadline: None,
        deferred_error: None,
    };

    assert!(should_cache_resolved_candidate_page(&cursor));
}

#[tokio::test]
async fn logical_materialization_does_not_persist_pool_group_representative() {
    let request_candidate_repository = Arc::new(InMemoryRequestCandidateRepository::default());
    let app = AppState::new()
            .expect("state should build")
            .with_data_state_for_tests(
                GatewayDataState::with_auth_candidate_selection_provider_catalog_and_request_candidate_repository_for_tests(
                    Arc::new(InMemoryAuthApiKeySnapshotRepository::default()),
                    Arc::new(InMemoryMinimalCandidateSelectionReadRepository::default()),
                    Arc::new(InMemoryProviderCatalogReadRepository::seed(
                        Vec::new(),
                        Vec::new(),
                        Vec::new(),
                    )),
                    Arc::clone(&request_candidate_repository),
                    "test-encryption-key",
                ),
            )
            .without_request_candidate_queue_for_tests();
    let mut pool_group = sample_eligible("pool-group", None);
    pool_group.kind = LocalExecutionCandidateKind::PoolGroup;
    pool_group.transport = sample_transport(
        "pool-group",
        Some(json!({ "pool_advanced": { "scheduling_presets": [] } })),
    );

    let attempts = materialize_logical_local_execution_candidate_attempts(
        PlannerAppState::new(&app),
        "trace-logical-pool",
        LocalAvailableCandidatePersistenceContext {
            user_id: "user-1",
            api_key_id: "api-key-1",
            required_capabilities: None,
            error_context: "persist should not fail",
        },
        false,
        vec![pool_group, sample_eligible("normal-key", None)],
        None,
        "openai:chat",
        None,
        Some("gpt-5"),
        None,
        &|_| None,
    )
    .await;

    assert_eq!(attempts.len(), 1);
    assert_eq!(attempts[0].candidate_index, 1);
    assert_eq!(attempts[0].eligible.candidate.key_id, "normal-key");

    let stored = app
        .read_request_candidates_by_request_id("trace-logical-pool")
        .await
        .expect("request candidates should read");
    assert_eq!(stored.len(), 2);
    assert_eq!(stored[0].key_id.as_deref(), Some("pool-group"));
    assert_eq!(stored[0].status, RequestCandidateStatus::Skipped);
    assert_eq!(
        stored[0].skip_reason.as_deref(),
        Some("pool_group_exhausted")
    );
    assert_eq!(stored[0].candidate_index, 0);
    assert_eq!(
        stored[0]
            .extra_data
            .as_ref()
            .and_then(|value| value.get("pool_group_exhaustion"))
            .and_then(|value| value.get("scanned_keys")),
        Some(&json!(0))
    );
    assert_eq!(stored[1].key_id.as_deref(), Some("normal-key"));
    assert_eq!(stored[1].candidate_index, 1);
    assert!(stored[1]
        .extra_data
        .as_ref()
        .and_then(|value| value.get("dispatch_ref"))
        .is_none());
}

#[test]
fn pool_key_attempts_use_distinct_effective_retry_indices() {
    let first = build_unpersisted_local_execution_candidate_attempts(
        sample_eligible("pool-key-1", Some(0)),
        0,
    )
    .pop_front()
    .expect("first pool key attempt");
    let second = build_unpersisted_local_execution_candidate_attempts(
        sample_eligible("pool-key-2", Some(1)),
        0,
    )
    .pop_front()
    .expect("second pool key attempt");

    assert_eq!(first.retry_index, 0);
    assert_eq!(second.retry_index, 100);
    assert_eq!(first.attempt_identity().retry_index, 0);
    assert_eq!(second.attempt_identity().retry_index, 100);
    assert_eq!(first.attempt_identity().pool_key_index, Some(0));
    assert_eq!(second.attempt_identity().pool_key_index, Some(1));
}

#[tokio::test]
async fn available_candidates_persist_ranking_metadata_in_extra_data() {
    let repository = Arc::new(InMemoryRequestCandidateRepository::default());
    let app = AppState::new()
        .expect("state should build")
        .with_data_state_for_tests(
            GatewayDataState::with_request_candidate_repository_for_tests(Arc::clone(&repository)),
        )
        .without_request_candidate_queue_for_tests();
    let mut eligible = sample_eligible("ranked-key", None);
    eligible.ranking = Some(SchedulerRankingOutcome {
        original_index: 1,
        ranking_index: 0,
        priority_mode: SchedulerPriorityMode::Provider,
        ranking_mode: SchedulerRankingMode::CacheAffinity,
        priority_slot: 7,
        promoted_by: Some("cached_affinity"),
        demoted_by: Some("cross_format"),
    });

    persist_available_local_execution_candidates(
        PlannerAppState::new(&app),
        "trace-ranking-extra-data",
        "user-1",
        "api-key-1",
        None,
        vec![eligible],
        "persist should not fail",
        |_| Some(json!({ "existing": "value" })),
    )
    .await;

    let stored = app
        .read_request_candidates_by_request_id("trace-ranking-extra-data")
        .await
        .expect("request candidates should read");
    assert_eq!(stored.len(), 1);
    let extra_data = stored[0]
        .extra_data
        .as_ref()
        .and_then(serde_json::Value::as_object)
        .expect("ranking metadata should persist as object extra data");
    assert!(extra_data.get("existing").is_none());
    assert_eq!(
        extra_data.get("ranking_mode"),
        Some(&json!("CacheAffinity"))
    );
    assert_eq!(extra_data.get("priority_mode"), Some(&json!("Provider")));
    assert_eq!(extra_data.get("ranking_index"), Some(&json!(0)));
    assert_eq!(extra_data.get("priority_slot"), Some(&json!(7)));
    assert_eq!(
        extra_data.get("promoted_by"),
        Some(&json!("cached_affinity"))
    );
    assert_eq!(extra_data.get("demoted_by"), Some(&json!("cross_format")));
    assert!(extra_data.get("dispatch_ref").is_none());
}

#[tokio::test]
async fn dynamic_attempt_source_does_not_drain_unexecuted_single_keys() {
    let mut source = LocalExecutionCandidateAttemptSource {
        items: VecDeque::from([LocalExecutionCandidateAttemptSourceItem::Static {
            attempts: dispatch_sequence_from_attempts(
                build_unpersisted_local_execution_candidate_attempts(
                    sample_eligible("normal-key", None),
                    0,
                )
                .into(),
            ),
        }]),
        skipped_provider_ids: BTreeSet::new(),
        skipped_endpoint_ids: BTreeSet::new(),
        skipped_credential_ids: BTreeSet::new(),
    };

    let first = source
        .next_attempt()
        .await
        .expect("first attempt read should succeed")
        .expect("first attempt should be available");
    assert_eq!(first.eligible.candidate.key_id, "normal-key");

    let remaining = source.drain_static_attempts();
    assert!(remaining.is_empty());
    assert!(source
        .next_attempt()
        .await
        .expect("remaining attempt read should succeed")
        .is_none());
}

#[tokio::test]
async fn dynamic_attempt_source_skips_credentials_and_endpoints_across_static_candidates() {
    let key_a = sample_eligible("key-a", None);
    let key_b = sample_eligible("key-b", None);
    let mut key_c = sample_eligible("key-c", None);
    key_c.candidate.endpoint_id = "endpoint-2".to_string();
    Arc::make_mut(&mut key_c.transport).endpoint.id = "endpoint-2".to_string();

    let static_item =
        |candidate, candidate_index| LocalExecutionCandidateAttemptSourceItem::Static {
            attempts: dispatch_sequence_from_attempts(
                build_unpersisted_local_execution_candidate_attempts(candidate, candidate_index)
                    .into(),
            ),
        };
    let mut source = LocalExecutionCandidateAttemptSource {
        items: VecDeque::from([
            static_item(key_a, 0),
            static_item(key_b, 1),
            static_item(key_c, 2),
        ]),
        skipped_provider_ids: BTreeSet::new(),
        skipped_endpoint_ids: BTreeSet::new(),
        skipped_credential_ids: BTreeSet::new(),
    };

    source.skip_credential("key-a");
    let key_b_attempt = source
        .next_attempt()
        .await
        .expect("candidate source should succeed")
        .expect("a different credential should remain");
    assert_eq!(key_b_attempt.eligible.candidate.key_id, "key-b");

    source.skip_endpoint("endpoint-1");
    let endpoint_2_attempt = source
        .next_attempt()
        .await
        .expect("candidate source should succeed")
        .expect("a different endpoint should remain");
    assert_eq!(endpoint_2_attempt.eligible.candidate.key_id, "key-c");
    assert_eq!(
        endpoint_2_attempt.eligible.candidate.endpoint_id,
        "endpoint-2"
    );
}

#[tokio::test]
async fn dynamic_attempt_source_filters_skipped_pool_pending_credential() {
    let app = AppState::new().expect("state should build");
    let mut pool_group = sample_eligible("pool-group", None);
    pool_group.kind = LocalExecutionCandidateKind::PoolGroup;
    pool_group.transport = sample_transport("pool-group", Some(json!({ "pool_advanced": {} })));
    let pool_cursor = PoolKeyCursor::new(
        PlannerAppState::new(&app),
        pool_group,
        None,
        Some("gpt-5"),
        None,
    );
    let pool_key_attempts = dispatch_sequence_from_attempts(
        build_unpersisted_local_execution_candidate_attempts(
            sample_eligible("pool-key-a", None),
            0,
        )
        .into(),
    );
    let mut fallback = sample_eligible("fallback-key", None);
    fallback.candidate.provider_id = "provider-b".to_string();
    Arc::make_mut(&mut fallback.transport).provider.id = "provider-b".to_string();
    Arc::make_mut(&mut fallback.transport).key.provider_id = "provider-b".to_string();
    let fallback_attempts = dispatch_sequence_from_attempts(
        build_unpersisted_local_execution_candidate_attempts(fallback, 1).into(),
    );
    let mut source = LocalExecutionCandidateAttemptSource {
        items: VecDeque::from([
            LocalExecutionCandidateAttemptSourceItem::Pool {
                cursor: pool_cursor,
                candidate_index: 0,
                pending_attempts: pool_key_attempts,
                pool_exhaustion_persistence: None,
            },
            LocalExecutionCandidateAttemptSourceItem::Static {
                attempts: fallback_attempts,
            },
        ]),
        skipped_provider_ids: BTreeSet::new(),
        skipped_endpoint_ids: BTreeSet::new(),
        skipped_credential_ids: BTreeSet::new(),
    };

    source.skip_credential("pool-key-a");
    let attempt = source
        .next_attempt()
        .await
        .expect("candidate source should succeed")
        .expect("fallback credential should remain");

    assert_eq!(attempt.eligible.candidate.provider_id, "provider-b");
    assert_eq!(attempt.eligible.candidate.key_id, "fallback-key");
}

#[tokio::test]
async fn skipped_provider_discards_pool_cursor_and_continues_with_next_provider() {
    let app = AppState::new().expect("state should build");
    let mut pool_group = sample_eligible("pool-group", None);
    pool_group.kind = LocalExecutionCandidateKind::PoolGroup;
    pool_group.transport = sample_transport("pool-group", Some(json!({ "pool_advanced": {} })));
    let pool_cursor = PoolKeyCursor::new(
        PlannerAppState::new(&app),
        pool_group,
        None,
        Some("gpt-5"),
        None,
    );

    let mut fallback = sample_eligible("fallback-key", None);
    fallback.candidate.provider_id = "provider-b".to_string();
    Arc::make_mut(&mut fallback.transport).provider.id = "provider-b".to_string();
    Arc::make_mut(&mut fallback.transport).key.provider_id = "provider-b".to_string();
    let fallback_attempts = dispatch_sequence_from_attempts(
        build_unpersisted_local_execution_candidate_attempts(fallback, 1).into(),
    );
    let mut source = LocalExecutionCandidateAttemptSource {
        items: VecDeque::from([
            LocalExecutionCandidateAttemptSourceItem::Pool {
                cursor: pool_cursor,
                candidate_index: 0,
                pending_attempts: DispatchSequence::new(Vec::new()),
                pool_exhaustion_persistence: None,
            },
            LocalExecutionCandidateAttemptSourceItem::Static {
                attempts: fallback_attempts,
            },
        ]),
        skipped_provider_ids: BTreeSet::new(),
        skipped_endpoint_ids: BTreeSet::new(),
        skipped_credential_ids: BTreeSet::new(),
    };

    source.skip_provider("provider-1");
    let attempt = source
        .next_attempt()
        .await
        .expect("candidate source should succeed")
        .expect("fallback provider should remain");

    assert_eq!(attempt.eligible.candidate.provider_id, "provider-b");
    assert_eq!(attempt.eligible.candidate.key_id, "fallback-key");
}

#[tokio::test]
async fn dynamic_pool_exhaustion_persists_group_skip_summary() {
    let request_candidate_repository = Arc::new(InMemoryRequestCandidateRepository::default());
    let app = AppState::new()
            .expect("state should build")
            .with_data_state_for_tests(
                GatewayDataState::with_auth_candidate_selection_provider_catalog_and_request_candidate_repository_for_tests(
                    Arc::new(InMemoryAuthApiKeySnapshotRepository::default()),
                    Arc::new(InMemoryMinimalCandidateSelectionReadRepository::default()),
                    Arc::new(InMemoryProviderCatalogReadRepository::seed(
                        Vec::new(),
                        Vec::new(),
                        Vec::new(),
                    )),
                    Arc::clone(&request_candidate_repository),
                    "test-encryption-key",
                ),
            )
            .without_request_candidate_queue_for_tests();
    let mut pool_group = sample_eligible("pool-group", None);
    pool_group.kind = LocalExecutionCandidateKind::PoolGroup;
    pool_group.transport = sample_transport(
        "pool-group",
        Some(json!({ "pool_advanced": { "scheduling_presets": [] } })),
    );
    let cursor = PoolKeyCursor::new(
        PlannerAppState::new(&app),
        pool_group,
        None,
        Some("gpt-5"),
        None,
    );
    let pool_exhaustion_persistence = PoolGroupExhaustionPersistenceContext::new(
        app.clone(),
        "trace-dynamic-pool",
        LocalSkippedCandidatePersistenceContext {
            user_id: "user-1",
            api_key_id: "api-key-1",
            required_capabilities: None,
            error_context: "persist should not fail",
            record_runtime_miss_diagnostic: false,
        },
        "openai:chat",
        None,
    );
    let mut source = LocalExecutionCandidateAttemptSource {
        items: VecDeque::from([LocalExecutionCandidateAttemptSourceItem::Pool {
            cursor,
            candidate_index: 0,
            pending_attempts: DispatchSequence::new(Vec::new()),
            pool_exhaustion_persistence: Some(pool_exhaustion_persistence),
        }]),
        skipped_provider_ids: BTreeSet::new(),
        skipped_endpoint_ids: BTreeSet::new(),
        skipped_credential_ids: BTreeSet::new(),
    };

    assert!(source
        .next_attempt()
        .await
        .expect("pool attempt read should succeed")
        .is_none());

    let stored = app
        .read_request_candidates_by_request_id("trace-dynamic-pool")
        .await
        .expect("request candidates should read");
    assert_eq!(stored.len(), 1);
    assert_eq!(stored[0].status, RequestCandidateStatus::Skipped);
    assert_eq!(
        stored[0].skip_reason.as_deref(),
        Some("pool_group_exhausted")
    );
    assert_eq!(stored[0].candidate_index, 0);
    assert_eq!(stored[0].key_id.as_deref(), Some("pool-group"));
    assert_eq!(
        stored[0]
            .extra_data
            .as_ref()
            .and_then(|value| value.get("pool_group_exhaustion"))
            .and_then(|value| value.get("scanned_keys")),
        Some(&json!(0))
    );
}

#[tokio::test]
async fn pool_internal_skipped_candidates_are_not_persisted() {
    let repository = Arc::new(InMemoryRequestCandidateRepository::default());
    let app = AppState::new()
        .expect("state should build")
        .with_data_state_for_tests(
            GatewayDataState::with_request_candidate_repository_for_tests(Arc::clone(&repository)),
        )
        .without_request_candidate_queue_for_tests();

    persist_skipped_local_execution_candidates(
        &app,
        "trace-pool-skipped",
        "user-1",
        "api-key-1",
        None,
        0,
        vec![
            SkippedLocalExecutionCandidate {
                candidate: sample_candidate("pool-skipped"),
                skip_reason: "pool_cooldown",
                transport: Some(sample_transport(
                    "pool-skipped",
                    Some(json!({ "pool_advanced": {} })),
                )),
                ranking: None,
                extra_data: None,
            },
            SkippedLocalExecutionCandidate {
                candidate: sample_candidate("normal-skipped"),
                skip_reason: "key_inactive",
                transport: None,
                ranking: Some(SchedulerRankingOutcome {
                    original_index: 2,
                    ranking_index: 1,
                    priority_mode: SchedulerPriorityMode::Provider,
                    ranking_mode: SchedulerRankingMode::CacheAffinity,
                    priority_slot: 9,
                    promoted_by: None,
                    demoted_by: Some("cross_format"),
                }),
                extra_data: Some(json!({ "existing": "value" })),
            },
        ],
        "persist skipped should not fail",
        false,
    )
    .await;

    let stored = app
        .read_request_candidates_by_request_id("trace-pool-skipped")
        .await
        .expect("request candidates should read");
    assert_eq!(stored.len(), 1);
    assert_eq!(stored[0].key_id.as_deref(), Some("normal-skipped"));
    assert_eq!(stored[0].candidate_index, 0);
    let extra_data = stored[0]
        .extra_data
        .as_ref()
        .and_then(serde_json::Value::as_object)
        .expect("skipped ranking metadata should persist");
    assert!(extra_data.get("existing").is_none());
    assert_eq!(
        extra_data.get("ranking_mode"),
        Some(&json!("CacheAffinity"))
    );
    assert_eq!(extra_data.get("priority_mode"), Some(&json!("Provider")));
    assert_eq!(extra_data.get("ranking_index"), Some(&json!(1)));
    assert_eq!(extra_data.get("priority_slot"), Some(&json!(9)));
    assert_eq!(extra_data.get("demoted_by"), Some(&json!("cross_format")));
}
