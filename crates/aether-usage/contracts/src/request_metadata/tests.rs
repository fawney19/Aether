use crate::facts::UsageBodyCaptureState;
use aether_contracts::{ExecutionPlan, RequestBody};
use serde_json::{json, Value};
use std::collections::BTreeMap;

use super::{
    attach_client_request_body_metadata, attach_provider_actual_service_tier_metadata,
    attach_provider_request_body_metadata, attach_provider_response_body_metadata,
    attach_provider_response_model_metadata, build_usage_request_metadata_seed,
    merge_usage_request_metadata, merge_usage_request_metadata_owned,
    refresh_provider_response_body_metadata, refresh_provider_response_model_metadata,
    retain_first_byte_request_metadata, sanitize_usage_request_metadata,
    sanitize_usage_request_metadata_ref,
};

fn sample_plan() -> ExecutionPlan {
    ExecutionPlan {
        target: Default::default(),
        request_id: "req-1".to_string(),
        candidate_id: Some("cand-1".to_string()),
        provider_name: Some("OpenAI".to_string()),
        provider_id: "provider-1".to_string(),
        endpoint_id: "endpoint-1".to_string(),
        key_id: "key-1".to_string(),
        method: "POST".to_string(),
        url: "https://example.com/v1/chat/completions".to_string(),
        headers: BTreeMap::new(),
        content_type: None,
        content_encoding: None,
        body: RequestBody::from_json(json!({"model": "gpt-5"})),
        stream: false,
        client_api_format: "openai:chat".to_string(),
        provider_api_format: "openai:chat".to_string(),
        model_name: Some("gpt-5".to_string()),
        proxy: None,
        transport_profile: None,
        timeouts: None,
    }
}

#[test]
fn sanitizes_request_metadata_to_allowlist() {
    let metadata = sanitize_usage_request_metadata(Some(json!({
        "request_id": "req-1",
        "provider_id": "provider-1",
        "provider_name": "OpenAI",
        "model": "gpt-5",
        "candidate_index": 2,
        "trace_id": "trace-1",
        "client_ip": "203.0.113.8",
        "user_agent": "Claude-Code/1.0",
        "client_requested_stream": false,
        "upstream_is_stream": true,
        "api_key_is_standalone": true,
        "provider_request_body_base64_bytes": 512,
        "provider_response_body_base64_bytes": 1024,
        "client_response_body_base64_bytes": 2048,
        "end_to_end_time_ms": 10626,
        "end_to_end_first_byte_time_ms": 10120,
        "transport_error": true,
        "transport_error_type": "connect_timeout",
        "body_size": {
            "client_request_body": "1 KB",
            "provider_request_body": "4 KB",
            "provider_over_client": "4x"
        },
        "billing_snapshot": {"status": "complete"},
        "billing_snapshot_schema_version": "2.0",
        "billing_snapshot_status": "complete",
        "model_id": "model-1",
        "global_model_id": "global-model-1",
        "global_model_name": "gpt-5",
        "dimensions": {"total_input_context": 10},
        "routing_candidate_skip_reason": "provider_request_body_build_failed",
        "routing_failure_diagnostic": {
            "kind": "request_body_build",
            "path": "$.reasoning.summary",
            "message": "invalid reasoning summary",
            "safe_to_show": true
        },
        "rate_multiplier": 1.25,
        "is_free_tier": false,
        "input_price_per_1m": 3.0,
        "output_price_per_1m": 15.0,
        "cache_creation_price_per_1m": 3.75,
        "cache_read_price_per_1m": 0.3,
        "price_per_request": 0.02,
        "stage_timings_ms": {"planning": 12},
        "db_timings_ms": {"query": "SELECT credential"},
        "original_headers": {"authorization": "Bearer secret"},
        "original_request_body": {"messages": []},
        "provider_request_headers": {"authorization": "Bearer secret"},
        "upstream_url": "https://example.com/v1/chat/completions"
    })))
    .expect("metadata should remain");

    assert_eq!(
        metadata,
        json!({
            "trace_id": "trace-1",
            "client_ip": "203.0.113.8",
            "client_family": "claude_code",
            "client_requested_stream": false,
            "upstream_is_stream": true,
            "api_key_is_standalone": true,
            "provider_request_body_base64_bytes": 512,
            "provider_response_body_base64_bytes": 1024,
            "client_response_body_base64_bytes": 2048,
            "end_to_end_time_ms": 10626,
            "end_to_end_first_byte_time_ms": 10120,
            "transport_error": true,
            "transport_error_type": "connect_timeout",
            "body_size": {
                "client_request_body": "1 KB",
                "provider_request_body": "4 KB",
                "provider_over_client": "4x"
            },
            "billing_snapshot": {"status": "complete"},
            "billing_snapshot_schema_version": "2.0",
            "billing_snapshot_status": "complete",
            "model_id": "model-1",
            "global_model_id": "global-model-1",
            "global_model_name": "gpt-5",
            "dimensions": {"total_input_context": 10},
            "routing_candidate_skip_reason": "provider_request_body_build_failed",
            "routing_failure_diagnostic": {
                "kind": "request_body_build",
                "path": "$.reasoning.summary"
            },
            "rate_multiplier": 1.25,
            "is_free_tier": false,
            "input_price_per_1m": 3.0,
            "output_price_per_1m": 15.0,
            "cache_creation_price_per_1m": 3.75,
            "cache_read_price_per_1m": 0.3,
            "price_per_request": 0.02
        })
    );
}

