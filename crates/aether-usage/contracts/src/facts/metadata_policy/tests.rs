use serde_json::json;

use super::{
    billing_multiplier_snapshot, preserve_usage_routing_group_snapshot,
    sanitize_usage_request_metadata, sanitize_usage_request_metadata_ref,
};

#[test]
fn wallet_fallback_survives_sparse_video_completion_and_removes_plan_reservation() {
    let token = "550e8400-e29b-41d4-a716-446655440000";
    let previous = json!({"plan_wallet_fallback": true, "plan_usage_reservation_token": token});
    let preserved = preserve_usage_routing_group_snapshot(None, Some(&previous)).unwrap();
    assert_eq!(preserved["plan_wallet_fallback"], true);
    assert!(preserved.get("plan_usage_reservation_token").is_none());
    let incoming = json!({"plan_wallet_fallback": true});
    let previous = json!({"plan_wallet_fallback": false, "plan_usage_reservation_token": token});
    let preserved = preserve_usage_routing_group_snapshot(Some(incoming), Some(&previous)).unwrap();
    assert_eq!(preserved["plan_wallet_fallback"], true);
    assert!(preserved.get("plan_usage_reservation_token").is_none());
    assert!(
        sanitize_usage_request_metadata(Some(json!({"plan_wallet_fallback": "true"}))).is_none()
    );
}

#[test]
fn billing_multiplier_snapshot_projection_preserves_invalid_marker_and_immutable_factors() {
    for snapshot in [
        serde_json::Value::Null,
        json!({"version": 1, "factors": {"routing_group": 2.0}, "multiplier": 1.0}),
        json!({"version": 99, "factors": {}, "multiplier": 1.0}),
    ] {
        let projected = sanitize_usage_request_metadata(Some(json!({
            "billing_multiplier_snapshot": snapshot,
            "routing_group_billing_multiplier": 0.5,
        })))
        .unwrap();
        assert_eq!(
            projected.get("billing_multiplier_snapshot"),
            Some(&serde_json::Value::Null)
        );
        assert!(billing_multiplier_snapshot(Some(&projected)).is_err());
        let preserved = preserve_usage_routing_group_snapshot(
            Some(json!({"billing_multiplier_snapshot": {"version": 1, "factors": {}, "multiplier": 1.0}})),
            Some(&projected),
        ).unwrap();
        assert!(billing_multiplier_snapshot(Some(&preserved)).is_err());
    }
    let legacy =
        json!({"routing_group_billing_multiplier": 0.25, "routing_group_name": "历史分组"});
    let preserved = preserve_usage_routing_group_snapshot(
        Some(json!({"billing_multiplier_snapshot": {"version": 1, "factors": {"routing_group": 99.0}, "multiplier": 99.0}})),
        Some(&legacy),
    ).unwrap();
    assert_eq!(
        billing_multiplier_snapshot(Some(&preserved))
            .unwrap()
            .unwrap()
            .multiplier(),
        0.25
    );
    assert_eq!(preserved["routing_group_name"], "历史分组");
}

#[test]
fn billing_multiplier_snapshot_projection_rejects_malformed_legacy_factors() {
    for factor in [serde_json::Value::Null, json!(-1), json!("2"), json!({})] {
        let projected = sanitize_usage_request_metadata(Some(json!({
            "routing_group_billing_multiplier": factor,
        })))
        .expect("invalid financial input must retain a tombstone");
        assert_eq!(
            projected["billing_multiplier_snapshot"],
            serde_json::Value::Null
        );
        assert!(billing_multiplier_snapshot(Some(&projected)).is_err());
        assert_eq!(
            sanitize_usage_request_metadata(Some(projected.clone())),
            Some(projected)
        );
    }
    let generic = sanitize_usage_request_metadata(Some(json!({
        "routing_group_billing_multiplier": -1,
        "billing_multiplier_snapshot": {"version": 1, "factors": {"routing_group": 2}, "multiplier": 2},
    })))
    .unwrap();
    assert_eq!(
        billing_multiplier_snapshot(Some(&generic))
            .unwrap()
            .unwrap()
            .multiplier(),
        2.0
    );
}

