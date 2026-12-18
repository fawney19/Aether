use super::{
    default_reasoning_mapping, default_reasoning_mapping_for_model,
    model_directive_mapping_for_suffixes, model_directive_policy_snapshot_from_config_reads,
    model_directive_suffixes_from_model, parse_reasoning_model_directive_settings,
    ModelDirectivePolicySnapshot,
};
use serde_json::json;

#[test]
fn model_directive_policy_snapshot_is_immutable_after_source_values_change() {
    let enabled = json!(true);
    let mut settings = json!({
        "reasoning_effort": {
            "enabled": true,
            "api_formats": {
                "openai:responses": {
                    "suffixes": ["low"]
                }
            }
        }
    });
    let snapshot =
        ModelDirectivePolicySnapshot::from_config_values(Some(&enabled), Some(&settings));
    let cloned_snapshot = snapshot.clone();
    assert!(std::sync::Arc::ptr_eq(
        &snapshot.policy,
        &cloned_snapshot.policy,
    ));
    let equivalent_snapshot = ModelDirectivePolicySnapshot::from_config_values(
        Some(&json!("true")),
        Some(&json!({
            "reasoning_effort": {
                "enabled": "true",
                "api_formats": {
                    "OPENAI:RESPONSES": {
                        "suffixes": ["LOW"]
                    }
                }
            }
        })),
    );
    assert_eq!(snapshot.cache_key(), equivalent_snapshot.cache_key());

    settings["reasoning_effort"]["api_formats"]["openai:responses"]["suffixes"] = json!(["high"]);
    let updated_snapshot =
        ModelDirectivePolicySnapshot::from_config_values(Some(&enabled), Some(&settings));
    assert_ne!(snapshot.cache_key(), updated_snapshot.cache_key());

    assert!(snapshot
        .resolve_reasoning("openai:responses", Some("gpt-5.6-sol-low"))
        .enabled());
    assert!(!snapshot
        .resolve_reasoning("openai:responses", Some("gpt-5.6-sol-high"))
        .enabled());
}

#[test]
fn model_directive_policy_config_read_errors_fail_closed_but_absence_keeps_defaults() {
    let missing_details =
        model_directive_policy_snapshot_from_config_reads::<&str>(Ok(Some(json!(true))), Ok(None));
    assert!(missing_details.reasoning_enabled());
    assert!(missing_details
        .resolve_reasoning("openai:responses", Some("gpt-5.6-sol-low"))
        .enabled());

    let detail_error = model_directive_policy_snapshot_from_config_reads(
        Ok(Some(json!(true))),
        Err("detail config unavailable"),
    );
    assert!(!detail_error.reasoning_enabled());
    assert!(!detail_error
        .resolve_reasoning("openai:responses", Some("gpt-5.6-sol-low"))
        .enabled());
    assert_eq!(
        detail_error.cache_key(),
        ModelDirectivePolicySnapshot::default().cache_key()
    );

    let master_error = model_directive_policy_snapshot_from_config_reads(
        Err("master config unavailable"),
        Ok(Some(json!({
            "reasoning_effort": {
                "enabled": true
            }
        }))),
    );
    assert!(!master_error.reasoning_enabled());
}

#[test]
fn reasoning_model_directive_settings_parse_endpoint_flags() {
    let value = json!({
        "reasoning_effort": {
            "enabled": true,
            "api_formats": {
                "openai:chat": false,
                "CLAUDE:MESSAGES": {
                    "enabled": true,
                    "mappings": {
                        "high": { "thinking": { "type": "enabled", "budget_tokens": 8192 } },
                        "max": { "thinking": { "type": "enabled", "budget_tokens": 65536 } }
                    }
                }
            }
        }
    });

    let settings =
        parse_reasoning_model_directive_settings(Some(&value)).expect("settings should parse");

    assert!(settings.enabled());
    assert_eq!(settings.api_format_enabled("openai:chat"), Some(false));
    assert_eq!(settings.api_format_enabled("claude:messages"), Some(true));
    assert_eq!(
        settings
            .api_format_mappings("claude:messages")
            .and_then(|mappings| mappings.get("max").cloned()),
        Some(json!({ "thinking": { "type": "enabled", "budget_tokens": 65536 } }))
    );
    assert_eq!(settings.api_format_enabled("gemini:generate_content"), None);
}