#[test]
fn first_byte_metadata_keeps_trace_context_and_drops_large_snapshots() {
    let metadata = retain_first_byte_request_metadata(Some(json!({
        "trace_id": "trace-first-byte",
        "client_ip": "203.0.113.8",
        "request_path": "/v1/chat/completions",
        "upstream_is_stream": true,
        "chat_pii_redaction": true,
        "proxy": {"mode": "manual", "node_id": "proxy-1"},
        "routing_group_billing_multiplier": 0.25,
        "billing_multiplier_snapshot": {"version": 1, "factors": {"routing_group": 0.25, "user_group": 2.0}, "multiplier": 0.5},
        "routing_group_id": "group-1",
        "routing_group_name": "默认调度策略",
        "billing_snapshot": {"dimensions": [1, 2, 3]},
        "settlement_snapshot": {"status": "pending"},
        "stage_timings_ms": {"planning": 12}
    })))
    .expect("first-byte metadata should remain");

    assert_eq!(
        metadata,
        json!({
            "trace_id": "trace-first-byte",
            "client_ip": "203.0.113.8",
            "request_path": "/v1/chat/completions",
            "request_path_and_query": "/v1/chat/completions",
            "upstream_is_stream": true,
            "chat_pii_redaction": true,
            "routing_group_billing_multiplier": 0.25,
            "billing_multiplier_snapshot": {"version": 1, "factors": {"routing_group": 0.25, "user_group": 2.0}, "multiplier": 0.5},
            "routing_group_id": "group-1",
            "routing_group_name": "默认调度策略"
        })
    );
}

#[test]
fn sanitizes_websocket_transport_metadata() {
    let metadata = sanitize_usage_request_metadata(Some(json!({
        "websocket_mode": true,
        "websocket_transport": "responses",
        "untrusted_field": "drop-me",
    })))
    .expect("WebSocket metadata should remain");

    assert_eq!(
        metadata,
        json!({
            "websocket_mode": true,
            "websocket_transport": "responses",
        })
    );
}

#[test]
fn sanitizes_plan_usage_reservation_deferred_as_a_boolean() {
    let metadata = sanitize_usage_request_metadata(Some(json!({
        "plan_usage_reservation_deferred": true,
    })))
    .expect("deferred marker should remain");
    assert_eq!(metadata, json!({"plan_usage_reservation_deferred": true}));

    assert!(sanitize_usage_request_metadata(Some(json!({
        "plan_usage_reservation_deferred": "true",
    })))
    .is_none());
}

#[test]
fn sanitizes_request_path_query_metadata() {
    let metadata = sanitize_usage_request_metadata(Some(json!({
        "request_path": "/v1beta/models/gemini-2.5-pro:streamGenerateContent?key=secret",
        "request_query_string": "key=secret&alt=sse&pageSize=10&token=hidden",
        "request_path_and_query": "/v1beta/models/gemini-2.5-pro:streamGenerateContent?key=secret&alt=sse&pageSize=10&token=hidden",
    })))
    .expect("metadata should remain");

    assert_eq!(
        metadata,
        json!({
            "request_path": "/v1beta/models/gemini-2.5-pro:streamGenerateContent",
            "request_query_string": "alt=sse&pageSize=10",
            "request_path_and_query": "/v1beta/models/gemini-2.5-pro:streamGenerateContent?alt=sse&pageSize=10",
        })
    );
}

