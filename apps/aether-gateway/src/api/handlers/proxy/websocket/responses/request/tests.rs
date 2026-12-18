use std::net::SocketAddr;

use axum::http::{HeaderMap, Uri};
use serde_json::{json, Value};

use super::{
    build_planning_parts, normalize_followup_response_create,
    planned_request_uses_codex_responses_lite, planned_response_create_event,
    prepare_responses_lite_continuation, response_create_has_previous_response_id,
    validate_response_create_previous_response_id, validate_response_create_stream_id_support,
    validated_named_stream_id, ResponsesLiteStaticConfig,
    MAX_RESPONSES_WEBSOCKET_RESPONSE_ID_BYTES,
};
use crate::api::control::GatewayControlDecision;
use crate::api::handlers::proxy::websocket::ingress::WebSocketRequestContext;
use crate::execution::serving::ResponsesWebSocketBodyNormalization;
use crate::privacy::RedactionSessionSlot;

fn websocket_context() -> WebSocketRequestContext {
    WebSocketRequestContext {
        trace_id: "trace-planning-parts".to_string(),
        headers: HeaderMap::new(),
        uri: Uri::from_static("/v1/responses"),
        remote_addr: "127.0.0.1:65001"
            .parse::<SocketAddr>()
            .expect("remote address should parse"),
        client_ip: "127.0.0.1".parse().expect("client IP should parse"),
        decision: GatewayControlDecision::synthetic(
            "/v1/responses".to_string(),
            Some("ai_public".to_string()),
            Some("openai".to_string()),
            Some("responses_websocket".to_string()),
            Some("openai:responses".to_string()),
        ),
        websocket_connection_permit: None,
    }
}

#[test]
fn planning_parts_carry_a_fresh_redaction_session_slot_per_turn() {
    // 没有这个 extension，planner 会静默跳过已启用的 PII 脱敏
    // （execution/serving/planner/redaction.rs），整条 WS 链路都按原文发上游。
    let context = websocket_context();
    let first = build_planning_parts(&context);
    let second = build_planning_parts(&context);

    let first_slot = first
        .extensions
        .get::<RedactionSessionSlot>()
        .expect("planning parts must carry a redaction session slot");
    let second_slot = second
        .extensions
        .get::<RedactionSessionSlot>()
        .expect("planning parts must carry a redaction session slot");

    // 每轮必须是独立 slot：slot 内的请求缓存以 body 指针地址为键，跨轮共享会
    // 命中上一轮缓存。用缓存条目相互不可见来证明两者不是同一个 slot。
    first_slot.put_cached_request_redaction(
        "turn-1",
        crate::privacy::CachedRequestRedaction::unredacted(),
    );
    assert!(first_slot.cached_request_redaction("turn-1").is_some());
    assert!(second_slot.cached_request_redaction("turn-1").is_none());
}

fn normalized_continuation(
    event: &serde_json::Value,
    normalization: &ResponsesWebSocketBodyNormalization,
) -> serde_json::Value {
    let outbound = normalize_followup_response_create(event, "provider-model", normalization)
        .expect("continuation should normalize");
    serde_json::from_str(&outbound).expect("normalized event should be JSON")
}

#[test]
fn continuation_keeps_protocol_state_that_provider_normalization_strips() {
    // `previous_response_id` is on the Codex unsupported-field list, so
    // normalization removes it — yet it is what continues the chain. If
    // this regresses, every continuation turn silently starts a new one.
    let event = json!({
        "type": "response.create",
        "model": "public-model",
        "previous_response_id": "resp_123",
        "input": [],
        "stream": true,
        "background": true,
    });

    let normalized = normalized_continuation(
        &event,
        &ResponsesWebSocketBodyNormalization::for_tests("provider-model")
            .with_provider_type_for_tests("codex"),
    );

    assert_eq!(normalized["type"], "response.create");
    assert_eq!(normalized["previous_response_id"], "resp_123");
    assert_eq!(normalized["model"], "provider-model");
    assert!(normalized.get("stream").is_none());
    assert!(normalized.get("background").is_none());
}