#[test]
fn configured_mappings_remain_authoritative() {
    let value = json!({
        "reasoning_effort": {
            "api_formats": {
                "openai:chat": {
                    "suffixes": ["low", "max"]
                },
                "openai:responses": {
                    "mappings": {
                        "low": { "reasoning": { "effort": "low" } },
                        "max": { "reasoning": { "effort": "xhigh" } }
                    }
                },
                "claude:messages": {
                    "mappings": {
                        "low": { "thinking": { "type": "enabled", "budget_tokens": 1024 } },
                        "high": { "thinking": { "type": "enabled", "budget_tokens": 7777 } }
                    }
                }
            }
        }
    });

    let settings =
        parse_reasoning_model_directive_settings(Some(&value)).expect("settings should parse");
    assert!(settings
        .api_format_mappings("openai:chat")
        .expect("chat mappings")
        .is_empty());
    assert_eq!(
        settings
            .api_format_suffixes("openai:chat")
            .expect("chat suffixes")
            .iter()
            .collect::<Vec<_>>(),
        vec!["low", "max"]
    );
    let responses = settings
        .api_format_mappings("openai:responses")
        .expect("responses mappings");
    assert_eq!(
        responses["low"],
        json!({ "reasoning": { "effort": "low" } })
    );
    assert_eq!(
        responses["max"],
        json!({ "reasoning": { "effort": "xhigh" } })
    );

    let claude = settings
        .api_format_mappings("claude:messages")
        .expect("Claude mappings");
    assert_eq!(
        claude["low"],
        json!({ "thinking": { "type": "enabled", "budget_tokens": 1024 } })
    );
    assert_eq!(claude["high"]["thinking"]["budget_tokens"], 7777);
}

#[test]
fn default_fast_suffix_maps_to_openai_priority_service_tier() {
    assert_eq!(
        default_reasoning_mapping("openai:chat", "fast"),
        Some(json!({ "service_tier": "priority" }))
    );
    assert_eq!(
        default_reasoning_mapping("openai:responses", "fast"),
        Some(json!({ "service_tier": "priority" }))
    );
    assert_eq!(
        default_reasoning_mapping("openai:responses:compact", "fast"),
        Some(json!({ "service_tier": "priority" }))
    );
    assert_eq!(default_reasoning_mapping("claude:messages", "fast"), None);
    assert_eq!(
        default_reasoning_mapping("gemini:generate_content", "fast"),
        None
    );
}

#[test]
fn model_directives_search_does_not_enable_the_unsupported_fast_suffix() {
    let default_snapshot =
        ModelDirectivePolicySnapshot::from_config_values(Some(&json!(true)), None);
    assert!(default_snapshot
        .resolve_reasoning("openai:responses", Some("gpt-5.4-fast"))
        .enabled());
    assert!(!default_snapshot
        .resolve_reasoning("openai:search", Some("gpt-5.4-fast"))
        .enabled());

    let explicitly_configured = ModelDirectivePolicySnapshot::from_config_values(
        Some(&json!(true)),
        Some(&json!({
            "reasoning_effort": {
                "api_formats": {
                    "openai:search": {
                        "suffixes": ["fast"],
                        "mappings": {}
                    }
                }
            }
        })),
    );
    assert!(!explicitly_configured
        .resolve_reasoning("openai:search", Some("gpt-5.4-fast"))
        .enabled());
}

