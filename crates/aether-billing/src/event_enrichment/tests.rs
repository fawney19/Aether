use aether_billing_contracts::StoredBillingModelContext;
use aether_usage_contracts::facts::UsageBodyCaptureState;
use aether_usage_contracts::{UsageEvent, UsageEventData, UsageEventType};
use async_trait::async_trait;
use serde_json::json;
use serde_json::Value;

use super::{
    enrich_usage_event_with_billing, usage_event_processing_tiers, BillingModelContextLookup,
};

struct TestLookup {
    name_context: Option<StoredBillingModelContext>,
    model_id_context: Option<StoredBillingModelContext>,
}

#[async_trait]
impl BillingModelContextLookup for TestLookup {
    async fn find_billing_model_context_by_model_id(
        &self,
        _provider_id: &str,
        _provider_api_key_id: Option<&str>,
        _model_id: &str,
    ) -> Result<Option<StoredBillingModelContext>, aether_data_types::DataLayerError> {
        Ok(self.model_id_context.clone())
    }

    async fn find_billing_model_context(
        &self,
        _provider_id: &str,
        _provider_api_key_id: Option<&str>,
        _global_model_name: &str,
    ) -> Result<Option<StoredBillingModelContext>, aether_data_types::DataLayerError> {
        Ok(self.name_context.clone())
    }
}

#[tokio::test]
async fn unmetered_session_audit_does_not_fabricate_tokens_or_request_cost() {
    let lookup = TestLookup {
        name_context: None,
        model_id_context: None,
    };
    let mut event = UsageEvent::new(
        UsageEventType::Completed,
        "req-live-unmetered",
        UsageEventData {
            provider_name: "OpenAI".to_string(),
            provider_id: Some("provider-live".to_string()),
            model: "gpt-live".to_string(),
            input_tokens: Some(0),
            output_tokens: Some(0),
            total_tokens: Some(0),
            total_cost_usd: Some(0.0),
            actual_total_cost_usd: Some(0.0),
            request_metadata: Some(json!({"usage_available": false})),
            ..UsageEventData::default()
        },
    );

    enrich_usage_event_with_billing(&lookup, &mut event)
        .await
        .expect("unmetered session audit should be accepted");

    assert_eq!(event.data.input_tokens, None);
    assert_eq!(event.data.output_tokens, None);
    assert_eq!(event.data.total_tokens, None);
    assert_eq!(event.data.total_cost_usd, None);
    assert_eq!(event.data.actual_total_cost_usd, None);
}

#[tokio::test]
async fn authoritative_realtime_audio_tokens_are_visible_but_not_text_priced() {
    let lookup = TestLookup {
        name_context: None,
        model_id_context: None,
    };
    let mut event = UsageEvent::new(
        UsageEventType::Completed,
        "req-realtime-audio",
        UsageEventData {
            provider_name: "OpenAI".to_string(),
            provider_id: Some("provider-realtime".to_string()),
            model: "gpt-realtime".to_string(),
            input_tokens: Some(120),
            output_tokens: Some(40),
            total_tokens: Some(160),
            request_metadata: Some(json!({
                "usage_available": true,
                "usage_pricing_available": false,
            })),
            ..UsageEventData::default()
        },
    );

    enrich_usage_event_with_billing(&lookup, &mut event)
        .await
        .expect("unsupported audio pricing should not fail enrichment");

    assert_eq!(event.data.input_tokens, Some(120));
    assert_eq!(event.data.output_tokens, Some(40));
    assert_eq!(event.data.total_tokens, Some(160));
    assert_eq!(event.data.total_cost_usd, None);
    assert_eq!(event.data.actual_total_cost_usd, None);
}

#[test]
fn processing_tier_fact_uses_final_provider_request_body() {
    let data = UsageEventData {
        provider_request_body: Some(json!({"service_tier": "Priority"})),
        response_body: Some(json!({"service_tier": "priority"})),
        request_metadata: Some(json!({
            "provider_service_tier": "batch",
            "provider_actual_service_tier": "Default"
        })),
        ..UsageEventData::default()
    };

    let tiers = usage_event_processing_tiers(&data);

    assert_eq!(tiers.requested.as_deref(), Some("priority"));
}