#[test]
fn websocket_first_response_create_keeps_responses_lite_static_config() {
    // A socket's first event has no previous_response_id, so its tools and
    // instructions still need the normal Responses Lite projection. The
    // continuation-only pass must not accidentally suppress this prefix.
    let event = json!({
        "type": "response.create",
        "model": "gpt-5.6-sol",
        "instructions": "developer instructions",
        "tools": [{
            "type": "function",
            "name": "lookup",
            "parameters": {"type": "object"}
        }],
        "input": [{
            "role": "user",
            "content": [{"type": "input_text", "text": "hello"}]
        }]
    });

    let normalization = ResponsesWebSocketBodyNormalization::for_tests("gpt-5.6-sol")
        .with_provider_type_for_tests("codex");
    let normalized = normalized_continuation(&event, &normalization);
    let input = normalized["input"].as_array().expect("normalized input");
    assert_eq!(input[0]["type"], "additional_tools");
    assert_eq!(input[0]["tools"][0]["name"], "lookup");
    assert_eq!(input[1]["role"], "developer");
    assert_eq!(input[1]["content"][0]["text"], "developer instructions");
    assert!(normalized.get("tools").is_none());
    assert!(normalized.get("instructions").is_none());
    assert!(normalized.get("previous_response_id").is_none());
}

#[test]
fn explicit_store_and_previous_response_id_are_forwarded() {
    let event = json!({
        "type": "response.create",
        "model": "public-model",
        "store": true,
        "previous_response_id": "resp_123",
        "input": [],
    });

    let normalized = normalized_continuation(
        &event,
        &ResponsesWebSocketBodyNormalization::for_tests("provider-model")
            .with_provider_type_for_tests("codex"),
    );

    // Codex HTTP normalization normally forces `store: false` and removes
    // `previous_response_id`. WebSocket framing restores exactly what the
    // client sent so the upstream owns validation and continuation lookup.
    assert_eq!(normalized["store"], true);
    assert_eq!(normalized["previous_response_id"], "resp_123");
}

#[test]
fn endpoint_body_rules_cannot_replace_validated_websocket_lineage() {
    let event = json!({
        "type": "response.create",
        "model": "public-model",
        "store": true,
        "previous_response_id": "resp_client",
        "generate": false,
        "input": [],
    });
    let normalization = ResponsesWebSocketBodyNormalization::for_tests("provider-model")
        .with_provider_type_for_tests("codex")
        .with_body_rules_for_tests(json!([
            {"action": "set", "path": "store", "value": false},
            {
                "action": "set",
                "path": "previous_response_id",
                "value": "resp_admin"
            },
            {"action": "set", "path": "generate", "value": true}
        ]));

    let normalized = normalized_continuation(&event, &normalization);

    // WebSocket framing runs after provider-body finalization. Store and
    // generate remain administrator-owned, but the opaque lineage ID must
    // be the exact value validated against the authenticated connection.
    assert_eq!(normalized["store"], false);
    assert_eq!(normalized["previous_response_id"], "resp_client");
    assert_eq!(normalized["generate"], true);
}

#[test]
fn conditional_body_rules_own_store_and_generate_only_when_their_values_apply() {
    let normalization = ResponsesWebSocketBodyNormalization::for_tests("provider-model")
        .with_provider_type_for_tests("codex")
        .with_body_rules_for_tests(json!([
            {
                "action": "set",
                "path": "store",
                "value": false,
                "condition": {"path": "metadata.mode", "op": "eq", "value": "enforce"}
            },
            {
                "action": "set",
                "path": "generate",
                "value": true,
                "condition": {"path": "metadata.mode", "op": "eq", "value": "enforce"}
            }
        ]));

    let skipped = normalized_continuation(
        &json!({
            "type": "response.create",
            "model": "public-model",
            "store": true,
            "generate": false,
            "metadata": {"mode": "observe"},
            "input": []
        }),
        &normalization,
    );
    assert_eq!(skipped["store"], true);
    assert_eq!(skipped["generate"], false);

    let applied = normalized_continuation(
        &json!({
            "type": "response.create",
            "model": "public-model",
            "store": true,
            "generate": false,
            "metadata": {"mode": "enforce"},
            "input": []
        }),
        &normalization,
    );
    assert_eq!(applied["store"], false);
    assert_eq!(applied["generate"], true);
}

#[test]
fn endpoint_body_rules_cannot_inject_websocket_lineage() {
    let event = json!({
        "type": "response.create",
        "model": "public-model",
        "input": [],
    });
    let normalization = ResponsesWebSocketBodyNormalization::for_tests("provider-model")
        .with_provider_type_for_tests("codex")
        .with_body_rules_for_tests(json!([{
            "action": "set",
            "path": "previous_response_id",
            "value": "resp_admin"
        }]));

    let normalized = normalized_continuation(&event, &normalization);

    assert!(normalized.get("previous_response_id").is_none());
}

