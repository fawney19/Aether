use super::{candidate_auth_channel_skip_reason, pool_group_common_transport_skip_reason};
use crate::execution::serving::GatewayProviderTransportSnapshot;
use aether_provider_transport::snapshot::{
    GatewayProviderTransportEndpoint, GatewayProviderTransportKey, GatewayProviderTransportProvider,
};
use aether_scheduling_selection::SchedulerMinimalCandidateSelectionCandidate;
use serde_json::json;

fn sample_transport(auth_type: &str) -> GatewayProviderTransportSnapshot {
    GatewayProviderTransportSnapshot {
        provider: GatewayProviderTransportProvider {
            id: "provider-1".to_string(),
            name: "provider".to_string(),
            provider_type: "custom".to_string(),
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
            api_format: "claude:messages".to_string(),
            api_family: Some("claude".to_string()),
            endpoint_kind: Some("messages".to_string()),
            is_active: true,
            base_url: "https://example.test".to_string(),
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
            name: "key".to_string(),
            auth_type: auth_type.to_string(),
            is_active: true,
            api_formats: Some(vec!["claude:messages".to_string()]),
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
    }
}

fn sample_candidate() -> SchedulerMinimalCandidateSelectionCandidate {
    SchedulerMinimalCandidateSelectionCandidate {
        provider_id: "provider-1".to_string(),
        provider_name: "provider".to_string(),
        provider_type: "custom".to_string(),
        provider_priority: 10,
        endpoint_id: "endpoint-1".to_string(),
        endpoint_api_format: "claude:messages".to_string(),
        key_id: "key-1".to_string(),
        key_name: "key".to_string(),
        key_auth_type: "bearer".to_string(),
        key_internal_priority: 10,
        key_global_priority_for_format: None,
        key_capabilities: None,
        model_id: "model-1".to_string(),
        global_model_id: "global-model-1".to_string(),
        global_model_name: "claude-sonnet".to_string(),
        selected_provider_model_name: "claude-sonnet".to_string(),
        supports_streaming: true,
        mapping_matched_model: None,
    }
}

#[test]
fn auth_channel_gate_allows_mismatched_raw_secret_auth_by_default() {
    let transport = sample_transport("bearer");
    assert_eq!(
        candidate_auth_channel_skip_reason(&transport, Some("api_key")),
        None
    );
}

#[test]
fn auth_channel_gate_allows_explicit_mismatch_format() {
    let mut transport = sample_transport("bearer");
    transport.key.allow_auth_channel_mismatch_formats = Some(json!(["claude:messages"]));
    assert_eq!(
        candidate_auth_channel_skip_reason(&transport, Some("api_key")),
        None
    );
}

#[test]
fn auth_channel_gate_blocks_explicitly_disabled_mismatch_format() {
    let mut transport = sample_transport("bearer");
    transport.key.allow_auth_channel_mismatch_formats = Some(json!(["openai:responses"]));
    assert_eq!(
        candidate_auth_channel_skip_reason(&transport, Some("api_key")),
        Some("auth_channel_mismatch")
    );
}

#[test]
fn auth_channel_gate_treats_cli_oauth_provider_as_bearer_like() {
    let mut transport = sample_transport("oauth");
    transport.provider.provider_type = "claude_code".to_string();
    assert_eq!(
        candidate_auth_channel_skip_reason(&transport, Some("bearer_like")),
        None
    );
    assert_eq!(
        candidate_auth_channel_skip_reason(&transport, Some("api_key")),
        None
    );
}

#[test]
fn auth_channel_gate_allows_kiro_provider_mismatch_by_default() {
    let mut transport = sample_transport("oauth");
    transport.provider.provider_type = "kiro".to_string();
    assert_eq!(
        candidate_auth_channel_skip_reason(&transport, Some("api_key")),
        None
    );
}

#[test]
fn pool_group_common_gate_ignores_representative_key_model_policy() {
    let candidate = sample_candidate();
    let mut transport = sample_transport("bearer");
    transport.key.allowed_models = Some(vec!["different-model".to_string()]);
    transport.key.api_formats = Some(vec!["different:format".to_string()]);

    assert_eq!(
        pool_group_common_transport_skip_reason(&candidate, &transport),
        None
    );
}
