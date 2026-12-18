use super::openai_chat_upstream_is_stream_for_candidate;
use aether_provider_transport::snapshot::{
    GatewayProviderTransportEndpoint, GatewayProviderTransportKey,
    GatewayProviderTransportProvider, GatewayProviderTransportSnapshot,
};
use serde_json::{json, Value};

fn sample_transport(
    provider_type: &str,
    api_format: &str,
    endpoint_config: Option<Value>,
) -> GatewayProviderTransportSnapshot {
    GatewayProviderTransportSnapshot {
        provider: GatewayProviderTransportProvider {
            id: "provider-1".to_string(),
            name: "Provider".to_string(),
            provider_type: provider_type.to_string(),
            website: None,
            is_active: true,
            keep_priority_on_conversion: false,
            enable_format_conversion: true,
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
            api_format: api_format.to_string(),
            api_family: None,
            endpoint_kind: None,
            is_active: true,
            base_url: "https://api.example.test".to_string(),
            header_rules: None,
            body_rules: None,
            max_retries: None,
            custom_path: None,
            config: endpoint_config,
            format_acceptance_config: None,
            proxy: None,
        },
        key: GatewayProviderTransportKey {
            id: "key-1".to_string(),
            provider_id: "provider-1".to_string(),
            name: "key".to_string(),
            auth_type: "api_key".to_string(),
            is_active: true,
            api_formats: None,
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

#[test]
fn openai_chat_policy_resolver_supports_force_stream_force_non_stream_and_auto() {
    let force_stream = sample_transport(
        "openai",
        "openai:chat",
        Some(json!({"upstream_stream_policy": "force_stream"})),
    );
    assert!(openai_chat_upstream_is_stream_for_candidate(
        &force_stream,
        "openai:chat",
        false,
    ));

    let force_non_stream = sample_transport(
        "openai",
        "openai:chat",
        Some(json!({"upstream_stream_policy": "force_non_stream"})),
    );
    assert!(!openai_chat_upstream_is_stream_for_candidate(
        &force_non_stream,
        "openai:chat",
        true,
    ));

    let auto = sample_transport(
        "openai",
        "openai:chat",
        Some(json!({"upstream_stream_policy": "auto"})),
    );
    assert!(openai_chat_upstream_is_stream_for_candidate(
        &auto,
        "openai:chat",
        true,
    ));
    assert!(!openai_chat_upstream_is_stream_for_candidate(
        &auto,
        "openai:chat",
        false,
    ));
}

#[test]
fn openai_chat_policy_resolver_preserves_provider_hard_streaming() {
    let codex = sample_transport(
        "codex",
        "openai:responses",
        Some(json!({"upstream_stream_policy": "force_non_stream"})),
    );

    assert!(openai_chat_upstream_is_stream_for_candidate(
        &codex,
        "openai:responses",
        false,
    ));
}

#[test]
fn openai_chat_policy_resolver_preserves_gemini_cli_streaming_requests() {
    let gemini_cli = sample_transport(
        "gemini_cli",
        "gemini:generate_content",
        Some(json!({"upstream_stream_policy": "force_non_stream"})),
    );

    assert!(openai_chat_upstream_is_stream_for_candidate(
        &gemini_cli,
        "gemini:generate_content",
        true,
    ));
    assert!(!openai_chat_upstream_is_stream_for_candidate(
        &gemini_cli,
        "gemini:generate_content",
        false,
    ));
}

#[test]
fn openai_chat_policy_resolver_preserves_antigravity_streaming_envelope() {
    let antigravity = sample_transport(
        "antigravity",
        "gemini:generate_content",
        Some(json!({"upstream_stream_policy": "force_non_stream"})),
    );

    assert!(openai_chat_upstream_is_stream_for_candidate(
        &antigravity,
        "gemini:generate_content",
        false,
    ));
    assert!(openai_chat_upstream_is_stream_for_candidate(
        &antigravity,
        "gemini:generate_content",
        true,
    ));
}