#[test]
fn endpoint_body_rules_cannot_inject_an_untracked_named_lane() {
    let event = json!({
        "type": "response.create",
        "model": "public-model",
        "input": [],
    });
    let normalization = ResponsesWebSocketBodyNormalization::for_tests("provider-model")
        .with_body_rules_for_tests(json!([{
            "action": "set",
            "path": "stream_id",
            "value": "admin-injected-lane"
        }]));

    let normalized = normalized_continuation(&event, &normalization);

    assert!(normalized.get("stream_id").is_none());
}

#[test]
fn explicit_null_websocket_protocol_state_is_not_rewritten() {
    let event = json!({
        "type": "response.create",
        "model": "public-model",
        "store": null,
        "previous_response_id": null,
        "generate": null,
        "input": [],
    });

    let normalized = normalized_continuation(
        &event,
        &ResponsesWebSocketBodyNormalization::for_tests("provider-model")
            .with_provider_type_for_tests("codex"),
    );

    assert!(normalized.get("store").is_some_and(Value::is_null));
    assert!(normalized
        .get("previous_response_id")
        .is_some_and(Value::is_null));
    assert!(normalized.get("generate").is_some_and(Value::is_null));
}

#[test]
fn continuation_strips_fields_the_codex_backend_rejects() {
    // The point of the fix: before it, turns 2..N reached Codex with the
    // client's raw body, so a `temperature` that turn 1 had stripped would
    // be rejected upstream. This also proves normalization really runs
    // rather than silently falling back to the unmodified event.
    let event = json!({
        "type": "response.create",
        "model": "public-model",
        "previous_response_id": "resp_123",
        "temperature": 0.7,
        "top_p": 0.9,
        "input": [],
    });

    let normalized = normalized_continuation(
        &event,
        &ResponsesWebSocketBodyNormalization::for_tests("provider-model")
            .with_provider_type_for_tests("codex"),
    );

    assert!(normalized.get("temperature").is_none());
    assert!(normalized.get("top_p").is_none());
    assert_eq!(normalized["store"], false);
    // ...and the protocol state survives the same pass.
    assert_eq!(normalized["previous_response_id"], "resp_123");
}

#[test]
fn lite_continuations_forward_only_each_turns_incremental_input() {
    let normalization = ResponsesWebSocketBodyNormalization::for_tests("gpt-5.6-sol")
        .with_provider_type_for_tests("codex");

    for turn in 1..=4 {
        let event = json!({
            "type": "response.create",
            "model": "gpt-5.6-sol",
            "previous_response_id": format!("resp_{turn}"),
            "instructions": "The same large developer instructions.",
            "tools": [{
                "type": "function",
                "name": "shell",
                "parameters": {"type": "object"}
            }],
            "input": [
                {
                    "type": "reasoning",
                    "id": format!("rs_{turn}"),
                    "content": [{
                        "type": "reasoning_text",
                        "text": format!("reasoning state {turn}")
                    }],
                    "encrypted_content": format!("opaque-{turn}")
                },
                {
                    "type": "function_call_output",
                    "call_id": format!("call_{turn}"),
                    "output": format!("result {turn}")
                }
            ]
        });

        let normalized = normalized_continuation(&event, &normalization);
        let input = normalized["input"].as_array().expect("incremental input");
        assert_eq!(input.len(), 2);
        assert_eq!(input[0]["type"], "reasoning");
        assert_eq!(input[0]["content"][0]["type"], "reasoning_text");
        assert_eq!(input[1]["type"], "function_call_output");
        assert!(normalized.get("instructions").is_none());
        assert!(normalized.get("tools").is_none());
        assert!(!input.iter().any(|item| item["type"] == "additional_tools"));
        assert!(!input.iter().any(|item| item["role"] == "developer"));
        assert_eq!(normalized["previous_response_id"], format!("resp_{turn}"));
    }
}