#[test]
fn openai_reasoning_defaults_cover_the_complete_effort_contract() {
    for effort in ["none", "minimal", "low", "medium", "high", "xhigh"] {
        assert_eq!(
            default_reasoning_mapping("openai:chat", effort),
            Some(json!({ "reasoning_effort": effort }))
        );
        assert_eq!(
            default_reasoning_mapping("openai:responses", effort),
            Some(json!({ "reasoning": { "effort": effort } }))
        );
    }
    assert_eq!(
        default_reasoning_mapping("openai:chat", "max"),
        Some(json!({ "reasoning_effort": "max" }))
    );
    assert_eq!(
        default_reasoning_mapping("openai:responses", "max"),
        Some(json!({ "reasoning": { "effort": "max" } }))
    );
    assert_eq!(
        default_reasoning_mapping_for_model("openai:chat", "gpt-5.6-sol", "max"),
        Some(json!({ "reasoning_effort": "max" }))
    );
    assert_eq!(
        default_reasoning_mapping_for_model("openai:responses", "gpt-5.6-sol", "max"),
        Some(json!({ "reasoning": { "effort": "max" } }))
    );
    assert_eq!(
        default_reasoning_mapping_for_model("openai:responses", "gpt-5.4", "max"),
        None
    );
}

#[test]
fn parses_global_reasoning_suffix_vocabulary() {
    for effort in ["none", "minimal", "low", "medium", "high", "xhigh", "max"] {
        assert_eq!(
            model_directive_suffixes_from_model(&format!("gpt-5.6-sol-{effort}")),
            Some(vec![effort.to_string()])
        );
    }
}

#[test]
fn combined_suffixes_are_order_insensitive() {
    let expected = Some(vec!["xhigh".to_string(), "fast".to_string()]);
    assert_eq!(
        model_directive_suffixes_from_model("gpt-5.4-fast-xhigh"),
        expected
    );
    assert_eq!(
        model_directive_suffixes_from_model("gpt-5.4-xhigh-fast"),
        expected
    );
    assert_eq!(
        model_directive_mapping_for_suffixes(
            expected.as_ref().expect("suffixes should parse"),
            None,
        ),
        None
    );

    let custom = json!({
        "xhigh": { "reasoning_effort": "high" },
        "fast": { "service_tier": "default" }
    });
    assert_eq!(
        model_directive_mapping_for_suffixes(
            expected.as_ref().expect("suffixes should parse"),
            custom.as_object(),
        ),
        Some(json!({
            "reasoning_effort": "high",
            "service_tier": "default"
        }))
    );
}

#[test]
fn mapped_model_controls_builtin_reasoning_capability() {
    let snapshot = ModelDirectivePolicySnapshot::from_config_values(Some(&json!(true)), None);
    let resolution = snapshot.resolve_reasoning("openai:responses", Some("deployment-alias-max"));

    assert_eq!(resolution.base_model(), Some("deployment-alias"));
    assert_eq!(
        resolution.mapping_patch_for_mapped_model("gpt-5.6-sol"),
        Ok(Some(json!({ "reasoning": { "effort": "max" } })))
    );
    assert_eq!(
        resolution.mapping_patch_for_mapped_model("gpt-5.4"),
        Err("model_directive_target_unsupported")
    );

    let known_source = snapshot.resolve_reasoning("openai:responses", Some("gpt-5.6-sol-max"));
    assert_eq!(
        known_source.mapping_patch_for_mapped_model("azure-production"),
        Ok(Some(json!({ "reasoning": { "effort": "max" } })))
    );

    let unsupported_source = snapshot.resolve_reasoning("openai:responses", Some("gpt-5.4-max"));
    assert_eq!(
        unsupported_source.mapping_patch_for_mapped_model("azure-production"),
        Err("model_directive_target_unsupported")
    );
}

