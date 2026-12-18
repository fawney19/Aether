use serde_json::json;

use super::{
    append_local_failover_policy_to_value, local_failover_policy_from_report_context,
    local_failover_policy_from_transport, responses_websocket_adapter, responses_websocket_enabled,
    LocalFailoverPolicy, LocalFailoverRegexRule, ResponsesWebSocketAdapter,
};
use crate::provider_transport::snapshot::{
    GatewayProviderTransportEndpoint, GatewayProviderTransportKey,
    GatewayProviderTransportProvider, GatewayProviderTransportSnapshot,
};

fn sample_transport(
    provider_max_retries: Option<i32>,
    endpoint_max_retries: Option<i32>,
    provider_config: Option<serde_json::Value>,
) -> GatewayProviderTransportSnapshot {
    GatewayProviderTransportSnapshot {
        provider: GatewayProviderTransportProvider {
            id: "provider-1".to_string(),
            name: "OpenAI".to_string(),
            provider_type: "llm".to_string(),
            website: None,
            is_active: true,
            keep_priority_on_conversion: false,
            enable_format_conversion: true,
            concurrent_limit: None,
            max_retries: provider_max_retries,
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
            max_retries: endpoint_max_retries,
            custom_path: None,
            config: None,
            format_acceptance_config: None,
            proxy: None,
        },
        key: GatewayProviderTransportKey {
            id: "key-1".to_string(),
            provider_id: "provider-1".to_string(),
            name: "primary".to_string(),
            auth_type: "bearer".to_string(),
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
fn append_local_failover_policy_to_value_round_trips_policy_shape() {
    let report_context = append_local_failover_policy_to_value(
        json!({
            "request_id": "req-1",
        }),
        &sample_transport(
            Some(5),
            Some(4),
            Some(json!({
                "max_transfer_count": 10,
                "max_transfer_timeout_seconds": 60,
                "failover_rules": {
                    "max_retries": 2,
                    "continue_status_codes": [429],
                    "stop_status_codes": [400],
                    "stop_on_transport_errors": true,
                    "success_failover_patterns": [{"pattern": "quota", "status_codes": [200]}],
                    "error_stop_patterns": [{"pattern": "validation", "status_codes": [422]}]
                }
            })),
        ),
    );

    assert_eq!(
        local_failover_policy_from_report_context(Some(&report_context)),
        Some(LocalFailoverPolicy {
            routing_rules: Default::default(),
            max_retries: Some(2),
            max_transfer_count: 10,
            max_transfer_timeout_seconds: 60,
            stop_status_codes: [400].into_iter().collect(),
            continue_status_codes: [429].into_iter().collect(),
            stop_on_transport_errors: true,
            success_failover_patterns: vec![LocalFailoverRegexRule {
                pattern: "quota".to_string(),
                status_codes: [200].into_iter().collect(),
            }],
            error_stop_patterns: vec![LocalFailoverRegexRule {
                pattern: "validation".to_string(),
                status_codes: [422].into_iter().collect(),
            }],
            stop_cyber_policy_errors: true,
            retry_client_errors_by_default: true,
        })
    );
}

#[test]
fn codex_report_context_captures_quota_and_credential_generations() {
    let mut transport = sample_transport(None, None, None);
    transport.provider.provider_type = "codex".to_string();
    transport.key.upstream_metadata = Some(json!({
        "codex": {
            "account_quota_reset_generation": 7,
            "credential_generation": "credential-generation-7"
        }
    }));

    let report_context = append_local_failover_policy_to_value(json!({}), &transport);

    assert_eq!(report_context["codex_quota_reset_generation"], json!(7u64));
    assert_eq!(
        report_context["codex_credential_generation"],
        json!("credential-generation-7")
    );
}

#[test]
fn transport_error_failover_defaults_to_continue_and_accepts_explicit_stop() {
    let default_policy = local_failover_policy_from_transport(&sample_transport(None, None, None));
    assert!(!default_policy.stop_on_transport_errors);

    let stop_policy = local_failover_policy_from_transport(&sample_transport(
        None,
        None,
        Some(json!({
            "failover_rules": {
                "stop_on_transport_errors": true,
            }
        })),
    ));
    assert!(stop_policy.stop_on_transport_errors);

    let invalid_policy = local_failover_policy_from_transport(&sample_transport(
        None,
        None,
        Some(json!({
            "failover_rules": {
                "stop_on_transport_errors": "true",
            }
        })),
    ));
    assert!(!invalid_policy.stop_on_transport_errors);
}

#[test]
fn transfer_limits_are_read_only_from_top_level_provider_config() {
    let top_level = local_failover_policy_from_transport(&sample_transport(
        None,
        None,
        Some(json!({
            "max_transfer_count": 3,
            "max_transfer_timeout_seconds": 45,
        })),
    ));
    assert_eq!(top_level.max_transfer_count, 3);
    assert_eq!(top_level.max_transfer_timeout_seconds, 45);

    let nested = local_failover_policy_from_transport(&sample_transport(
        None,
        None,
        Some(json!({
            "failover_rules": {
                "max_transfer_count": 8,
                "max_transfer_timeout_seconds": 90,
            }
        })),
    ));
    assert_eq!(nested.max_transfer_count, 0);
    assert_eq!(nested.max_transfer_timeout_seconds, 0);
}

#[test]
fn search_transport_disables_default_client_error_failover() {
    let mut transport = sample_transport(None, None, None);
    transport.endpoint.api_format = "openai:search".to_string();
    let policy = local_failover_policy_from_transport(&transport);

    assert!(!policy.retry_client_errors_by_default);
    let report_context = append_local_failover_policy_to_value(json!({}), &transport);
    assert_eq!(
        local_failover_policy_from_report_context(Some(&report_context))
            .map(|policy| policy.retry_client_errors_by_default),
        Some(false)
    );
}

#[test]
fn transport_policy_defaults_to_stopping_cyber_policy() {
    let mut transport = sample_transport(None, None, None);
    transport.provider.provider_type = "codex".to_string();
    assert!(local_failover_policy_from_transport(&transport).stop_cyber_policy_errors);

    transport.provider.config = Some(json!({
        "codex": {"pass_through_cyber_flag_interrupt": false}
    }));
    assert!(local_failover_policy_from_transport(&transport).stop_cyber_policy_errors);

    transport.provider.config = Some(json!({
        "codex": {"passthrough_cyber_flag_interrupt": true}
    }));
    assert!(local_failover_policy_from_transport(&transport).stop_cyber_policy_errors);

    transport.provider.provider_type = "llm".to_string();
    assert!(local_failover_policy_from_transport(&transport).stop_cyber_policy_errors);
}

#[test]
fn responses_websocket_requires_an_explicit_provider_switch() {
    assert!(!responses_websocket_enabled(None));
    assert!(!responses_websocket_enabled(Some(&json!({
        "responses_websocket": {"enabled": false}
    }))));
    assert!(responses_websocket_enabled(Some(&json!({
        "responses_websocket": {"enabled": true}
    }))));

    assert_eq!(
        responses_websocket_adapter(
            "custom",
            Some(&json!({"responses_websocket": {"enabled": false}})),
        ),
        None
    );
    assert_eq!(
        responses_websocket_adapter(
            "custom",
            Some(&json!({"responses_websocket": {"enabled": true}})),
        ),
        Some(ResponsesWebSocketAdapter::Standard)
    );
    assert_eq!(
        responses_websocket_adapter(
            "codex",
            Some(&json!({"responses_websocket": {"enabled": true}})),
        ),
        Some(ResponsesWebSocketAdapter::Codex)
    );
    assert!(ResponsesWebSocketAdapter::Codex.supports_provider_type("CODEX"));
    assert!(!ResponsesWebSocketAdapter::Codex.supports_provider_type("openai"));
    assert!(ResponsesWebSocketAdapter::Standard.supports_provider_type("custom"));
    assert!(!ResponsesWebSocketAdapter::Standard.supports_provider_type("codex"));
}