#[test]
fn deepseek_continuations_preserve_idless_opaque_reasoning_state() {
    let normalization = ResponsesWebSocketBodyNormalization::for_tests("deepseek-v4-flash")
        .with_provider_type_for_tests("custom")
        .with_reasoning_replay_policy_for_tests(
            crate::execution::serving::OpenAiResponsesReasoningReplayPolicy::DeepSeekOpaque,
        );
    let opaque_reasoning = json!({
        "type": "reasoning",
        "encrypted_content": "opaque-deepseek-state",
        "content": [{
            "type": "reasoning_text",
            "text": "provider-owned thinking state"
        }],
        "future_capability": {"preserve": true}
    });
    let event = json!({
        "type": "response.create",
        "model": "deepseek-v4-flash",
        "previous_response_id": "resp_deepseek_1",
        "input": [
            opaque_reasoning.clone(),
            {
                "type": "function_call_output",
                "call_id": "call_1",
                "output": "result"
            }
        ]
    });

    let normalized = normalized_continuation(&event, &normalization);
    assert_eq!(normalized["input"][0], opaque_reasoning);
    assert_eq!(normalized["input"][1]["type"], "function_call_output");
    assert_eq!(normalized["previous_response_id"], "resp_deepseek_1");

    let strict = normalized_continuation(
        &event,
        &ResponsesWebSocketBodyNormalization::for_tests("deepseek-v4-flash")
            .with_provider_type_for_tests("custom"),
    );
    let strict_input = strict["input"].as_array().expect("strict provider input");
    assert_eq!(strict_input.len(), 1);
    assert_eq!(strict_input[0]["type"], "function_call_output");
}

#[test]
fn continuation_keeps_a_warmup_generate_flag() {
    let event = json!({
        "type": "response.create",
        "model": "public-model",
        "previous_response_id": "resp_123",
        "generate": false,
        "input": [],
    });

    let normalized = normalized_continuation(
        &event,
        &ResponsesWebSocketBodyNormalization::for_tests("provider-model")
            .with_provider_type_for_tests("codex"),
    );

    assert_eq!(normalized["generate"], false);
}

#[test]
fn continuation_applies_the_model_directive_patch_the_binding_turn_received() {
    let event = json!({
        "type": "response.create",
        "model": "public-model",
        "previous_response_id": "resp_123",
        "input": [],
    });

    let normalized = normalized_continuation(
        &event,
        &ResponsesWebSocketBodyNormalization::for_tests("provider-model")
            .with_model_directive_patch_for_tests(json!({"reasoning": {"effort": "high"}})),
    );

    assert_eq!(normalized["reasoning"]["effort"], "high");
}

#[test]
fn continuation_still_forces_the_bound_provider_model() {
    let event = json!({
        "type": "response.create",
        "model": "some-other-model",
        "previous_response_id": "resp_123",
        "input": [],
    });

    let normalized = normalized_continuation(
        &event,
        &ResponsesWebSocketBodyNormalization::for_tests("provider-model"),
    );

    assert_eq!(normalized["model"], "provider-model");
}

#[test]
fn a_continuation_that_is_not_a_response_create_is_rejected() {
    let normalization = ResponsesWebSocketBodyNormalization::for_tests("provider-model");

    assert!(normalize_followup_response_create(
        &json!({"type": "response.cancel"}),
        "provider-model",
        &normalization,
    )
    .is_err());
    assert!(normalize_followup_response_create(
        &json!("not an object"),
        "provider-model",
        &normalization,
    )
    .is_err());
}

#[test]
fn previous_response_id_requires_a_non_empty_string() {
    assert!(response_create_has_previous_response_id(
        &json!({"previous_response_id": "resp_123"})
    ));
    assert!(!response_create_has_previous_response_id(
        &json!({"previous_response_id": "  "})
    ));
    assert!(!response_create_has_previous_response_id(
        &json!({"previous_response_id": 42})
    ));
    assert!(!response_create_has_previous_response_id(
        &json!({"previous_response_id": {"id": "resp_123"}})
    ));
    assert!(!response_create_has_previous_response_id(
        &json!({"previous_response_id": null})
    ));
    assert!(!response_create_has_previous_response_id(&json!({})));

    assert!(validate_response_create_previous_response_id(
        &json!({"previous_response_id": "resp_123"})
    )
    .is_ok());
    assert!(
        validate_response_create_previous_response_id(&json!({"previous_response_id": null}))
            .is_ok()
    );
    for invalid in [json!("  "), json!(42), json!({"id": "resp_123"})] {
        assert!(validate_response_create_previous_response_id(
            &json!({"previous_response_id": invalid})
        )
        .is_err());
    }
    assert!(validate_response_create_previous_response_id(&json!({
        "previous_response_id": "x".repeat(MAX_RESPONSES_WEBSOCKET_RESPONSE_ID_BYTES + 1)
    }))
    .is_err());
}

