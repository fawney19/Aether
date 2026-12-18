use serde_json::json;

use super::{
    CodexResponsesWebSocketAdapter, ResponsesWebSocketProtocolAdapter,
    ResponsesWebSocketRebindSafety, ResponsesWebSocketRelayDirective,
};

#[test]
fn codex_adapter_has_a_distinct_frontdoor_self_loop_error() {
    let adapter = CodexResponsesWebSocketAdapter;

    assert_eq!(
        adapter.upstream_errors().frontdoor_self_loop,
        "codex_websocket_frontdoor_self_loop"
    );
}

#[test]
fn codex_rate_limit_chunk_is_kept_for_the_terminal_report() {
    let adapter = CodexResponsesWebSocketAdapter;
    assert!(adapter.observes_upstream_events());
    let mut context = Some(json!({"key_id": "codex-key"}));
    adapter.decorate_turn_report_context(
        &mut context,
        &json!({
            "chunks": [{
                "type": "codex.rate_limits",
                "plan_type": "free",
                "rate_limits": {
                    "allowed": true,
                    "limit_reached": false,
                    "primary": {
                        "used_percent": 91,
                        "window_minutes": 43200,
                        "reset_after_seconds": 2590791
                    }
                }
            }]
        }),
    );

    assert_eq!(
        context.as_ref().and_then(
            |context| context.pointer("/codex_websocket_rate_limits/primary_used_percent")
        ),
        Some(&json!(91.0))
    );
}

#[test]
fn usage_limit_error_is_kept_for_the_terminal_report() {
    let adapter = CodexResponsesWebSocketAdapter;
    let mut context = Some(json!({"key_id": "codex-key"}));
    adapter.decorate_turn_report_context(
        &mut context,
        &json!({
            "type": "error",
            "error": {
                "type": "usage_limit_reached",
                "plan_type": "free",
                "resets_at": 1_787_274_385u64,
            },
            "status_code": 429,
            "headers": {
                "X-Codex-Primary-Used-Percent": "100",
                "X-Codex-Primary-Reset-At": "1787274385",
            },
        }),
    );

    assert_eq!(
        context
            .as_ref()
            .and_then(|context| context.pointer("/codex_websocket_rate_limits/allowed")),
        Some(&json!(false))
    );
    assert_eq!(
        context.as_ref().and_then(|context| {
            context.pointer("/codex_websocket_rate_limits/primary_used_percent")
        }),
        Some(&json!(100.0))
    );
}

#[test]
fn model_scoped_usage_limit_error_drains_without_account_exhaustion() {
    let adapter = CodexResponsesWebSocketAdapter;
    let event = json!({
        "type": "error",
        "error": {
            "type": "usage_limit_reached",
            "plan_type": "pro",
        },
        "status_code": 429,
        "headers": {
            "X-Codex-Plan-Type": "pro",
            "X-Codex-Active-Limit": "codex_bengalfox",
            "X-Codex-Primary-Used-Percent": "100",
            "X-Codex-Primary-Window-Minutes": "300",
            "X-Codex-Primary-Reset-At": "4000000000",
            "X-Codex-Bengalfox-Limit-Name": "GPT-5.3-Codex-Spark",
            "X-Codex-Bengalfox-Primary-Used-Percent": "100",
            "X-Codex-Bengalfox-Primary-Window-Minutes": "300",
            "X-Codex-Bengalfox-Primary-Reset-At": "4000000000",
        },
    });

    let observation = adapter
        .observe_upstream_event(&event)
        .expect("model-scoped quota error should be observed");
    let drain = observation
        .drain
        .expect("model-scoped quota error should retry the current turn");
    let quota = observation
        .quota_metadata
        .expect("model-scoped quota metadata should be retained");

    assert_eq!(drain.error_code, "codex_active_limit_exhausted");
    assert!(drain.retry_current_turn);
    assert_eq!(
        drain.retry_exclusion_until_unix_secs,
        Some(4_000_000_000u64)
    );
    assert_eq!(quota["spark_primary_used_percent"], json!(100.0));
    assert!(quota.get("allowed").is_none());
    assert!(quota.get("limit_reached").is_none());
    assert!(!aether_admin::provider::quota::codex_rate_limit_metadata_exhausted(&quota));
}

