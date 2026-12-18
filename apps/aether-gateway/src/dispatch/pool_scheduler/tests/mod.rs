mod budgets;
mod catalog;
mod cooldowns;
mod cursor;
mod health;
mod large_pool;
mod postgres;
mod presets;
mod probes;
mod ranking;
mod reauth;
mod routing;
mod scores;

use super::{
    apply_local_execution_pool_scheduler, catalog::build_pool_catalog_key_context,
    catalog::pool_key_requires_reauth_for_scheduling, config::effective_pool_config_for_group,
    config::pool_config_for_candidate, config::pool_key_candidate_order_for_group,
    probes::prune_unschedulable_active_probe_members_for_request,
    probes::remove_active_probe_members_for_request,
    probes::should_trigger_active_probe_burst_for_request,
    ranking::apply_local_execution_pool_scheduler_with_runtime_map,
    ranking::apply_local_execution_pool_scheduler_with_runtime_map_outcome,
    ranking::apply_local_execution_pool_scheduler_with_runtime_map_outcome_and_configs,
    PoolCatalogKeyContext, PoolKeyCursor, POOL_ACTIVE_PROBE_SEALED_SKIP_REASON,
    ROUTING_PROFILE_DISALLOWED_KEY_SKIP_REASON,
};
use crate::data::GatewayDataState;
use crate::execution::orchestration::LocalExecutionCandidateMetadata;
use crate::execution::serving::{
    apply_local_runtime_candidate_terminal_reason, provider_key_pool_score_id,
    provider_key_pool_score_scope, EligibleLocalExecutionCandidate, LocalExecutionCandidateKind,
    PlannerAppState,
};
use crate::{AppState, LocalExecutionRuntimeMissDiagnostic};
use aether_data_contracts::repository::candidate_selection::{
    StoredMinimalCandidateSelectionRow, StoredPoolKeyCandidateOrder,
};
use aether_data_contracts::repository::pool_scores::{
    PoolMemberHardState, PoolMemberIdentity, PoolMemberProbeStatus, StoredPoolMemberScore,
};
use aether_data_contracts::repository::provider_catalog::{
    StoredProviderCatalogEndpoint, StoredProviderCatalogKey, StoredProviderCatalogProvider,
};
use aether_data_runtime::repository::candidate_selection::InMemoryMinimalCandidateSelectionReadRepository;
use aether_data_runtime::repository::pool_scores::InMemoryPoolMemberScoreRepository;
use aether_data_runtime::repository::provider_catalog::InMemoryProviderCatalogReadRepository;
use aether_provider_pool::ProviderPoolService;
use aether_provider_transport::snapshot::{
    GatewayProviderTransportEndpoint, GatewayProviderTransportKey, GatewayProviderTransportProvider,
};
use aether_scheduling_pool::{PoolSchedulingPreset, POOL_ACCOUNT_EXHAUSTED_SKIP_REASON};
use aether_scheduling_routing::{
    RankingOverlay, ResolvedRoutingPolicy, RoutingPoolPolicyOverride, RoutingSchedulingMode,
    RoutingSchedulingPreset, RoutingSetPriorityMode,
};
use aether_scheduling_runtime::state::{
    read_admin_provider_pool_runtime_state, read_provider_pool_scheduling_runtime_state,
    record_provider_pool_error, record_provider_pool_success,
};
use aether_scheduling_runtime::{
    provider_pool_cache_affinity_enabled, provider_pool_config_from_config_value,
    provider_pool_quota_probe_active_members_key, ProviderPoolRuntimeState,
};
use aether_scheduling_selection::SchedulerMinimalCandidateSelectionCandidate;
use serde_json::json;
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::sync::Arc;