#[test]
fn named_streams_fail_closed_until_lane_multiplexing_is_implemented() {
    assert!(validate_response_create_stream_id_support(&json!({})).is_ok());
    for stream_id in [
        json!(null),
        json!(""),
        json!("invalid/lane"),
        json!("x".repeat(257)),
        json!(42),
    ] {
        assert_eq!(
            validate_response_create_stream_id_support(&json!({"stream_id": stream_id})),
            Err("invalid_response_create_stream_id")
        );
    }
    assert_eq!(
        validate_response_create_stream_id_support(&json!({"stream_id": "main-lane_1.test"})),
        Err("responses_websocket_named_stream_unsupported")
    );
    assert_eq!(
        validated_named_stream_id(&json!({"stream_id": "main-lane_1.test"})),
        Some("main-lane_1.test")
    );
    for invalid in [
        json!(null),
        json!(""),
        json!("invalid/lane"),
        json!("x".repeat(257)),
        json!(42),
    ] {
        assert_eq!(
            validated_named_stream_id(&json!({"stream_id": invalid})),
            None
        );
    }
}

#[test]
fn effective_lite_contract_uses_the_converged_provider_header() {
    let mut decision: crate::execution::serving::AiExecutionDecision =
        serde_json::from_value(json!({
            "action": "local",
            "provider_type": "codex",
            "provider_api_format": "openai:responses",
            "provider_request_headers": {}
        }))
        .expect("minimal decision");
    let normalization = ResponsesWebSocketBodyNormalization::for_tests("gpt-5.6-sol")
        .with_provider_type_for_tests("codex");
    assert!(!planned_request_uses_codex_responses_lite(
        &decision,
        &normalization
    ));

    decision.provider_request_headers.insert(
        crate::execution::serving::CODEX_RESPONSES_LITE_HEADER.to_string(),
        "false".to_string(),
    );
    assert!(!planned_request_uses_codex_responses_lite(
        &decision,
        &normalization
    ));

    decision.provider_request_headers.clear();
    decision.provider_request_headers.insert(
        crate::execution::serving::CODEX_RESPONSES_LITE_HEADER.to_ascii_uppercase(),
        "TRUE".to_string(),
    );
    assert!(planned_request_uses_codex_responses_lite(
        &decision,
        &normalization
    ));

    decision.provider_request_body = Some(json!({
        "model": "gpt-5.6-sol",
        "context_management": {"compact_threshold": 1000}
    }));
    assert!(!planned_request_uses_codex_responses_lite(
        &decision,
        &normalization
    ));
    decision.provider_request_body = None;

    // Header rules on a custom provider must not be able to spoof the
    // internal Codex contract marker and enable Lite de-duplication.
    decision.provider_type = Some("custom".to_string());
    assert!(!planned_request_uses_codex_responses_lite(
        &decision,
        &normalization
    ));
    decision.provider_type = Some("codex".to_string());
    let custom_normalization = ResponsesWebSocketBodyNormalization::for_tests("gpt-5.6-sol");
    assert!(!planned_request_uses_codex_responses_lite(
        &decision,
        &custom_normalization
    ));
}

#[test]
fn responses_lite_continuation_deduplicates_only_matching_static_config() {
    let first = json!({
        "type": "response.create",
        "model": "gpt-5.6-sol",
        "instructions": "developer instructions",
        "tools": [{"type": "function", "name": "lookup", "parameters": {}}],
        "input": [{"role": "user", "content": "hello"}]
    });
    let stored = ResponsesLiteStaticConfig::from_response_create(&first);
    let continuation = json!({
        "type": "response.create",
        "model": "gpt-5.6-sol",
        "previous_response_id": "resp_1",
        "instructions": "developer instructions",
        "tools": [{"type": "function", "name": "lookup", "parameters": {}}],
        "input": [{"type": "function_call_output", "call_id": "call_1", "output": "ok"}]
    });

    let prepared = prepare_responses_lite_continuation(&continuation, &stored)
        .expect("matching static config should be inherited");
    assert!(prepared.get("tools").is_none());
    assert!(prepared.get("instructions").is_none());
    assert_eq!(prepared["input"].as_array().map(Vec::len), Some(1));

    let changed_instructions = json!({
        "type": "response.create",
        "model": "gpt-5.6-sol",
        "previous_response_id": "resp_1",
        "instructions": "different instructions",
        "input": []
    });
    assert_eq!(
        prepare_responses_lite_continuation(&changed_instructions, &stored),
        Err("responses_lite_continuation_static_config_changed")
    );
    let changed_tools = json!({
        "type": "response.create",
        "model": "gpt-5.6-sol",
        "previous_response_id": "resp_1",
        "tools": [{"type": "function", "name": "other", "parameters": {}}],
        "input": []
    });
    assert_eq!(
        prepare_responses_lite_continuation(&changed_tools, &stored),
        Err("responses_lite_continuation_static_config_changed")
    );
}