#[test]
fn processing_tier_facts_recognize_anthropic_fast_speed() {
    let data = UsageEventData {
        provider_request_body: Some(json!({"speed": "fast"})),
        response_body: Some(json!({
            "usage": {"speed": "fast", "service_tier": "standard"}
        })),
        ..UsageEventData::default()
    };

    let tiers = usage_event_processing_tiers(&data);

    assert_eq!(tiers.requested.as_deref(), Some("fast"));
}

#[test]
fn processing_tier_does_not_fall_back_to_stale_metadata_when_body_is_present() {
    let data = UsageEventData {
        provider_request_body: Some(json!({"model": "gpt-5"})),
        response_body: Some(json!({"service_tier": "priority"})),
        request_metadata: Some(json!({
            "provider_service_tier": "priority",
            "provider_actual_service_tier": "priority"
        })),
        ..UsageEventData::default()
    };

    let tiers = usage_event_processing_tiers(&data);

    assert_eq!(tiers.requested, None);
}

#[test]
fn processing_tier_uses_request_derived_metadata_when_body_capture_was_disabled() {
    let data = UsageEventData {
        provider_request_body: None,
        provider_request_body_state: Some(UsageBodyCaptureState::Disabled),
        response_body: Some(json!({"service_tier": "flex"})),
        request_metadata: Some(json!({
            "provider_service_tier": "priority",
            "provider_actual_service_tier": "flex"
        })),
        ..UsageEventData::default()
    };

    let tiers = usage_event_processing_tiers(&data);

    assert_eq!(tiers.requested.as_deref(), Some("priority"));
}

#[test]
fn processing_tier_does_not_use_metadata_or_response_when_final_request_body_is_missing() {
    let data = UsageEventData {
        provider_request_body: None,
        provider_request_body_state: Some(UsageBodyCaptureState::None),
        response_body: Some(json!({"service_tier": "priority"})),
        request_metadata: Some(json!({
            "provider_service_tier": "priority",
            "provider_actual_service_tier": "priority"
        })),
        ..UsageEventData::default()
    };

    let tiers = usage_event_processing_tiers(&data);

    assert_eq!(tiers.requested, None);
}

#[test]
fn processing_tier_uses_request_derived_metadata_when_body_capture_was_truncated() {
    let data = UsageEventData {
        provider_request_body: Some(json!({
            "truncated": true,
            "reason": "body_capture_limit_exceeded",
            "max_bytes": 128,
            "source_bytes": 4096,
            "value_kind": "object"
        })),
        provider_request_body_state: Some(UsageBodyCaptureState::Truncated),
        response_body: Some(json!({"service_tier": "default"})),
        request_metadata: Some(json!({
            "provider_service_tier": "priority",
            "provider_actual_service_tier": "default"
        })),
        ..UsageEventData::default()
    };

    let tiers = usage_event_processing_tiers(&data);

    assert_eq!(tiers.requested.as_deref(), Some("priority"));
}