fn large_pool_fixture(
    key_count: usize,
    provider_config: Option<serde_json::Value>,
) -> (
    StoredProviderCatalogProvider,
    StoredProviderCatalogEndpoint,
    Vec<StoredProviderCatalogKey>,
    Vec<StoredMinimalCandidateSelectionRow>,
) {
    let provider = StoredProviderCatalogProvider::new(
        "provider-pool".to_string(),
        "provider-pool".to_string(),
        Some("https://example.com".to_string()),
        "openai".to_string(),
    )
    .expect("provider should build")
    .with_routing_fields(0)
    .with_transport_fields(
        true,
        false,
        false,
        None,
        None,
        None,
        None,
        None,
        provider_config,
    );
    let endpoint = StoredProviderCatalogEndpoint::new(
        "endpoint-1".to_string(),
        "provider-pool".to_string(),
        "openai:chat".to_string(),
        Some("openai".to_string()),
        Some("chat".to_string()),
        true,
    )
    .expect("endpoint should build")
    .with_health_score(1.0)
    .with_transport_fields(
        "https://example.com/v1/chat/completions".to_string(),
        None,
        None,
        None,
        None,
        None,
        None,
        None,
    )
    .expect("endpoint transport should build");

    // 这些用例只验证池扫描、跳过计数和游标预算，不会发起请求或读取凭据。
    // 留空凭据可跳过无关的 Fernet 加解密，同时避免复用绑定密文破坏 key_id AAD。
    let mut keys = Vec::with_capacity(key_count);
    let mut rows = Vec::with_capacity(key_count);
    for index in 0..key_count {
        let key_id = format!("key-{index:05}");
        let mut key = StoredProviderCatalogKey::new(
            key_id.clone(),
            "provider-pool".to_string(),
            key_id.clone(),
            "api_key".to_string(),
            None,
            true,
        )
        .expect("key should build")
        .with_transport_fields(
            Some(json!(["openai:chat"])),
            None,
            None,
            None,
            None,
            None,
            None,
            None,
            None,
        )
        .expect("key transport should build");
        key.internal_priority = 10;
        key.last_used_at_unix_secs = Some(index as u64);
        keys.push(key);
        rows.push(StoredMinimalCandidateSelectionRow {
            provider_id: "provider-pool".to_string(),
            provider_name: "provider-pool".to_string(),
            provider_type: "openai".to_string(),
            provider_priority: 0,
            provider_is_active: true,
            endpoint_id: "endpoint-1".to_string(),
            endpoint_api_format: "openai:chat".to_string(),
            endpoint_api_family: Some("openai".to_string()),
            endpoint_kind: Some("chat".to_string()),
            endpoint_is_active: true,
            key_id: key_id.clone(),
            key_name: key_id,
            key_auth_type: "api_key".to_string(),
            key_is_active: true,
            key_api_formats: Some(vec!["openai:chat".to_string()]),
            key_allowed_models: None,
            key_capabilities: None,
            key_internal_priority: 10,
            key_global_priority_by_format: None,
            model_id: "model-1".to_string(),
            global_model_id: "global-model-1".to_string(),
            global_model_name: "gpt-5".to_string(),
            global_model_mappings: None,
            global_model_supports_streaming: Some(true),
            model_provider_model_name: "gpt-5".to_string(),
            model_provider_model_mappings: None,
            model_supports_streaming: Some(true),
            model_is_active: true,
            model_is_available: true,
        });
    }
    (provider, endpoint, keys, rows)
}

fn sample_provider_key_pool_score(
    provider_id: &str,
    key_id: &str,
    score: f64,
) -> StoredPoolMemberScore {
    let identity = PoolMemberIdentity::provider_api_key(provider_id, key_id);
    let scope = provider_key_pool_score_scope();
    StoredPoolMemberScore {
        id: provider_key_pool_score_id(&identity, &scope),
        pool_kind: identity.pool_kind,
        pool_id: identity.pool_id,
        member_kind: identity.member_kind,
        member_id: identity.member_id,
        capability: scope.capability,
        scope_kind: scope.scope_kind,
        scope_id: scope.scope_id,
        score,
        hard_state: PoolMemberHardState::Available,
        score_version: 1,
        score_reason: json!({}),
        last_ranked_at: Some(1_000),
        last_scheduled_at: None,
        last_success_at: None,
        last_failure_at: None,
        failure_count: 0,
        last_probe_attempt_at: None,
        last_probe_success_at: None,
        last_probe_failure_at: None,
        probe_failure_count: 0,
        probe_status: PoolMemberProbeStatus::Ok,
        updated_at: 1_000,
    }
}