#[test]
fn billing_multiplier_snapshot_preserves_the_original_reservation_owner() {
    let token_a = "550e8400-e29b-41d4-a716-446655440001";
    let token_b = "550e8400-e29b-41d4-a716-446655440002";
    let incoming = json!({
        "plan_usage_reservation_token": token_b,
        "billing_multiplier_snapshot": {"version": 1, "factors": {"routing_group": 3}, "multiplier": 3},
    });
    let previous = json!({
        "plan_usage_reservation_token": token_a,
        "billing_multiplier_snapshot": {"version": 1, "factors": {"routing_group": 0.5}, "multiplier": 0.5},
    });
    let preserved =
        preserve_usage_routing_group_snapshot(Some(incoming.clone()), Some(&previous)).unwrap();
    assert_eq!(preserved["plan_usage_reservation_token"], token_a);
    assert_eq!(
        billing_multiplier_snapshot(Some(&preserved))
            .unwrap()
            .unwrap()
            .multiplier(),
        0.5
    );

    for empty in [json!({}), json!({"plan_usage_reservation_token": " "})] {
        let preserved =
            preserve_usage_routing_group_snapshot(Some(incoming.clone()), Some(&empty)).unwrap();
        assert_eq!(preserved["plan_usage_reservation_token"], token_b);
    }
}

#[test]
fn account_attribution_preserves_key_flag_without_custom_identity_or_purpose() {
    let metadata = sanitize_usage_request_metadata(Some(json!({
        "analytics_attribution": {
            "is_standalone": false,
            "record_kind": "request",
            "actor_user_id": "another-member",
            "credential_kind": "personal",
            "source": "trusted_identity"
        }
    })))
    .unwrap();
    assert_eq!(
        metadata["analytics_attribution"],
        json!({
            "is_standalone": false,
            "record_kind": "request"
        })
    );
}

#[test]
fn persistence_projection_drops_credentials_and_free_diagnostics() {
    let metadata = sanitize_usage_request_metadata(Some(json!({
        "trace_id": "trace-1",
        "client_ip": "203.0.113.8",
        "user_agent": "Bearer browser-secret",
        "client_session_affinity": {
            "client_family": "codex",
            "session_key": "tenant/session-secret"
        },
        "proxy": {"url": "https://user:pass@proxy.example"},
        "tls_fingerprint": {"ja3": "fingerprint"},
        "stage_timings_ms": {"secret_operation": 12},
        "db_timings_ms": {"query": "SELECT credential"},
        "scheduling_audit": {"key_id": "secret-key"},
        "billing_rule_snapshot": {"expression": "tenant_secret * input_tokens"},
        "routing_candidate_skip_reason": "Authorization: Bearer secret",
        "routing_failure_diagnostic": {
            "kind": "request_body_build",
            "path": "$.reasoning.summary",
            "message": "Bearer secret",
            "source": "https://user:pass@example.com",
            "client_api_format": "secret",
            "provider_api_format": "secret"
        },
        "unknown": {"authorization": "Bearer secret"}
    })))
    .expect("safe metadata should remain");

    assert_eq!(metadata["trace_id"], "trace-1");
    assert_eq!(metadata["client_ip"], "203.0.113.8");
    assert_eq!(metadata["client_family"], "codex");
    assert_eq!(
        metadata["routing_candidate_skip_reason"],
        "unclassified_skip"
    );
    assert_eq!(
        metadata["routing_failure_diagnostic"],
        json!({"kind": "request_body_build", "path": "$.reasoning.summary"})
    );
    for key in [
        "user_agent",
        "client_session_affinity",
        "proxy",
        "tls_fingerprint",
        "stage_timings_ms",
        "db_timings_ms",
        "scheduling_audit",
        "billing_rule_snapshot",
        "unknown",
    ] {
        assert!(metadata.get(key).is_none(), "{key} must not be persisted");
    }
}

#[test]
fn persistence_projection_keeps_bounded_response_model_only_as_a_string() {
    let metadata = sanitize_usage_request_metadata(Some(json!({
        "provider_response_model": "  GPT-5.1  "
    })))
    .expect("response model should remain");
    assert_eq!(metadata["provider_response_model"], "GPT-5.1");
    assert!(sanitize_usage_request_metadata(Some(json!({
        "provider_response_model": 42
    })))
    .is_none());
    assert!(sanitize_usage_request_metadata(Some(json!({
        "provider_response_model": "x".repeat(257)
    })))
    .is_none());
}