#[test]
fn responses_lite_static_tools_match_the_actual_client_executed_synthetic_subset() {
    let function = json!({"type": "function", "name": "lookup", "parameters": {}});
    let custom = json!({"type": "custom", "name": "shell", "format": {}});
    let namespace = json!({"type": "namespace", "name": "browser", "tools": []});
    let client_search = json!({"type": "tool_search", "execution": "client"});
    let first = json!({
        "type": "response.create",
        "model": "gpt-5.6-sol",
        "instructions": "developer instructions",
        "tools": [
            function.clone(),
            {"type": "web_search"},
            {"type": "image_generation"},
            custom.clone(),
            namespace.clone(),
            client_search.clone(),
            {"type": "tool_search", "execution": "server"},
            {"type": "tool_search"},
            {"type": "future_hosted_tool"}
        ],
        "input": [{"role": "user", "content": "hello"}]
    });
    let stored = ResponsesLiteStaticConfig::from_response_create(&first);
    let continuation = json!({
        "type": "response.create",
        "model": "gpt-5.6-sol",
        "previous_response_id": "resp_1",
        "input": [
            {
                "type": "additional_tools",
                "role": "developer",
                "tools": [function, custom, namespace, client_search]
            },
            {
                "type": "message",
                "role": "developer",
                "content": [{"type": "input_text", "text": "developer instructions"}]
            },
            {"type": "function_call_output", "call_id": "call_1", "output": "ok"}
        ]
    });

    let prepared = prepare_responses_lite_continuation(&continuation, &stored)
        .expect("hosted tools are not part of the stored Lite synthetic prefix");
    let input = prepared["input"].as_array().expect("prepared input");
    assert_eq!(input.len(), 1);
    assert_eq!(input[0]["type"], "function_call_output");
}

#[test]
fn responses_lite_static_identity_must_be_retained_before_redaction() {
    let raw_first = json!({
        "type": "response.create",
        "model": "gpt-5.6-sol",
        "instructions": "customer secret",
        "tools": [{
            "type": "function",
            "name": "lookup",
            "description": "customer secret"
        }],
        "input": []
    });
    let redacted_first = json!({
        "type": "response.create",
        "model": "gpt-5.6-sol",
        "instructions": "<AETHER_MASK:bucket-a:1>",
        "tools": [{
            "type": "function",
            "name": "lookup",
            "description": "<AETHER_MASK:bucket-a:2>"
        }],
        "input": []
    });
    let raw_continuation = json!({
        "type": "response.create",
        "model": "gpt-5.6-sol",
        "previous_response_id": "resp_1",
        "instructions": "customer secret",
        "tools": [{
            "type": "function",
            "name": "lookup",
            "description": "customer secret"
        }],
        "input": [{"type": "function_call_output", "call_id": "call_1", "output": "ok"}]
    });

    let raw_identity = ResponsesLiteStaticConfig::from_response_create(&raw_first);
    let prepared = prepare_responses_lite_continuation(&raw_continuation, &raw_identity)
        .expect("the same plaintext configuration should be inherited");
    assert!(prepared.get("tools").is_none());
    assert!(prepared.get("instructions").is_none());

    let redacted_identity = ResponsesLiteStaticConfig::from_response_create(&redacted_first);
    assert_eq!(
        prepare_responses_lite_continuation(&raw_continuation, &redacted_identity),
        Err("responses_lite_continuation_static_config_changed")
    );
}

#[test]
fn responses_lite_static_hash_is_stable_across_object_key_order() {
    let first = json!({
        "type": "response.create",
        "tools": [{
            "type": "function",
            "name": "lookup",
            "parameters": {"type": "object", "properties": {"b": {}, "a": {}}}
        }],
        "instructions": "same"
    });
    let reordered = json!({
        "instructions": "same",
        "tools": [{
            "parameters": {"properties": {"a": {}, "b": {}}, "type": "object"},
            "name": "lookup",
            "type": "function"
        }],
        "type": "response.create"
    });

    assert_eq!(
        ResponsesLiteStaticConfig::from_response_create(&first),
        ResponsesLiteStaticConfig::from_response_create(&reordered)
    );
}