#[test]
fn account_scoped_usage_limit_error_keeps_account_drain_semantics() {
    let adapter = CodexResponsesWebSocketAdapter;
    let event = json!({
        "type": "error",
        "error": {
            "type": "usage_limit_reached",
            "plan_type": "free",
            "resets_at": 4_000_000_000u64,
        },
        "status_code": 429,
        "headers": {
            "X-Codex-Plan-Type": "free",
            "X-Codex-Primary-Used-Percent": "100",
            "X-Codex-Primary-Window-Minutes": "43200",
            "X-Codex-Primary-Reset-At": "4000000000",
        },
    });

    let observation = adapter
        .observe_upstream_event(&event)
        .expect("account quota error should be observed");
    let drain = observation
        .drain
        .expect("account quota error should retry the current turn");
    let quota = observation
        .quota_metadata
        .expect("account quota metadata should be retained");

    assert_eq!(drain.error_code, "codex_account_quota_exhausted");
    assert!(drain.retry_current_turn);
    assert_eq!(
        drain.retry_exclusion_until_unix_secs,
        Some(4_000_000_000u64)
    );
    assert_eq!(quota["allowed"], json!(false));
    assert_eq!(quota["limit_reached"], json!(true));
    assert!(aether_admin::provider::quota::codex_rate_limit_metadata_exhausted(&quota));
}

#[test]
fn only_known_codex_pre_response_signals_are_safe_to_rebind() {
    let adapter = CodexResponsesWebSocketAdapter;

    assert_eq!(
        adapter.rebind_safety_for_upstream_event(&json!({
            "type": "codex.rate_limits",
            "rate_limits": {"allowed": true}
        })),
        ResponsesWebSocketRebindSafety::Safe
    );
    assert_eq!(
        adapter.rebind_safety_for_upstream_event(&json!({
            "type": "codex.response.metadata"
        })),
        ResponsesWebSocketRebindSafety::Safe
    );
    assert_eq!(
        adapter.rebind_safety_for_upstream_event(&json!({
            "chunks": [
                {"type": "codex.rate_limits", "rate_limits": {"allowed": true}},
                {"type": "codex.response.metadata"}
            ]
        })),
        ResponsesWebSocketRebindSafety::Safe
    );
    assert_eq!(
        adapter.rebind_safety_for_upstream_event(&json!({
            "type": "response.created"
        })),
        ResponsesWebSocketRebindSafety::Unsafe {
            reason: "standard_response_event"
        }
    );
    assert_eq!(
        adapter.rebind_safety_for_upstream_event(&json!({
            "type": "codex.unknown"
        })),
        ResponsesWebSocketRebindSafety::Unsafe {
            reason: "unrecognized_upstream_event"
        }
    );
    assert_eq!(
        adapter.rebind_safety_for_upstream_event(&json!({
            "type": "error",
            "error": {
                "type": "usage_limit_reached",
                "plan_type": "plus",
                "resets_in_seconds": 3_600
            },
            "status_code": 429
        })),
        ResponsesWebSocketRebindSafety::Safe
    );
    assert_eq!(
        adapter.rebind_safety_for_upstream_event(&json!({
            "type": "error",
            "error": {"type": "usage_limit_reached"}
        })),
        ResponsesWebSocketRebindSafety::Unsafe {
            reason: "unrecognized_upstream_event"
        }
    );
    assert_eq!(
        adapter.rebind_safety_for_upstream_event(&json!({
            "type": "response.future_capability.delta",
            "chunks": [{"type": "codex.rate_limits"}]
        })),
        ResponsesWebSocketRebindSafety::Unsafe {
            reason: "standard_response_event"
        }
    );
}