#[test]
fn rejects_oversized_tokens_and_unknown_nested_objects() {
    assert!(sanitize_usage_request_metadata(Some(json!({
        "trace_id": "t".repeat(2_048),
        "billing_snapshot": {
            "payload": "x".repeat(32 * 1024)
        }
    })))
    .is_none());
}

#[test]
fn sanitizes_request_metadata_drops_tls_fingerprint() {
    assert!(sanitize_usage_request_metadata(Some(json!({
        "tls_fingerprint": {
            "incoming": {
                "source": "forwarded_header",
                "ja3": "incoming-ja3",
                "ja4": "incoming-ja4"
            },
            "outgoing": {
                "source": "aether_transport_config",
                "backend": "reqwest_rustls",
                "observed": false
            }
        },
        "untrusted_tls_fingerprint": {
            "ja3": "spoofed"
        }
    })))
    .is_none());
}

#[test]
fn routing_group_snapshot_survives_seed_and_sanitization() {
    for multiplier in [0.0, 0.25, 1.0, 2.5] {
        let context = json!({
            "routing_group_billing_multiplier": multiplier,
            "billing_multiplier_snapshot": {"version": 1, "factors": {"routing_group": multiplier, "user_group": 2.0}, "multiplier": multiplier * 2.0},
            "routing_group_id": "group-1",
            "routing_group_name": "请求时的分组",
            "rate_multiplier": 0.75,
            "routing_trace": {"untrusted": true}
        });
        let metadata = build_usage_request_metadata_seed(&sample_plan(), context.as_object())
            .expect("group snapshot should survive projection");
        assert_eq!(metadata["routing_group_billing_multiplier"], multiplier);
        assert_eq!(
            metadata["billing_multiplier_snapshot"],
            context["billing_multiplier_snapshot"]
        );
        assert_eq!(metadata["routing_group_id"], "group-1");
        assert_eq!(metadata["routing_group_name"], "请求时的分组");
        assert_eq!(metadata["rate_multiplier"], 0.75);
        assert!(metadata.get("routing_trace").is_none());
        assert_eq!(
            sanitize_usage_request_metadata(Some(metadata.clone())),
            Some(metadata)
        );
    }
    for multiplier in [json!(-1), json!("Infinity"), json!(f64::NAN)] {
        let context = json!({"routing_group_billing_multiplier": multiplier});
        let metadata = build_usage_request_metadata_seed(&sample_plan(), context.as_object())
            .expect(
                "invalid pricing must retain a marker instead of falling back to legacy billing",
            );
        assert_eq!(
            metadata.get("billing_multiplier_snapshot"),
            Some(&Value::Null)
        );
        assert!(crate::facts::billing_multiplier_snapshot(Some(&metadata)).is_err());
    }
}

#[test]
fn builds_seed_from_context_and_allowlisted_metadata_only() {
    let metadata = build_usage_request_metadata_seed(
        &sample_plan(),
        Some(
            json!({
                "request_id": "req-1",
                "candidate_index": 0,
                "client_requested_stream": false,
                "upstream_is_stream": true,
                "api_key_is_standalone": true,
                "end_to_end_time_ms": 10626,
                "end_to_end_first_byte_time_ms": 10120,
                "transport_error": true,
                "transport_error_type": "connect_timeout",
                "provider_id": "provider-1",
                "model_id": "model-1",
                "global_model_id": "global-model-1",
                "global_model_name": "gpt-5",
                "client_ip": "203.0.113.8",
                "client_family": "claude_code",
                "user_agent": "Claude-Code/1.0",
                "billing_snapshot": {"status": "complete"},
                "stage_timings_ms": {
                    "stream_candidate_slot": 0,
                    "stream_upstream_headers": 180,
                    "stream_first_data": 8210
                },
                "db_timings_ms": {
                    "query_count": 1,
                    "query_total": 42,
                    "query_max": 42,
                    "operations": {
                        "auth_api_key_snapshot": {"count": 1, "sum": 42, "max": 42}
                    }
                }
            })
            .as_object()
            .expect("object"),
        ),
    )
    .expect("metadata should remain");

    assert_eq!(
        metadata,
        json!({
            "client_requested_stream": false,
            "upstream_is_stream": true,
            "api_key_is_standalone": true,
            "end_to_end_time_ms": 10626,
            "end_to_end_first_byte_time_ms": 10120,
            "transport_error": true,
            "transport_error_type": "connect_timeout",
            "model_id": "model-1",
            "global_model_id": "global-model-1",
            "global_model_name": "gpt-5",
            "client_ip": "203.0.113.8",
            "client_family": "claude_code",
            "billing_snapshot": {"status": "complete"},
            "billing_snapshot_status": "complete"
        })
    );
}