#[test]
fn persistence_projection_keeps_only_bounded_settlement_facts() {
    let metadata = sanitize_usage_request_metadata(Some(json!({
        "plan_usage_reservation_token": "550e8400-e29b-41d4-a716-446655440000",
        "billing_snapshot": {
            "schema_version": "2.0",
            "rule_id": "__default__",
            "rule_name": "tenant secret pricing",
            "scope": "secret scope",
            "expression": "secret_variable * input_tokens",
            "resolved_dimensions": {
                "input_tokens": 100,
                "image_quality": "high",
                "tenant_id": "tenant-secret"
            },
            "resolved_variables": {
                "input_price_per_1m": 3.0,
                "api_key": "secret"
            },
            "cost_breakdown": {
                "input_cost": 0.0003,
                "tenant_secret_cost": 99
            },
            "total_cost": 0.0003,
            "status": "complete",
            "tier_info": {"catalog": "secret"}
        },
        "settlement_snapshot": {
            "schema_version": "3.0",
            "pricing_snapshot": {
                "provider_api_key_id": "key-secret",
                "tiered_pricing": {"tenant": "secret"},
                "billing_processing_tier": "priority",
                "pricing_source": "provider_override",
                "price_per_request": 0.02,
                "rate_multiplier": 1.25,
                "is_free_tier": false
            },
            "billing_plan_snapshot": {
                "rule_id": "rule-1",
                "rule_version": "7",
                "rule_name": "secret rule",
                "expression": "secret"
            },
            "resolved_dimensions": {"input_tokens": 100, "secret": "value"},
            "resolved_variables": {"input_price_per_1m": 3.0, "secret": 4},
            "cost_breakdown": {"input_cost": 0.0003, "secret_cost": 4},
            "total_cost": 0.0003,
            "actual_total_cost": 0.000375,
            "status": "complete",
            "calculated_at": "secret timestamp"
        },
        "billing_dimensions": {
            "input_tokens": 100,
            "image_size": "1024x1024",
            "secret_dimension": "secret"
        }
    })))
    .expect("settlement facts should remain");

    assert_eq!(
        metadata["plan_usage_reservation_token"],
        "550e8400-e29b-41d4-a716-446655440000"
    );
    assert_eq!(metadata["billing_snapshot_schema_version"], "2.0");
    assert_eq!(metadata["billing_snapshot_status"], "complete");
    assert_eq!(metadata["settlement_snapshot_schema_version"], "3.0");
    assert_eq!(
        metadata.pointer("/billing_snapshot/resolved_variables/input_price_per_1m"),
        Some(&json!(3.0))
    );
    assert_eq!(
        metadata.pointer("/settlement_snapshot/billing_plan_snapshot/rule_version"),
        Some(&json!("7"))
    );
    assert_eq!(
        metadata.pointer("/settlement_snapshot/pricing_snapshot/pricing_source"),
        Some(&json!("provider_override"))
    );
    assert!(metadata.pointer("/billing_snapshot/expression").is_none());
    assert!(metadata
        .pointer("/settlement_snapshot/pricing_snapshot/provider_api_key_id")
        .is_none());
    assert!(metadata
        .pointer("/settlement_snapshot/pricing_snapshot/tiered_pricing")
        .is_none());
    assert!(metadata
        .pointer("/billing_dimensions/secret_dimension")
        .is_none());
}

#[test]
fn persistence_projection_rejects_malformed_identifiers_and_paths() {
    assert!(sanitize_usage_request_metadata(Some(json!({
        "client_ip": "127.0.0.1, 10.0.0.1",
        "trace_id": "Bearer secret",
        "plan_usage_reservation_token": "server-token",
        "request_path": "/install/sensitive-code",
        "request_query_string": "key=secret&alt=sse",
        "routing_failure_diagnostic": {
            "kind": "request_body_build",
            "path": "$['api_key=secret']"
        }
    })))
    .is_some_and(|metadata| {
        metadata.get("client_ip").is_none()
            && metadata.get("trace_id").is_none()
            && metadata.get("plan_usage_reservation_token").is_none()
            && metadata["request_path"] == "/install/[redacted]"
            && metadata["request_query_string"] == "alt=sse"
            && metadata
                .pointer("/routing_failure_diagnostic/path")
                .is_none()
    }));
}

#[test]
fn persistence_projection_keeps_only_known_body_size_basis() {
    let metadata = sanitize_usage_request_metadata(Some(json!({
        "body_size": {
            "basis": " serialized gateway request bodies after normalization ",
            "client_request_body": "1 KB",
            "provider_request_body": "4 KB",
            "untrusted": "drop-me"
        }
    })))
    .expect("body size metadata should remain");

    assert_eq!(
        metadata,
        json!({
            "body_size": {
                "basis": "serialized gateway request bodies after normalization",
                "client_request_body": "1 KB",
                "provider_request_body": "4 KB"
            }
        })
    );
    assert!(sanitize_usage_request_metadata(Some(json!({
        "body_size": {"basis": "untrusted basis"}
    })))
    .is_none());
}

#[test]
fn borrowed_and_owned_projection_match() {
    let value = json!({
        "trace_id": "trace-1",
        "client_ip": "2001:db8::1",
        "billing_dimensions": {"input_tokens": 5}
    });
    assert_eq!(
        sanitize_usage_request_metadata_ref(Some(&value)),
        sanitize_usage_request_metadata(Some(value))
    );
}

