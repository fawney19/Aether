use std::sync::Arc;

use aether_provider_transport::snapshot::{
    GatewayProviderTransportEndpoint, GatewayProviderTransportKey, GatewayProviderTransportProvider,
};
use aether_scheduling_dispatch::DispatchCandidateRef;
use aether_scheduling_selection::SchedulerMinimalCandidateSelectionCandidate;

use super::dispatch_ref_for_local_candidate;
use crate::execution::orchestration::LocalExecutionCandidateMetadata;
use crate::execution::serving::{EligibleLocalExecutionCandidate, LocalExecutionCandidateKind};

#[test]
fn pool_group_maps_to_pool_ref_without_exposing_internal_key() {
    let eligible = sample_eligible(LocalExecutionCandidateKind::PoolGroup);

    let dispatch_ref = dispatch_ref_for_local_candidate(&eligible);

    match dispatch_ref {
        DispatchCandidateRef::PoolRef { pool, rank } => {
            assert_eq!(pool.provider_id, "provider-1");
            assert_eq!(pool.endpoint_id, "endpoint-1");
            assert_eq!(pool.pool_group_id, "group-1");
            assert_eq!(rank.provider_priority, 10);
        }
        other => panic!("expected pool ref, got {other:?}"),
    }
}

#[test]
fn single_key_maps_to_key_ref() {
    let eligible = sample_eligible(LocalExecutionCandidateKind::SingleKey);

    let dispatch_ref = dispatch_ref_for_local_candidate(&eligible);

    match dispatch_ref {
        DispatchCandidateRef::SingleKey { key, rank } => {
            assert_eq!(key.key_id, "key-1");
            assert_eq!(rank.key_priority, Some(7));
        }
        other => panic!("expected key ref, got {other:?}"),
    }
}

fn sample_eligible(kind: LocalExecutionCandidateKind) -> EligibleLocalExecutionCandidate {
    EligibleLocalExecutionCandidate {
        kind,
        candidate: SchedulerMinimalCandidateSelectionCandidate {
            provider_id: "provider-1".to_string(),
            provider_name: "Provider 1".to_string(),
            provider_type: "openai".to_string(),
            provider_priority: 10,
            endpoint_id: "endpoint-1".to_string(),
            endpoint_api_format: "openai:chat".to_string(),
            key_id: "key-1".to_string(),
            key_name: "Key 1".to_string(),
            key_auth_type: "api_key".to_string(),
            key_internal_priority: 7,
            key_global_priority_for_format: None,
            key_capabilities: None,
            model_id: "model-1".to_string(),
            global_model_id: "global-model-1".to_string(),
            global_model_name: "gpt-5".to_string(),
            selected_provider_model_name: "gpt-5".to_string(),
            supports_streaming: true,
            mapping_matched_model: None,
        },
        transport: Arc::new(
            crate::execution::serving::GatewayProviderTransportSnapshot {
                provider: GatewayProviderTransportProvider {
                    id: "provider-1".to_string(),
                    name: "Provider 1".to_string(),
                    provider_type: "openai".to_string(),
                    website: None,
                    is_active: true,
                    keep_priority_on_conversion: false,
                    enable_format_conversion: false,
                    concurrent_limit: None,
                    max_retries: None,
                    proxy: None,
                    request_timeout_secs: None,
                    stream_first_byte_timeout_secs: None,
                    config: None,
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
                    id: "key-1".to_string(),
                    provider_id: "provider-1".to_string(),
                    name: "Key 1".to_string(),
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
        provider_api_format: "openai:chat".to_string(),
        orchestration: LocalExecutionCandidateMetadata {
            candidate_group_id: Some("group-1".to_string()),
            pool_key_index: None,
            pool_key_lease: None,
            scheduler_affinity_epoch: None,
            sticky_key_attempts: None,
        },
        ranking: None,
    }
}
