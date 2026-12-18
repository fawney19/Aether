use super::same_format_provider_operation_skip_reason;
use crate::execution::serving::transport::snapshot::{
    GatewayProviderTransportEndpoint, GatewayProviderTransportKey, GatewayProviderTransportProvider,
};
use crate::execution::serving::{ApiOperation, GatewayProviderTransportSnapshot};

fn private_adapter_transport(provider_type: &str) -> GatewayProviderTransportSnapshot {
    GatewayProviderTransportSnapshot {
        provider: GatewayProviderTransportProvider {
            id: "provider-1".to_string(),
            name: provider_type.to_string(),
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
            api_format: "claude:messages".to_string(),
            api_family: Some("claude".to_string()),
            endpoint_kind: Some("chat".to_string()),
            is_active: true,
            base_url: "https://private.example".to_string(),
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
            auth_type: "oauth".to_string(),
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
            decrypted_api_key: String::new(),
            decrypted_auth_config: None,
        },
    }
}

#[test]
fn private_adapter_count_tokens_is_rejected_by_pre_auth_operation_gate() {
    for provider_type in ["kiro", "grok"] {
        let transport = private_adapter_transport(provider_type);
        assert_eq!(
            same_format_provider_operation_skip_reason(
                &transport,
                "claude:messages",
                Some(ApiOperation::ClaudeCountTokens),
            ),
            Some("transport_operation_unsupported"),
            "provider_type={provider_type}"
        );
    }
}