#[test]
fn codex_suppresses_only_explicit_private_events_and_envelopes() {
    let adapter = CodexResponsesWebSocketAdapter;

    for event in [
        json!({"type": "codex.rate_limits", "rate_limits": {"allowed": true}}),
        json!({"type": "codex.response.metadata", "account_hint": "private"}),
        json!({"chunks": [
            {"type": "codex.rate_limits"},
            {"type": "codex.response.metadata"}
        ]}),
    ] {
        assert_eq!(
            adapter.relay_directive_for_upstream_event(&event),
            ResponsesWebSocketRelayDirective::SuppressProviderPrivate
        );
    }

    for event in [
        json!({"type": "error", "error": {"type": "usage_limit_reached"}}),
        json!({"type": "codex.future_private_maybe", "future": true}),
        json!({"chunks": [], "future_envelope_field": {"must": "survive"}}),
        json!({"type": "response.future.done", "future_capability": true}),
    ] {
        assert_eq!(
            adapter.relay_directive_for_upstream_event(&event),
            ResponsesWebSocketRelayDirective::ForwardOriginal
        );
    }
}

#[test]
fn codex_metadata_relays_cli_catalog_and_turn_state_without_account_fields() {
    let event = json!({
        "type": "codex.response.metadata",
        "headers": {
            "X-Models-Etag": "catalog-v2",
            "x-codex-turn-state": "synthetic-turn-state",
            "openai-model": "gpt-6.1-sol",
            "x-codex-safety-buffering-enabled": "true",
            "x-codex-safety-buffering-faster-model": "gpt-6-luna",
            "chatgpt-account-id": "synthetic-private-account",
            "set-cookie": "synthetic-private-cookie",
            "authorization": "synthetic-private-token"
        },
        "account_hint": "private",
        "metadata": {"user_id": "private"}
    });
    let ResponsesWebSocketRelayDirective::ForwardEvents(events) =
        CodexResponsesWebSocketAdapter.relay_directive_for_upstream_event(&event)
    else {
        panic!("CLI metadata must reach the client");
    };
    assert_eq!(events.len(), 1);
    assert_eq!(
        *events[0],
        json!({
            "type": "codex.response.metadata",
            "headers": {"x-models-etag": "catalog-v2", "x-codex-turn-state": "synthetic-turn-state", "openai-model": "gpt-6.1-sol", "x-codex-safety-buffering-enabled": "true", "x-codex-safety-buffering-faster-model": "gpt-6-luna"}
        })
    );
}

#[test]
fn codex_batch_retains_safe_metadata_in_public_event_order() {
    let event = json!({"chunks": [
        {"type": "codex.response.metadata", "headers": {"x-models-etag": "catalog-v3"}},
        {"type": "codex.rate_limits", "plan_type": "private-plan"},
        {"type": "response.created", "response": {"id": "resp_synthetic"}, "future": 42}
    ]});
    let ResponsesWebSocketRelayDirective::ForwardEvents(events) =
        CodexResponsesWebSocketAdapter.relay_directive_for_upstream_event(&event)
    else {
        panic!("batch must retain public events");
    };
    assert_eq!(events.len(), 2);
    assert_eq!(events[0]["headers"]["x-models-etag"], "catalog-v3");
    assert_eq!(events[1]["future"], 42);
}

#[test]
fn mixed_codex_batch_forwards_whole_non_private_events_in_order() {
    let adapter = CodexResponsesWebSocketAdapter;
    let event = json!({
        "chunks": [
            {
                "type": "response.created",
                "response": {"id": "resp_future"},
                "future_created_field": {"opaque": true}
            },
            {"type": "codex.rate_limits", "account_hint": "private"},
            {
                "type": "response.future_capability.delta",
                "future_capability": {"nested": [1, 2, 3]},
                "sequence_number": 2
            },
            {"provider_future_event": {"unknown": "must be forwarded"}},
            {
                "type": "error",
                "error": {"type": "future_error", "future_detail": 7}
            }
        ]
    });

    let ResponsesWebSocketRelayDirective::ForwardEvents(events) =
        adapter.relay_directive_for_upstream_event(&event)
    else {
        panic!("a mixed private envelope must retain all non-private events");
    };
    assert_eq!(events.len(), 4);
    assert_eq!(events[0]["future_created_field"], json!({"opaque": true}));
    assert_eq!(events[1]["future_capability"], json!({"nested": [1, 2, 3]}));
    assert_eq!(
        events[2]["provider_future_event"],
        json!({"unknown": "must be forwarded"})
    );
    assert_eq!(events[3]["error"]["future_detail"], json!(7));
}