#[test]
fn merges_and_filters_request_metadata() {
    let metadata = merge_usage_request_metadata(
        Some(json!({
            "request_id": "req-1"
        })),
        Some(json!({
            "candidate_index": 0,
            "provider_name": "OpenAI"
        })),
    );

    assert_eq!(metadata, None);
}

#[test]
fn client_request_body_metadata_preserves_requested_reasoning_mapping_source() {
    let updated = attach_client_request_body_metadata(
        Some(json!({
            "trace_id": "trace-1",
            "requested_reasoning_effort": "low"
        })),
        Some(&json!({
            "reasoning": { "effort": "XHigh" }
        })),
    )
    .expect("metadata should remain");

    assert_eq!(updated["requested_reasoning_effort"], "xhigh");

    let cleared =
        attach_client_request_body_metadata(Some(updated), Some(&json!({ "model": "gpt-5" })))
            .expect("trace metadata should remain");
    assert!(cleared.get("requested_reasoning_effort").is_none());
}

#[test]
fn gemini_thinking_config_is_derived_into_client_and_provider_reasoning_metadata() {
    let client_body = json!({
        "generationConfig": {
            "thinkingConfig": { "includeThoughts": true, "thinkingLevel": "HIGH" }
        }
    });
    let provider_body = json!({
        "generation_config": {
            "thinking_config": { "thinking_budget": 8192 }
        }
    });

    let metadata = attach_client_request_body_metadata(
        Some(json!({ "trace_id": "trace-1" })),
        Some(&client_body),
    )
    .expect("metadata should remain");
    assert_eq!(metadata["requested_reasoning_effort"], "high");

    let metadata = attach_provider_request_body_metadata(
        Some(metadata),
        Some("gemini:generate_content"),
        Some("gemini-3.8-flash"),
        Some("gemini-3.8-flash"),
        Some(&provider_body),
    )
    .expect("metadata should remain");

    assert_eq!(metadata["requested_reasoning_effort"], "high");
    assert_eq!(metadata["provider_reasoning_effort"], "xhigh");
}

#[test]
fn provider_request_body_metadata_uses_final_provider_body_as_source_of_truth() {
    let metadata = Some(json!({
        "trace_id": "trace-1",
        "provider_reasoning_effort": "high",
        "provider_service_tier": "priority"
    }));

    let updated = attach_provider_request_body_metadata(
        metadata.clone(),
        Some("openai:responses"),
        Some("gpt-5.6-sol"),
        Some("gpt-5.6-sol"),
        Some(&json!({
            "model": "gpt-5.6-sol",
            "reasoning": { "effort": "low" },
            "service_tier": "standard"
        })),
    )
    .expect("metadata should remain");

    assert_eq!(
        updated,
        json!({
            "trace_id": "trace-1",
            "provider_reasoning_effort": "low",
            "provider_service_tier": "standard",
            "provider_cache_ttl_minutes": 30
        })
    );

    let cleared = attach_provider_request_body_metadata(
        metadata,
        Some("openai:responses"),
        Some("gpt-5"),
        Some("gpt-5"),
        Some(&json!({
            "model": "gpt-5"
        })),
    )
    .expect("metadata should retain unrelated fields");

    assert_eq!(
        cleared,
        json!({
            "trace_id": "trace-1"
        })
    );
}

#[test]
fn provider_response_metadata_preserves_terminal_actual_service_tier() {
    let metadata = attach_provider_response_body_metadata(
        Some(json!({"provider_service_tier": "priority"})),
        Some(&json!({
            "chunks": [
                {"service_tier": "priority"},
                {"service_tier": "Default", "usage": {"total_tokens": 12}}
            ]
        })),
    )
    .expect("requested and actual provider tiers should be preserved");

    assert_eq!(
        metadata,
        json!({
            "provider_service_tier": "priority",
            "provider_actual_service_tier": "default"
        })
    );
}