#[tokio::test]
async fn settlement_uses_effective_gpt_5_6_cache_ttl_after_body_capture() {
    let lookup = TestLookup {
        name_context: Some(
            StoredBillingModelContext::new(
                "provider-1".to_string(),
                Some("pay_as_you_go".to_string()),
                Some("key-1".to_string()),
                None,
                Some(60),
                "global-model-1".to_string(),
                "gpt-5.6-sol".to_string(),
                None,
                None,
                Some(json!({
                    "tiers": [{
                        "up_to": null,
                        "input_price_per_1m": 5.0,
                        "output_price_per_1m": 30.0,
                        "cache_creation_price_per_1m": 6.25,
                        "cache_read_price_per_1m": 0.5,
                        "cache_ttl_pricing": [{
                            "ttl_minutes": 60,
                            "cache_creation_price_per_1m": 100.0,
                            "cache_read_price_per_1m": 100.0
                        }]
                    }]
                })),
                Some("model-1".to_string()),
                Some("gpt-5.6-sol".to_string()),
                None,
                None,
                None,
            )
            .expect("billing context should build"),
        ),
        model_id_context: None,
    };

    for (request_id, provider_request_body, request_metadata) in [
        (
            "req-cache-body",
            Some(json!({"model": "gpt-5.6-sol"})),
            None,
        ),
        (
            "req-cache-metadata",
            None,
            Some(json!({"provider_cache_ttl_minutes": 30})),
        ),
    ] {
        let mut event = UsageEvent::new(
            UsageEventType::Completed,
            request_id,
            UsageEventData {
                provider_name: "OpenAI".to_string(),
                model: "gpt-5.6-sol".to_string(),
                target_model: Some("gpt-5.6-sol".to_string()),
                provider_id: Some("provider-1".to_string()),
                provider_api_key_id: Some("key-1".to_string()),
                request_type: Some("chat".to_string()),
                api_format: Some("openai:responses".to_string()),
                endpoint_api_format: Some("openai:responses".to_string()),
                provider_request_body,
                request_metadata,
                input_tokens: Some(1_000_000),
                cache_creation_input_tokens: Some(1_000_000),
                status_code: Some(200),
                ..UsageEventData::default()
            },
        );

        enrich_usage_event_with_billing(&lookup, &mut event)
            .await
            .expect("billing should succeed");

        let snapshot = event
            .data
            .request_metadata
            .as_ref()
            .and_then(|value| value.get("billing_snapshot"))
            .expect("billing snapshot should exist");
        assert_eq!(
            snapshot
                .get("resolved_dimensions")
                .and_then(|value| value.get("cache_ttl_minutes")),
            Some(&json!(30))
        );
        assert_eq!(
            snapshot
                .get("resolved_variables")
                .and_then(|value| value.get("cache_creation_price_per_1m")),
            Some(&json!(6.25))
        );
        assert_eq!(event.data.total_cost_usd, Some(6.25));
    }
}

#[tokio::test]
async fn enriches_completed_usage_event_with_billing_snapshot() {
    let lookup = TestLookup {
        name_context: Some(
            StoredBillingModelContext::new(
                "provider-1".to_string(),
                Some("pay_as_you_go".to_string()),
                Some("key-1".to_string()),
                Some(json!({"openai:chat": 0.5})),
                Some(60),
                "global-model-1".to_string(),
                "gpt-5".to_string(),
                None,
                Some(0.02),
                Some(json!({"tiers":[{"up_to":null,"input_price_per_1m":3.0,"output_price_per_1m":15.0,"cache_creation_price_per_1m":3.75,"cache_read_price_per_1m":0.30}]})),
                Some("model-1".to_string()),
                Some("gpt-5-upstream".to_string()),
                None,
                None,
                None,
            )
            .expect("billing context should build"),
        ),
        model_id_context: None,
    };
    let mut event = UsageEvent::new(
        UsageEventType::Completed,
        "req-billing-1",
        UsageEventData {
            provider_name: "OpenAI".to_string(),
            model: "gpt-5".to_string(),
            provider_id: Some("provider-1".to_string()),
            provider_api_key_id: Some("key-1".to_string()),
            request_type: Some("chat".to_string()),
            api_format: Some("openai:chat".to_string()),
            endpoint_api_format: Some("openai:chat".to_string()),
            input_tokens: Some(1_000),
            output_tokens: Some(500),
            cache_read_input_tokens: Some(100),
            status_code: Some(200),
            ..UsageEventData::default()
        },
    );

    enrich_usage_event_with_billing(&lookup, &mut event)
        .await
        .expect("billing should succeed");

    assert!(event.data.total_cost_usd.unwrap_or_default() > 0.0);
    assert!(event.data.actual_total_cost_usd.unwrap_or_default() > 0.0);
    assert_eq!(
        event
            .data
            .request_metadata
            .as_ref()
            .and_then(|value| value.get("billing_snapshot"))
            .and_then(|value| value.get("status"))
            .and_then(Value::as_str),
        Some("complete")
    );
}