fn sample_codex_pool_provider(
    provider_id: &str,
    provider_priority: i32,
    provider_config: Option<serde_json::Value>,
) -> StoredProviderCatalogProvider {
    StoredProviderCatalogProvider::new(
        provider_id.to_string(),
        provider_id.to_string(),
        Some("https://example.com".to_string()),
        "codex".to_string(),
    )
    .expect("provider should build")
    .with_routing_fields(provider_priority)
    .with_transport_fields(
        true,
        false,
        false,
        None,
        None,
        None,
        None,
        None,
        provider_config,
    )
}

fn sample_codex_pool_endpoint(
    provider_id: &str,
    endpoint_id: &str,
) -> StoredProviderCatalogEndpoint {
    StoredProviderCatalogEndpoint::new(
        endpoint_id.to_string(),
        provider_id.to_string(),
        "openai:responses".to_string(),
        Some("openai".to_string()),
        Some("responses".to_string()),
        true,
    )
    .expect("endpoint should build")
    .with_health_score(1.0)
    .with_transport_fields(
        "https://example.com/v1/responses".to_string(),
        None,
        None,
        None,
        None,
        None,
        None,
        None,
    )
    .expect("endpoint transport should build")
}

/// 这些测试只检查池调度状态，不涉及凭据解密，因此不构造无关的密文。
fn sample_codex_pool_key(provider_id: &str, key_id: &str) -> StoredProviderCatalogKey {
    let mut key = StoredProviderCatalogKey::new(
        key_id.to_string(),
        provider_id.to_string(),
        key_id.to_string(),
        "oauth".to_string(),
        None,
        true,
    )
    .expect("key should build")
    .with_transport_fields(
        Some(json!(["openai:responses"])),
        None,
        None,
        None,
        Some(json!({"openai:responses": 1})),
        None,
        Some(4_102_444_800),
        None,
        None,
    )
    .expect("key transport should build");
    key.internal_priority = 10;
    key
}

fn sample_codex_pool_row(
    provider_id: &str,
    endpoint_id: &str,
    key_id: &str,
    provider_priority: i32,
) -> StoredMinimalCandidateSelectionRow {
    StoredMinimalCandidateSelectionRow {
        provider_id: provider_id.to_string(),
        provider_name: provider_id.to_string(),
        provider_type: "codex".to_string(),
        provider_priority,
        provider_is_active: true,
        endpoint_id: endpoint_id.to_string(),
        endpoint_api_format: "openai:responses".to_string(),
        endpoint_api_family: Some("openai".to_string()),
        endpoint_kind: Some("responses".to_string()),
        endpoint_is_active: true,
        key_id: key_id.to_string(),
        key_name: key_id.to_string(),
        key_auth_type: "oauth".to_string(),
        key_is_active: true,
        key_api_formats: Some(vec!["openai:responses".to_string()]),
        key_allowed_models: None,
        key_capabilities: None,
        key_internal_priority: 10,
        key_global_priority_by_format: Some(json!({"openai:responses": 1})),
        model_id: "model-1".to_string(),
        global_model_id: "global-model-1".to_string(),
        global_model_name: "gpt-5".to_string(),
        global_model_mappings: None,
        global_model_supports_streaming: Some(true),
        model_provider_model_name: "gpt-5".to_string(),
        model_provider_model_mappings: None,
        model_supports_streaming: Some(true),
        model_is_active: true,
        model_is_available: true,
    }
}