#[test]
fn codex_ultra_is_not_a_gateway_model_directive() {
    let snapshots = [
        ModelDirectivePolicySnapshot::from_config_values(Some(&json!(true)), None),
        ModelDirectivePolicySnapshot::from_config_values(
            Some(&json!(true)),
            Some(&json!({
                "reasoning_effort": {
                    "enabled": true,
                    "api_formats": {
                        "openai:responses": {
                            "enabled": true,
                            "suffixes": ["ultra"],
                            "mappings": {}
                        }
                    }
                }
            })),
        ),
    ];

    for snapshot in snapshots {
        for requested_model in [
            "gpt-5.6-sol-ultra",
            "gpt-5.6-terra-ultra",
            "gpt-5.6-ultra",
            "gpt-5.6-luna-ultra",
            "gpt-5.4-ultra",
            "other-model-ultra",
        ] {
            assert!(!snapshot
                .resolve_reasoning("openai:responses", Some(requested_model))
                .enabled());
        }
    }
}

#[test]
fn custom_suffix_mapping_defines_an_executable_policy_directive() {
    let snapshot = ModelDirectivePolicySnapshot::from_config_values(
        Some(&json!(true)),
        Some(&json!({
            "reasoning_effort": {
                "api_formats": {
                    "openai:responses": {
                        "suffixes": ["Future", "VendorFuture"],
                        "mappings": {
                            "VendorFuture": {
                                "reasoning": { "context": "all_turns" }
                            }
                        }
                    }
                }
            }
        })),
    );
    let resolution =
        snapshot.resolve_reasoning("openai:responses", Some("deployment-alias-VendorFuture"));

    assert_eq!(resolution.base_model(), Some("deployment-alias"));
    assert_eq!(
        resolution.mapping_patch_for_mapped_model("gpt-5.6-sol"),
        Ok(Some(json!({
            "reasoning": { "context": "all_turns" }
        })))
    );
    assert!(!snapshot
        .resolve_reasoning("openai:responses", Some("deployment-alias-Future"),)
        .enabled());
}

#[test]
fn configured_mapping_keys_define_suffixes_and_overrides() {
    let value = json!({
        "reasoning_effort": {
            "api_formats": {
                "openai:chat": {
                    "mappings": {
                        "low": { "reasoning_effort": "low" },
                        "medium": { "reasoning_effort": "medium" },
                        "high": { "reasoning_effort": "high" },
                        "xhigh": { "reasoning_effort": "xhigh" },
                        "MAX": { "reasoning_effort": "xhigh" },
                        "fast": { "service_tier": "priority" },
                        "VendorFuture": { "keep": true }
                    }
                }
            }
        }
    });
    let settings =
        parse_reasoning_model_directive_settings(Some(&value)).expect("settings should parse");
    let suffixes = settings
        .api_format_suffixes("openai:chat")
        .expect("chat suffixes");
    assert_eq!(
        suffixes.iter().map(String::as_str).collect::<Vec<_>>(),
        vec![
            "VendorFuture",
            "fast",
            "high",
            "low",
            "max",
            "medium",
            "xhigh"
        ]
    );
    let mappings = settings
        .api_format_mappings("openai:chat")
        .expect("chat mappings");
    assert_eq!(mappings.len(), 7);
    assert_eq!(mappings["max"], json!({ "reasoning_effort": "xhigh" }));
    assert_eq!(mappings["VendorFuture"], json!({ "keep": true }));
}

#[test]
fn explicit_openai_suffix_allowlist_never_reenables_disabled_efforts() {
    let cases = [
        vec!["minimal", "low", "medium", "high", "xhigh", "max", "fast"],
        vec!["none", "low", "medium", "high", "xhigh", "max", "fast"],
        vec!["low", "medium", "high", "xhigh", "max", "fast"],
    ];

    for expected in cases {
        let expected_suffixes = expected
            .iter()
            .copied()
            .map(str::to_string)
            .collect::<std::collections::BTreeSet<_>>();
        let value = json!({
            "reasoning_effort": {
                "api_formats": {
                    "openai:responses": {
                        "suffixes": expected
                    }
                }
            }
        });
        let settings =
            parse_reasoning_model_directive_settings(Some(&value)).expect("settings should parse");
        let suffixes = settings
            .api_format_suffixes("openai:responses")
            .expect("Responses suffixes");

        assert_eq!(suffixes, &expected_suffixes);
    }
}