#[tokio::test]
async fn openai_fast_usage_without_overlay_inherits_global_model_pricing() {
    let lookup = TestLookup {
        name_context: Some(
            StoredBillingModelContext::new(
                "provider-1".to_string(),
                Some("pay_as_you_go".to_string()),
                Some("key-1".to_string()),
                None,
                None,
                "global-model-1".to_string(),
                "gpt-5.6-sol".to_string(),
                None,
                None,
                Some(json!({
                    "tiers": [{
                        "up_to": null,
                        "input_price_per_1m": 3.0,
                        "output_price_per_1m": 15.0
                    }]
                })),
                Some("model-1".to_string()),
                Some("gpt-5.6-sol".to_string()),
                None,
                None,
                None,
            )
            .expect("billing context should build"),
        ),
        model_id_context: None,
    };
    let mut event = UsageEvent::new(
        UsageEventType::Completed,
        "req-fast-global-fallback",
        UsageEventData {
            provider_name: "OpenAI".to_string(),
            model: "gpt-5.6-sol".to_string(),
            target_model: Some("gpt-5.6-sol".to_string()),
            provider_id: Some("provider-1".to_string()),
            provider_api_key_id: Some("key-1".to_string()),
            request_type: Some("chat".to_string()),
            api_format: Some("openai:responses".to_string()),
            endpoint_api_format: Some("openai:responses".to_string()),
            // OpenAI calls the Fast request tier `priority` on the wire.
            provider_request_body: Some(json!({
                "model": "gpt-5.6-sol",
                "service_tier": "priority"
            })),
            input_tokens: Some(1_000_000),
            status_code: Some(200),
            ..UsageEventData::default()
        },
    );

    enrich_usage_event_with_billing(&lookup, &mut event)
        .await
        .expect("billing should succeed");

    assert_eq!(event.data.total_cost_usd, Some(3.0));
    let metadata = event.data.request_metadata.as_ref().expect("metadata");
    assert_eq!(
        metadata.pointer("/billing_snapshot/status"),
        Some(&json!("complete"))
    );
    let pricing = metadata
        .pointer("/settlement_snapshot/pricing_snapshot")
        .expect("settlement pricing snapshot");
    assert_eq!(pricing["billing_processing_tier"], "priority");
    assert_eq!(pricing["pricing_source"], "global_default");
    assert_eq!(pricing["tiered_pricing_source"], "global_default");
    assert_eq!(
        pricing["tiered_pricing"]["tiers"][0]["input_price_per_1m"],
        3.0
    );
}

#[tokio::test]
async fn settlement_uses_requested_processing_tier_catalog_and_ignores_response_tier() {
    let lookup = TestLookup {
        name_context: Some(
            StoredBillingModelContext::new(
                "provider-1".to_string(),
                Some("pay_as_you_go".to_string()),
                Some("key-1".to_string()),
                None,
                Some(60),
                "global-model-1".to_string(),
                "gpt-5.6".to_string(),
                None,
                None,
                Some(json!({
                    "tiers": [{"up_to": null, "input_price_per_1m": 5.0, "output_price_per_1m": 30.0}],
                    "processing_tiers": {
                        "flex": {"price_multiplier": 0.5}
                    }
                })),
                Some("model-1".to_string()),
                Some("gpt-5.6-upstream".to_string()),
                None,
                None,
                Some(json!({
                    "processing_tiers": {
                        "priority": {"tiers": [{"up_to": 272000, "input_price_per_1m": 10.0, "output_price_per_1m": 60.0}]}
                    }
                })),
            )
            .expect("billing context should build"),
        ),
        model_id_context: None,
    };
    let mut event = UsageEvent::new(
        UsageEventType::Completed,
        "req-billing-tier-1",
        UsageEventData {
            provider_name: "OpenAI".to_string(),
            model: "gpt-5.6".to_string(),
            provider_id: Some("provider-1".to_string()),
            provider_api_key_id: Some("key-1".to_string()),
            request_type: Some("chat".to_string()),
            api_format: Some("openai:responses".to_string()),
            endpoint_api_format: Some("openai:responses".to_string()),
            provider_request_body: Some(json!({"service_tier": "priority"})),
            response_body: Some(json!({"service_tier": "priority"})),
            request_metadata: Some(json!({
                "provider_service_tier": "priority",
                "provider_actual_service_tier": "flex"
            })),
            input_tokens: Some(1_000),
            output_tokens: Some(100),
            status_code: Some(200),
            ..UsageEventData::default()
        },
    );

    enrich_usage_event_with_billing(&lookup, &mut event)
        .await
        .expect("billing should succeed");

    let pricing_snapshot = event
        .data
        .request_metadata
        .as_ref()
        .and_then(|value| value.pointer("/settlement_snapshot/pricing_snapshot"))
        .expect("settlement pricing snapshot should exist");
    assert_eq!(pricing_snapshot["requested_processing_tier"], "priority");
    assert!(pricing_snapshot["actual_processing_tier"].is_null());
    assert_eq!(pricing_snapshot["billing_processing_tier"], "priority");
    assert_eq!(
        pricing_snapshot["tiered_pricing_source"],
        "provider_override"
    );
    assert_eq!(
        pricing_snapshot["processing_tier_price_multiplier"],
        Value::Null
    );
    assert_eq!(
        pricing_snapshot["tiered_pricing"]["tiers"][0]["input_price_per_1m"],
        10.0
    );
    // The response fact remains available for audit, but does not influence settlement.
    assert_eq!(
        event
            .data
            .request_metadata
            .as_ref()
            .and_then(|value| value.get("provider_actual_service_tier")),
        Some(&json!("flex"))
    );
    assert_eq!(
        event
            .data
            .request_metadata
            .as_ref()
            .and_then(|value| { value.pointer("/billing_dimensions/actual_processing_tier") }),
        Some(&Value::Null)
    );
}