#[test]
fn decision_without_a_provider_body_uses_the_prepared_continuation_fallback() {
    let first = json!({
        "type": "response.create",
        "model": "gpt-5.6-sol",
        "instructions": "developer instructions",
        "tools": [{"type": "function", "name": "lookup", "parameters": {}}],
        "input": [{"role": "user", "content": "hello"}]
    });
    let stored = ResponsesLiteStaticConfig::from_response_create(&first);
    let continuation = json!({
        "type": "response.create",
        "model": "gpt-5.6-sol",
        "previous_response_id": "resp_1",
        "instructions": "developer instructions",
        "tools": [{"type": "function", "name": "lookup", "parameters": {}}],
        "input": [{"type": "function_call_output", "call_id": "call_1", "output": "ok"}]
    });
    let prepared = prepare_responses_lite_continuation(&continuation, &stored)
        .expect("matching configuration");
    let decision: crate::execution::serving::AiExecutionDecision = serde_json::from_value(json!({
        "action": "local"
    }))
    .expect("minimal decision");

    let normalization = ResponsesWebSocketBodyNormalization::for_tests("gpt-5.6-sol")
        .with_provider_type_for_tests("codex");
    let outbound = planned_response_create_event(&decision, &normalization, &prepared)
        .expect("prepared fallback should serialize");
    let outbound: Value = serde_json::from_str(&outbound).expect("provider event");
    assert!(outbound.get("tools").is_none());
    assert!(outbound.get("instructions").is_none());
    assert_eq!(outbound["previous_response_id"], "resp_1");
    assert_eq!(outbound["input"].as_array().map(Vec::len), Some(1));
}

#[test]
fn responses_lite_continuation_removes_a_repeated_synthetic_prefix() {
    let first = json!({
        "type": "response.create",
        "model": "gpt-5.6-sol",
        "input": [
            {"type": "additional_tools", "role": "developer", "tools": [
                {"type": "function", "name": "lookup", "parameters": {}}
            ]},
            {"type": "message", "role": "developer", "content": [
                {"type": "input_text", "text": "developer instructions"}
            ]},
            {"role": "user", "content": "hello"}
        ]
    });
    let stored = ResponsesLiteStaticConfig::from_response_create(&first);
    let continuation = json!({
        "type": "response.create",
        "model": "gpt-5.6-sol",
        "previous_response_id": "resp_1",
        "input": [
            {"type": "additional_tools", "role": "developer", "tools": [
                {"type": "function", "name": "lookup", "parameters": {}}
            ]},
            {"type": "message", "role": "developer", "content": [
                {"type": "input_text", "text": "developer instructions"}
            ]},
            {"type": "function_call_output", "call_id": "call_1", "output": "ok"}
        ]
    });

    let prepared = prepare_responses_lite_continuation(&continuation, &stored)
        .expect("matching synthetic prefix should be inherited");
    let input = prepared["input"].as_array().expect("prepared input");
    assert_eq!(input.len(), 1);
    assert_eq!(input[0]["type"], "function_call_output");
}

#[test]
fn responses_lite_continuation_removes_an_instructions_only_synthetic_prefix() {
    let first = json!({
        "type": "response.create",
        "model": "gpt-5.6-sol",
        "instructions": "developer instructions",
        "input": [{"role": "user", "content": "hello"}]
    });
    let stored = ResponsesLiteStaticConfig::from_response_create(&first);
    let continuation = json!({
        "type": "response.create",
        "model": "gpt-5.6-sol",
        "previous_response_id": "resp_1",
        "input": [
            {"type": "message", "role": "developer", "content": [
                {"type": "input_text", "text": "developer instructions"}
            ]},
            {"type": "function_call_output", "call_id": "call_1", "output": "ok"}
        ]
    });

    let prepared = prepare_responses_lite_continuation(&continuation, &stored)
        .expect("matching instructions-only prefix should be inherited");
    let input = prepared["input"].as_array().expect("prepared input");
    assert_eq!(input.len(), 1);
    assert_eq!(input[0]["type"], "function_call_output");
}