fn sample_codex_pool_group(
    provider_id: &str,
    endpoint_id: &str,
    provider_priority: i32,
    provider_config: Option<serde_json::Value>,
) -> EligibleLocalExecutionCandidate {
    EligibleLocalExecutionCandidate {
        kind: LocalExecutionCandidateKind::PoolGroup,
        candidate: SchedulerMinimalCandidateSelectionCandidate {
            provider_id: provider_id.to_string(),
            provider_name: provider_id.to_string(),
            provider_type: "codex".to_string(),
            provider_priority,
            endpoint_id: endpoint_id.to_string(),
            endpoint_api_format: "openai:responses".to_string(),
            key_id: format!("{provider_id}-pool-group"),
            key_name: format!("{provider_id}-pool-group"),
            key_auth_type: "oauth".to_string(),
            key_internal_priority: 10,
            key_global_priority_for_format: Some(1),
            key_capabilities: None,
            model_id: "model-1".to_string(),
            global_model_id: "global-model-1".to_string(),
            global_model_name: "gpt-5".to_string(),
            selected_provider_model_name: "gpt-5".to_string(),
            supports_streaming: true,
            mapping_matched_model: None,
        },
        provider_api_format: "openai:responses".to_string(),
        orchestration: LocalExecutionCandidateMetadata::default(),
        ranking: None,
        transport: Arc::new(
            crate::execution::serving::GatewayProviderTransportSnapshot {
                provider: GatewayProviderTransportProvider {
                    id: provider_id.to_string(),
                    name: provider_id.to_string(),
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
                    id: endpoint_id.to_string(),
                    provider_id: provider_id.to_string(),
                    api_format: "openai:responses".to_string(),
                    api_family: Some("openai".to_string()),
                    endpoint_kind: Some("responses".to_string()),
                    is_active: true,
                    base_url: "https://example.com/v1/responses".to_string(),
                    header_rules: None,
                    body_rules: None,
                    max_retries: None,
                    custom_path: None,
                    config: None,
                    format_acceptance_config: None,
                    proxy: None,
                },
                key: GatewayProviderTransportKey {
                    id: format!("{provider_id}-pool-group"),
                    provider_id: provider_id.to_string(),
                    name: format!("{provider_id}-pool-group"),
                    auth_type: "oauth".to_string(),
                    is_active: true,
                    api_formats: Some(vec!["openai:responses".to_string()]),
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
        ),
    }
}

fn routing_policy_with_allowed_keys<const N: usize>(key_ids: [&str; N]) -> ResolvedRoutingPolicy {
    ResolvedRoutingPolicy {
        billing_multiplier: 1.0,
        group_name: None,
        group_id: Some("routing-group-1".to_string()),
        group_version: Some(1),
        selection_source: "test".to_string(),
        requested_model: "gpt-5".to_string(),
        resolved_model: "gpt-5".to_string(),
        priority_mode: RoutingSetPriorityMode::Provider,
        scheduling_mode: RoutingSchedulingMode::CacheAffinity,
        keep_priority_on_conversion: false,
        sticky_key_attempts: aether_scheduling_routing::DEFAULT_STICKY_KEY_ATTEMPTS,
        execution_policy: Default::default(),
        ranking_overlay: RankingOverlay {
            allowed_keys: key_ids.into_iter().map(str::to_string).collect(),
            ..RankingOverlay::default()
        },
        mutation_plan: Default::default(),
        pool_policy_overrides: BTreeMap::new(),
        matched_rules: Vec::new(),
    }
}

fn sample_eligible_candidate(
    provider_id: &str,
    endpoint_id: &str,
    key_id: &str,
    internal_priority: i32,
    provider_config: Option<serde_json::Value>,
) -> EligibleLocalExecutionCandidate {
    EligibleLocalExecutionCandidate {
        kind: if provider_config.is_some() {
            LocalExecutionCandidateKind::PoolGroup
        } else {
            LocalExecutionCandidateKind::SingleKey
        },
        candidate: SchedulerMinimalCandidateSelectionCandidate {
            provider_id: provider_id.to_string(),
            provider_name: provider_id.to_string(),
            provider_type: "codex".to_string(),
            provider_priority: 10,
            endpoint_id: endpoint_id.to_string(),
            endpoint_api_format: "openai:chat".to_string(),
            key_id: key_id.to_string(),
            key_name: key_id.to_string(),
            key_auth_type: "api_key".to_string(),
            key_internal_priority: internal_priority,
            key_global_priority_for_format: Some(1),
            key_capabilities: None,
            model_id: "model-1".to_string(),
            global_model_id: "global-model-1".to_string(),
            global_model_name: "gpt-5".to_string(),
            selected_provider_model_name: "gpt-5".to_string(),
            supports_streaming: true,
            mapping_matched_model: None,
        },
        provider_api_format: "openai:chat".to_string(),
        orchestration: LocalExecutionCandidateMetadata::default(),
        ranking: None,
        transport: Arc::new(
            crate::execution::serving::GatewayProviderTransportSnapshot {
                provider: GatewayProviderTransportProvider {
                    id: provider_id.to_string(),
                    name: provider_id.to_string(),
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
                    id: endpoint_id.to_string(),
                    provider_id: provider_id.to_string(),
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
                    provider_id: provider_id.to_string(),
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
        ),
    }
}
