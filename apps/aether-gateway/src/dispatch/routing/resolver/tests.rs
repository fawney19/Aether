use serde_json::json;

use super::*;

#[test]
fn static_default_policy_matches_full_resolver_without_body_context() {
    let config = json!({
        "billing_multiplier": 2.5,
        "default_policy": {
            "priority_mode": "global_key",
            "scheduling_mode": "load_balance",
            "keep_priority_on_conversion": true,
            "strict_format_conversion": true,
            "cancel_on_client_disconnect": true,
            "max_transfer_count": 3,
            "max_transfer_timeout_seconds": 90,
            "failover_rules": {
                "success_failover_patterns": [{"pattern": "(?i)capacity.*exhausted"}],
                "error_stop_patterns": [{"status_codes": [400]}]
            }
        },
        "allowed_models": ["legacy-model"],
        "model_policies": [],
        "rules": []
    });

    let static_policy =
        resolve_gateway_static_default_routing_policy(GatewayStaticRoutingPolicyInput {
            group_id: Some("group-1"),
            group_version: Some(7),
            group_config_json: &config,
            selection_source: "system_default",
            requested_model: "mock-model",
            resolved_model: "mock-model",
        })
        .expect("static default policy should resolve")
        .expect("static default policy should be detected");

    let full_policy = resolve_gateway_routing_policy(GatewayRoutingPolicyInput {
        group_id: Some("group-1"),
        group_version: Some(7),
        group_config_json: &config,
        selection_source: "system_default",
        requested_model: "mock-model",
        resolved_model: "mock-model",
        api_format: "openai:chat",
        user_id: Some("user-1"),
        api_key_id: Some("key-1"),
        headers: &json!({"x-test": "value"}),
        body: &json!({"model": "mock-model"}),
        phase: RoutingRulePhase::ClientRequest,
    })
    .expect("full policy should resolve");

    assert_eq!(static_policy, full_policy);
    assert_eq!(static_policy.billing_multiplier, 2.5);
    assert_eq!(static_policy.execution_policy.max_transfer_count, 3);
    assert_eq!(
        static_policy.execution_policy.max_transfer_timeout_seconds,
        90
    );
    assert_eq!(
        static_policy
            .execution_policy
            .failover_rules
            .error_stop_patterns
            .len(),
        1
    );
    assert_eq!(
        static_policy.priority_mode,
        RoutingSetPriorityMode::Provider
    );
    assert_eq!(
        static_policy.scheduling_mode,
        RoutingSchedulingMode::LoadBalance
    );
    assert!(static_policy.keep_priority_on_conversion);
    assert!(static_policy.execution_policy.strict_format_conversion);
    assert!(static_policy.mutation_plan.is_empty());
    assert!(static_policy.matched_rules.is_empty());
}

#[test]
fn static_default_billing_multiplier_defaults_to_one_and_validates_input() {
    for config in [
        json!({}),
        json!({"billing_multiplier": 0.0}),
        json!({"billing_multiplier": 0.25}),
    ] {
        let policy =
            resolve_gateway_static_default_routing_policy(GatewayStaticRoutingPolicyInput {
                group_id: Some("group-1"),
                group_version: Some(1),
                group_config_json: &config,
                selection_source: "system_default",
                requested_model: "model-a",
                resolved_model: "model-a",
            })
            .unwrap()
            .unwrap();
        let expected = config
            .get("billing_multiplier")
            .and_then(Value::as_f64)
            .unwrap_or(1.0);
        assert_eq!(policy.billing_multiplier, expected);
        assert_eq!(
            crate::dispatch::routing::build_routing_trace_seed(&policy, "openai:chat")
                .billing_multiplier,
            Some(expected)
        );
    }
    for value in [json!(-1), json!(null), json!("2"), json!(true)] {
        let config = json!({"billing_multiplier": value});
        assert!(
            resolve_gateway_static_default_routing_policy(GatewayStaticRoutingPolicyInput {
                group_id: Some("group-1"),
                group_version: Some(1),
                group_config_json: &config,
                selection_source: "system_default",
                requested_model: "model-a",
                resolved_model: "model-a",
            },)
            .is_err()
        );
    }
}

#[test]
fn dynamic_routing_config_is_not_static_default() {
    let config = json!({
        "rules": [{
            "id": "rule-1",
            "conditions": {},
            "actions": [{
                "type": "restrict_providers",
                "provider_ids": ["provider-1"]
            }]
        }]
    });

    let policy = resolve_gateway_static_default_routing_policy(GatewayStaticRoutingPolicyInput {
        group_id: Some("group-1"),
        group_version: Some(1),
        group_config_json: &config,
        selection_source: "system_default",
        requested_model: "mock-model",
        resolved_model: "mock-model",
    })
    .expect("dynamic config should not fail static detection");

    assert!(policy.is_none());
}

#[test]
fn provider_exclusions_without_model_policies_or_rules_use_full_resolver() {
    for model in ["model-a", "future-model"] {
        let config = json!({
            "disabled_providers": ["provider-disabled"],
            "model_policies": [],
            "rules": []
        });
        let static_policy =
            resolve_gateway_static_default_routing_policy(GatewayStaticRoutingPolicyInput {
                group_id: Some("group-1"),
                group_version: Some(1),
                group_config_json: &config,
                selection_source: "system_default",
                requested_model: model,
                resolved_model: model,
            })
            .expect("provider exclusions should defer to the full resolver");
        assert!(static_policy.is_none());

        let policy = resolve_gateway_routing_policy(GatewayRoutingPolicyInput {
            group_id: Some("group-1"),
            group_version: Some(1),
            group_config_json: &config,
            selection_source: "system_default",
            requested_model: model,
            resolved_model: model,
            api_format: "openai:chat",
            user_id: None,
            api_key_id: None,
            headers: &json!({}),
            body: &json!({}),
            phase: RoutingRulePhase::ClientRequest,
        })
        .expect("group exclusions should resolve");
        assert!(!policy.ranking_overlay.provider_allowed("provider-disabled"));
        assert!(policy.ranking_overlay.provider_allowed("provider-enabled"));
    }
}