#[tokio::test]
async fn requested_processing_catalog_controls_image_price_with_independent_fixed_price() {
    let lookup = TestLookup {
        name_context: Some(
            StoredBillingModelContext::new(
                "provider-1".to_string(),
                Some("pay_as_you_go".to_string()),
                Some("key-1".to_string()),
                None,
                None,
                "global-image-1".to_string(),
                "gpt-image-2".to_string(),
                None,
                Some(0.01),
                Some(json!({
                    "image_output_price_default": 0.1,
                    "processing_tiers": {
                        "flex": {"image_output_price_default": 0.2}
                    }
                })),
                Some("model-image-1".to_string()),
                Some("gpt-image-2".to_string()),
                None,
                Some(0.02),
                Some(json!({
                    "processing_tiers": {
                        "priority": {"image_output_price_default": 0.4}
                    }
                })),
            )
            .expect("billing context should build"),
        ),
        model_id_context: None,
    };
    let mut event = UsageEvent::new(
        UsageEventType::Completed,
        "req-image-processing-tier-1",
        UsageEventData {
            provider_name: "OpenAI Image".to_string(),
            model: "gpt-image-2".to_string(),
            provider_id: Some("provider-1".to_string()),
            provider_api_key_id: Some("key-1".to_string()),
            request_type: Some("image".to_string()),
            api_format: Some("openai:image".to_string()),
            endpoint_api_format: Some("openai:image".to_string()),
            provider_request_body: Some(json!({"service_tier": "priority"})),
            request_metadata: Some(json!({
                "provider_actual_service_tier": "flex",
                "dimensions": {"image_count": 2}
            })),
            status_code: Some(200),
            ..UsageEventData::default()
        },
    );

    enrich_usage_event_with_billing(&lookup, &mut event)
        .await
        .expect("billing should succeed");

    assert_eq!(event.data.total_cost_usd, Some(0.84));
    assert_eq!(event.data.actual_total_cost_usd, Some(0.84));
    let metadata = event.data.request_metadata.as_ref().expect("metadata");
    let pricing = metadata
        .pointer("/settlement_snapshot/pricing_snapshot")
        .expect("pricing snapshot");
    assert_eq!(pricing["billing_processing_tier"], "priority");
    assert_eq!(pricing["tiered_pricing_source"], "provider_override");
    assert_eq!(pricing["price_per_request_source"], "provider_override");
    assert_eq!(pricing["pricing_source"], "provider_override");
    assert_eq!(
        metadata
            .pointer("/billing_snapshot/resolved_variables/image_output_price_per_image")
            .and_then(Value::as_f64),
        Some(0.4)
    );
    assert_eq!(
        metadata
            .pointer("/billing_snapshot/cost_breakdown/image_output_cost")
            .and_then(Value::as_f64),
        Some(0.8)
    );
    assert_eq!(
        metadata
            .pointer("/billing_snapshot/cost_breakdown/request_cost")
            .and_then(Value::as_f64),
        Some(0.04)
    );
}