#[test]
fn response_model_metadata_is_independent_from_mapping_and_clears_stale_values() {
    let metadata = attach_provider_response_model_metadata(
        Some(json!({"provider_response_model": "old-model", "trace_id": "trace-1"})),
        Some(&json!({"model": "gpt-5"})),
        Some(UsageBodyCaptureState::Inline),
        Some("openai:chat"),
        Some(&json!({"model": "gpt-5.1"})),
        Some(UsageBodyCaptureState::Inline),
        Some("openai:chat"),
    )
    .expect("response model should be attached");
    assert_eq!(metadata["provider_response_model"], "gpt-5.1");
    assert_eq!(metadata["trace_id"], "trace-1");

    let metadata = refresh_provider_response_model_metadata(
        Some(json!({"provider_response_model": "gpt-5.1"})),
        Some(&json!({"model": "gpt-5"})),
        Some(UsageBodyCaptureState::Inline),
        Some("openai:chat"),
        Some(&json!({"model": "gpt-5"})),
        Some(UsageBodyCaptureState::Inline),
        Some("openai:chat"),
    );
    assert!(metadata.is_none());

    let metadata = refresh_provider_response_model_metadata(
        Some(json!({"provider_response_model": "gpt-5.1"})),
        None,
        Some(UsageBodyCaptureState::Disabled),
        Some("openai:chat"),
        Some(&json!({"model": "gpt-5.2"})),
        Some(UsageBodyCaptureState::Inline),
        Some("openai:chat"),
    );
    assert!(metadata.is_none());
}

#[test]
fn terminal_response_refresh_replaces_stale_actual_tier() {
    let metadata = refresh_provider_response_body_metadata(
        Some(json!({"provider_actual_service_tier": "priority"})),
        Some(&json!({"service_tier": "Default"})),
    )
    .expect("actual tier should remain");
    assert_eq!(metadata["provider_actual_service_tier"], "default");

    let metadata = refresh_provider_response_body_metadata(
        Some(json!({
            "trace_id": "trace-1",
            "provider_actual_service_tier": "priority"
        })),
        Some(&json!({"id": "response-without-tier"})),
    )
    .expect("un-tiered complete response should remain auditable");
    assert_eq!(metadata, json!({"trace_id": "trace-1"}));
}

#[test]
fn terminal_response_refresh_preserves_summary_over_capture_placeholder() {
    let metadata = refresh_provider_response_body_metadata(
        Some(json!({"provider_actual_service_tier": "priority"})),
        Some(&json!({
            "truncated": true,
            "reason": "body_capture_limit_exceeded"
        })),
    )
    .expect("summary should survive placeholder capture");
    assert_eq!(metadata["provider_actual_service_tier"], "priority");
}

#[test]
fn terminal_summary_tier_uses_the_same_normalized_metadata_field() {
    let metadata = attach_provider_actual_service_tier_metadata(
        Some(json!({"trace_id": "trace-1"})),
        Some(" Flex "),
    )
    .expect("terminal summary tier should be retained");

    assert_eq!(
        metadata,
        json!({
            "trace_id": "trace-1",
            "provider_actual_service_tier": "flex"
        })
    );
}

#[test]
fn terminal_summary_tier_precedes_truncated_response_capture() {
    let metadata = attach_provider_response_body_metadata(
        Some(json!({"provider_actual_service_tier": "default"})),
        Some(&json!({"chunks": [{"service_tier": "priority"}]})),
    )
    .expect("terminal summary tier should remain");

    assert_eq!(
        metadata.get("provider_actual_service_tier"),
        Some(&Value::String("default".to_string()))
    );
}

#[test]
fn owned_merge_matches_filtered_merge_for_trusted_objects() {
    let base = Some(json!({
        "trace_id": "trace-1",
        "provider_request_body_base64_bytes": 128
    }));
    let override_value = Some(json!({
        "billing_snapshot_status": "complete",
        "trace_id": "trace-2",
        "provider_actual_service_tier": "default"
    }));

    assert_eq!(
        merge_usage_request_metadata_owned(base.clone(), override_value.clone()),
        merge_usage_request_metadata(base, override_value)
    );
}

#[test]
fn borrowed_sanitize_matches_owned_sanitize() {
    let value = json!({
        "trace_id": "trace-1",
        "billing_snapshot": {"status": "complete"},
        "provider_name": "OpenAI"
    });

    assert_eq!(
        sanitize_usage_request_metadata_ref(Some(&value)),
        sanitize_usage_request_metadata(Some(value))
    );
}