#[test]
fn model_provider_enablement_requires_full_resolver_and_valid_boolean_values() {
    for (model, enabled) in [("model-a", false), ("model-b", true)] {
        let config = json!({ "model_policies": [{
                "model": "model-a", "provider_enabled_overrides": { "provider-1": false }
            }] });
        assert!(
            resolve_gateway_static_default_routing_policy(GatewayStaticRoutingPolicyInput {
                group_id: Some("group-1"),
                group_version: Some(1),
                group_config_json: &config,
                selection_source: "system_default",
                requested_model: model,
                resolved_model: model,
            })
            .unwrap()
            .is_none()
        );
        let policy = resolve_gateway_routing_policy(GatewayRoutingPolicyInput {
            group_id: Some("group-1"),
            group_version: Some(1),
            group_config_json: &config,
            selection_source: "system_default",
            requested_model: model,
            resolved_model: model,
            api_format: "openai:chat",
            user_id: None,
            api_key_id: None,
            headers: &json!({}),
            body: &json!({}),
            phase: RoutingRulePhase::ClientRequest,
        })
        .unwrap();
        assert_eq!(
            policy.ranking_overlay.provider_allowed("provider-1"),
            enabled
        );
    }
    for invalid in [json!("false"), json!(0), Value::Null] {
        let config = json!({ "model_policies": [{
                "model": "model-a", "provider_enabled_overrides": { "provider-1": invalid }
            }] });
        assert!(resolve_gateway_routing_policy(GatewayRoutingPolicyInput {
            group_id: Some("group-1"),
            group_version: Some(1),
            group_config_json: &config,
            selection_source: "system_default",
            requested_model: "model-a",
            resolved_model: "model-a",
            api_format: "openai:chat",
            user_id: None,
            api_key_id: None,
            headers: &json!({}),
            body: &json!({}),
            phase: RoutingRulePhase::ClientRequest,
        })
        .is_err());
    }
}

#[test]
fn empty_provider_exclusions_preserve_static_default_fast_path() {
    for config in [json!({}), json!({"disabled_providers": []})] {
        assert!(static_default_policy_fields(&config)
            .expect("empty provider exclusions should be valid")
            .is_some());
    }
}

#[test]
fn malformed_provider_exclusions_cannot_bypass_full_config_validation() {
    for disabled in [json!("provider-disabled"), json!([42]), Value::Null] {
        let config = json!({"disabled_providers": disabled});
        let error = resolve_gateway_routing_policy(GatewayRoutingPolicyInput {
            group_id: Some("group-1"),
            group_version: Some(1),
            group_config_json: &config,
            selection_source: "system_default",
            requested_model: "model-a",
            resolved_model: "model-a",
            api_format: "openai:chat",
            user_id: None,
            api_key_id: None,
            headers: &json!({}),
            body: &json!({}),
            phase: RoutingRulePhase::ClientRequest,
        })
        .expect_err("malformed provider exclusions must not be silently ignored");
        assert!(matches!(
            error,
            GatewayError::Client {
                status: StatusCode::BAD_REQUEST,
                ..
            }
        ));
    }
}

#[test]
fn routing_config_errors_do_not_echo_config_values() {
    let secret = "https://internal.example/?token=Bearer-secret";
    let config = json!({
        "default_policy": {
            "priority_mode": secret
        }
    });

    let error = resolve_gateway_static_default_routing_policy(GatewayStaticRoutingPolicyInput {
        group_id: Some("group-1"),
        group_version: Some(1),
        group_config_json: &config,
        selection_source: "system_default",
        requested_model: "mock-model",
        resolved_model: "mock-model",
    })
    .expect_err("invalid config should fail");

    assert!(matches!(
        error,
        GatewayError::Client {
            status: StatusCode::BAD_REQUEST,
            ref message,
        } if message == INVALID_ROUTING_GROUP_CONFIG_MESSAGE && !message.contains(secret)
    ));
}

#[test]
fn routing_policy_errors_do_not_echo_requested_model() {
    let secret = "model?token=Bearer-secret";
    let config = json!({
        "rules": [{
            "id": "restrict-model",
            "conditions": {},
            "actions": [{
                "type": "restrict_models",
                "models": ["allowed-model"]
            }]
        }]
    });

    let error = resolve_gateway_routing_policy(GatewayRoutingPolicyInput {
        group_id: Some("group-1"),
        group_version: Some(1),
        group_config_json: &config,
        selection_source: "system_default",
        requested_model: secret,
        resolved_model: secret,
        api_format: "openai:chat",
        user_id: Some("user-1"),
        api_key_id: Some("key-1"),
        headers: &json!({}),
        body: &json!({"model": secret}),
        phase: RoutingRulePhase::ClientRequest,
    })
    .expect_err("disallowed model should fail");

    assert!(matches!(
        error,
        GatewayError::Client {
            status: StatusCode::BAD_REQUEST,
            ref message,
        } if message == ROUTING_MODEL_NOT_ALLOWED_MESSAGE && !message.contains(secret)
    ));
}