#[tokio::test]
async fn image_usage_uses_image_count_for_request_cost() {
    let lookup = TestLookup {
        name_context: Some(
            StoredBillingModelContext::new(
                "provider-1".to_string(),
                Some("pay_as_you_go".to_string()),
                Some("key-1".to_string()),
                None,
                None,
                "global-image-1".to_string(),
                "gpt-image-2".to_string(),
                None,
                Some(0.02),
                None,
                Some("model-image-1".to_string()),
                Some("gpt-image-2".to_string()),
                None,
                None,
                None,
            )
            .expect("billing context should build"),
        ),
        model_id_context: None,
    };
    let mut event = UsageEvent::new(
        UsageEventType::Completed,
        "req-image-billing-1",
        UsageEventData {
            provider_name: "OpenAI Image".to_string(),
            model: "gpt-image-2".to_string(),
            provider_id: Some("provider-1".to_string()),
            provider_api_key_id: Some("key-1".to_string()),
            request_type: Some("chat".to_string()),
            api_format: Some("openai:chat".to_string()),
            endpoint_api_format: Some("openai:image".to_string()),
            request_metadata: Some(json!({
                "dimensions": {
                    "image_count": 3
                }
            })),
            status_code: Some(200),
            ..UsageEventData::default()
        },
    );

    enrich_usage_event_with_billing(&lookup, &mut event)
        .await
        .expect("billing should succeed");

    assert_eq!(event.data.total_cost_usd, Some(0.06));
    assert_eq!(event.data.actual_total_cost_usd, Some(0.06));
    assert_eq!(
        event
            .data
            .request_metadata
            .as_ref()
            .and_then(|value| value.get("billing_dimensions"))
            .and_then(|value| value.get("request_count"))
            .and_then(Value::as_i64),
        Some(3)
    );
    assert_eq!(
        event
            .data
            .request_metadata
            .as_ref()
            .and_then(|value| value.get("billing_dimensions"))
            .and_then(|value| value.get("image_count"))
            .and_then(Value::as_i64),
        Some(3)
    );
    assert_eq!(
        event
            .data
            .request_metadata
            .as_ref()
            .and_then(|value| value.get("billing_dimensions"))
            .and_then(|value| value.get("effective_task_type"))
            .and_then(Value::as_str),
        Some("image")
    );
}