#[test]
fn user_agent_is_reduced_to_a_controlled_client_family() {
    let metadata = sanitize_usage_request_metadata(Some(json!({
        "user_agent": "codex_vscode/0.131.0-alpha.9 (Windows; x86_64; tenant=secret)"
    })))
    .expect("recognized client family should remain");
    assert_eq!(metadata, json!({"client_family": "codex_vscode"}));

    assert!(sanitize_usage_request_metadata(Some(json!({
        "user_agent": "private-client/1.0 account-secret"
    })))
    .is_none());
}

#[test]
fn persistence_projection_keeps_bounded_websocket_session_facts() {
    let metadata = sanitize_usage_request_metadata(Some(json!({
        "websocket_mode": true,
        "websocket_transport": "CODEX_LIVE_DIRECT",
        "usage_available": false,
        "usage_pricing_available": false,
        "live_session": {
            "schema_version": "1",
            "transport": "websocket",
            "mode": "direct",
            "state": "cancelled",
            "termination": "client_close_frame",
            "elapsed_ms": 1200,
            "client_frames": 4,
            "client_bytes": 128,
            "upstream_frames": 3,
            "upstream_bytes": 96,
            "first_upstream_frame_ms": 42,
            "usage_state": "unavailable",
            "authorization": "Bearer secret",
            "nested": {"secret": "drop-me"}
        },
        "realtime_session": {
            "schema_version": "1",
            "transport": "websocket",
            "state": "failed",
            "termination": "Bearer secret",
            "elapsed_ms": 900,
            "client_frames": 2,
            "client_bytes": 64,
            "upstream_frames": 1,
            "upstream_bytes": 32,
            "usage_state": "authoritative",
            "pricing_state": "unsupported_audio_breakdown",
            "usage_scope": "response_done",
            "input_transcription_usage_included": false,
            "usage_response_count": 1,
            "cached_input_tokens": 5,
            "input_audio_tokens": 6,
            "output_audio_tokens": 7,
            "authorization": "Bearer secret",
            "nested": {"secret": "drop-me"}
        }
    })))
    .expect("bounded session metadata should remain");

    assert_eq!(metadata["websocket_mode"], true);
    assert_eq!(metadata["websocket_transport"], "codex_live_direct");
    assert_eq!(metadata["usage_available"], false);
    assert_eq!(metadata["usage_pricing_available"], false);
    assert_eq!(
        metadata["live_session"],
        json!({
            "schema_version": "1",
            "transport": "websocket",
            "mode": "direct",
            "state": "cancelled",
            "termination": "client_close_frame",
            "elapsed_ms": 1200,
            "client_frames": 4,
            "client_bytes": 128,
            "upstream_frames": 3,
            "upstream_bytes": 96,
            "first_upstream_frame_ms": 42,
            "usage_state": "unavailable"
        })
    );
    assert_eq!(
        metadata["realtime_session"],
        json!({
            "schema_version": "1",
            "transport": "websocket",
            "state": "failed",
            "termination": "other",
            "elapsed_ms": 900,
            "client_frames": 2,
            "client_bytes": 64,
            "upstream_frames": 1,
            "upstream_bytes": 32,
            "usage_state": "authoritative",
            "pricing_state": "unsupported_audio_breakdown",
            "usage_scope": "response_done",
            "input_transcription_usage_included": false,
            "usage_response_count": 1,
            "cached_input_tokens": 5,
            "input_audio_tokens": 6,
            "output_audio_tokens": 7
        })
    );
    assert!(metadata.pointer("/live_session/authorization").is_none());
    assert!(metadata.pointer("/live_session/nested").is_none());
    assert!(metadata
        .pointer("/realtime_session/authorization")
        .is_none());
    assert!(metadata.pointer("/realtime_session/nested").is_none());
}

#[test]
fn usage_metadata_keeps_chat_pii_redaction_bool_only() {
    let metadata = sanitize_usage_request_metadata(Some(json!({
        "chat_pii_redaction": true,
        "trace_id": "trace-pii",
    })))
    .expect("pii redaction marker should remain");
    assert_eq!(metadata["chat_pii_redaction"], true);
    assert_eq!(metadata["trace_id"], "trace-pii");

    // 只接受布尔值：字符串/数字形态不能把“是否脱敏”变成含糊事实。
    for invalid in [json!("true"), json!(1)] {
        let projected = sanitize_usage_request_metadata(Some(json!({
            "chat_pii_redaction": invalid,
            "trace_id": "trace-pii",
        })))
        .expect("trace_id alone should keep the object");
        assert!(projected.get("chat_pii_redaction").is_none());
    }
}