#[tokio::test]
async fn image_usage_uses_configured_output_price_matrix() {
    let lookup = TestLookup {
        name_context: Some(
            StoredBillingModelContext::new(
                "provider-1".to_string(),
                Some("pay_as_you_go".to_string()),
                Some("key-1".to_string()),
                None,
                None,
                "global-image-1".to_string(),
                "gpt-image-2".to_string(),
                None,
                None,
                Some(json!({
                    "tiers": [{
                        "up_to": null,
                        "input_price_per_1m": 5.0,
                        "output_price_per_1m": 30.0,
                        "cache_read_price_per_1m": 1.25
                    }],
                    "image_output_price_default": 0.01,
                    "image_output_prices": {
                        "1024x1024": {"low": 0.006, "medium": 0.053, "high": 0.211},
                        "1536x1024": {"low": 0.005, "medium": 0.041, "high": 0.165},
                        "1024x1536": {"low": 0.005, "medium": 0.041, "high": 0.165}
                    }
                })),
                Some("model-image-1".to_string()),
                Some("gpt-image-2".to_string()),
                None,
                None,
                None,
            )
            .expect("billing context should build"),
        ),
        model_id_context: None,
    };
    let mut event = UsageEvent::new(
        UsageEventType::Completed,
        "req-image-billing-matrix-1",
        UsageEventData {
            provider_name: "OpenAI Image".to_string(),
            model: "gpt-image-2".to_string(),
            provider_id: Some("provider-1".to_string()),
            provider_api_key_id: Some("key-1".to_string()),
            request_type: Some("chat".to_string()),
            api_format: Some("openai:chat".to_string()),
            endpoint_api_format: Some("openai:image".to_string()),
            request_metadata: Some(json!({
                "dimensions": {
                    "image_count": 2,
                    "image_size": "1536x1024",
                    "image_quality": "medium",
                    "image_output_format": "png"
                }
            })),
            status_code: Some(200),
            ..UsageEventData::default()
        },
    );

    enrich_usage_event_with_billing(&lookup, &mut event)
        .await
        .expect("billing should succeed");

    assert_eq!(event.data.total_cost_usd, Some(0.082));
    assert_eq!(event.data.actual_total_cost_usd, Some(0.082));
    let metadata = event.data.request_metadata.as_ref().expect("metadata");
    assert_eq!(
        metadata
            .get("billing_dimensions")
            .and_then(|value| value.get("image_price_key"))
            .and_then(Value::as_str),
        Some("1536x1024:medium")
    );
    assert_eq!(
        metadata
            .get("billing_snapshot")
            .and_then(|value| value.get("resolved_variables"))
            .and_then(|value| value.get("image_output_price_per_image"))
            .and_then(Value::as_f64),
        Some(0.041)
    );
    assert_eq!(
        metadata
            .get("billing_snapshot")
            .and_then(|value| value.get("cost_breakdown"))
            .and_then(|value| value.get("image_output_cost"))
            .and_then(Value::as_f64),
        Some(0.082)
    );
}

#[tokio::test]
async fn cancelled_usage_bills_only_configured_request_fee() {
    for (request_type, request_price) in
        [("chat", None), ("chat", Some(0.02)), ("image", Some(0.02))]
    {
        let lookup = TestLookup {
        name_context: Some(
            StoredBillingModelContext::new(
                "provider-1".to_string(),
                Some("pay_as_you_go".to_string()),
                Some("key-1".to_string()),
                Some(json!({"openai:responses": 0.5})),
                Some(60),
                "global-model-1".to_string(),
                "gpt-5".to_string(),
                None,
                request_price,
                Some(json!({"tiers":[{"up_to":null,"input_price_per_1m":3.0,"output_price_per_1m":15.0,"cache_creation_price_per_1m":3.75,"cache_read_price_per_1m":0.30}]})),
                Some("model-1".to_string()),
                Some("gpt-5-upstream".to_string()),
                None,
                None,
                None,
            )
            .expect("billing context should build"),
        ),
        model_id_context: None,
    };
        let mut event = UsageEvent::new(
            UsageEventType::Cancelled,
            "req-billing-cancelled-1",
            UsageEventData {
                provider_name: "OpenAI".to_string(),
                model: "gpt-5".to_string(),
                provider_id: Some("provider-1".to_string()),
                provider_api_key_id: Some("key-1".to_string()),
                request_type: Some(request_type.to_string()),
                api_format: Some("openai:responses".to_string()),
                endpoint_api_format: Some("openai:responses".to_string()),
                input_tokens: Some(1_000),
                output_tokens: Some(500),
                cache_read_input_tokens: Some(100),
                status_code: Some(499),
                request_metadata: Some(json!({"cancelled_request_fee": true, "image_count": 3})),
                ..UsageEventData::default()
            },
        );

        enrich_usage_event_with_billing(&lookup, &mut event)
            .await
            .expect("billing should succeed");

        let expected_cost = request_price.unwrap_or(0.0);
        assert_eq!(event.data.total_cost_usd, Some(expected_cost));
        assert_eq!(event.data.actual_total_cost_usd, Some(expected_cost * 0.5));
        assert_eq!(event.data.input_tokens, Some(1_000));
        assert_eq!(event.data.output_tokens, Some(500));
        let metadata = event.data.request_metadata.as_ref().unwrap();
        assert_eq!(
            aether_usage_contracts::facts::cancelled_request_fee_is_billable(Some(metadata)),
            request_price.is_some()
        );
        if request_price.is_some() {
            assert_eq!(
                metadata.pointer("/billing_snapshot/cost_breakdown/request_cost"),
                Some(&json!(expected_cost))
            );
            assert_eq!(
                metadata.pointer("/billing_dimensions/input_tokens"),
                Some(&json!(0))
            );
            assert_eq!(
                metadata.pointer("/billing_dimensions/output_tokens"),
                Some(&json!(0))
            );
            assert_eq!(
                metadata.pointer("/billing_dimensions/cache_read_tokens"),
                Some(&json!(0))
            );
            assert_eq!(
                metadata.pointer("/billing_dimensions/request_count"),
                Some(&json!(1))
            );
        } else {
            assert!(metadata.get("billing_snapshot").is_none());
        }
    }
}

#[tokio::test]
async fn failed_usage_event_remains_unbilled() {
    let lookup = TestLookup {
        name_context: None,
        model_id_context: None,
    };
    let mut event = UsageEvent::new(
        UsageEventType::Failed,
        "req-billing-failed-1",
        UsageEventData {
            provider_name: "OpenAI".to_string(),
            model: "gpt-5".to_string(),
            provider_id: Some("provider-1".to_string()),
            provider_api_key_id: Some("key-1".to_string()),
            request_type: Some("chat".to_string()),
            input_tokens: Some(1_000),
            output_tokens: Some(500),
            status_code: Some(500),
            ..UsageEventData::default()
        },
    );

    enrich_usage_event_with_billing(&lookup, &mut event)
        .await
        .expect("billing should succeed");

    assert_eq!(event.data.total_cost_usd, Some(0.0));
    assert_eq!(event.data.actual_total_cost_usd, Some(0.0));
    assert!(event.data.request_metadata.is_none());
}

#[tokio::test]
async fn enriches_by_provider_model_id_before_name_fallback() {
    let blank_name_context = StoredBillingModelContext::new(
        "provider-1".to_string(),
        Some("pay_as_you_go".to_string()),
        Some("key-1".to_string()),
        None,
        Some(60),
        "global-model-blank".to_string(),
        "claude-sonnet-4-6".to_string(),
        None,
        None,
        None,
        Some("model-blank".to_string()),
        Some("claude-sonnet-4-6".to_string()),
        None,
        None,
        None,
    )
    .expect("blank billing context should build");
    let priced_model_context = StoredBillingModelContext::new(
        "provider-1".to_string(),
        Some("pay_as_you_go".to_string()),
        Some("key-1".to_string()),
        None,
        Some(60),
        "global-model-priced".to_string(),
        "claude-sonnet-4-6".to_string(),
        None,
        None,
        None,
        Some("model-priced".to_string()),
        Some("claude-sonnet-4-6".to_string()),
        None,
        None,
        Some(json!({"tiers":[{"up_to":null,"input_price_per_1m":3.0,"output_price_per_1m":15.0}]})),
    )
    .expect("priced billing context should build");
    let lookup = TestLookup {
        name_context: Some(blank_name_context),
        model_id_context: Some(priced_model_context),
    };
    let mut event = UsageEvent::new(
        UsageEventType::Completed,
        "req-billing-model-id-1",
        UsageEventData {
            provider_name: "NekoCode".to_string(),
            model: "claude-sonnet-4-6".to_string(),
            model_id: Some("model-priced".to_string()),
            provider_id: Some("provider-1".to_string()),
            provider_api_key_id: Some("key-1".to_string()),
            request_type: Some("chat".to_string()),
            input_tokens: Some(1_000),
            output_tokens: Some(500),
            status_code: Some(200),
            ..UsageEventData::default()
        },
    );

    enrich_usage_event_with_billing(&lookup, &mut event)
        .await
        .expect("billing should succeed");

    assert!(event.data.total_cost_usd.unwrap_or_default() > 0.0);
    assert_eq!(
        event
            .data
            .request_metadata
            .as_ref()
            .and_then(|value| value.get("billing_snapshot"))
            .and_then(|value| value.get("status"))
            .and_then(Value::as_str),
        Some("complete")
    );
}
