use super::*;

#[tokio::test]
async fn kiro_stream_summary_applies_prompt_cache_usage_from_original_request() {
    let request_body = json!({
        "model": "claude-opus-4-7",
        "system": [
            {
                "type": "text",
                "text": "cacheable system ".repeat(600),
                "cache_control": {"type": "ephemeral"}
            }
        ],
        "messages": [
            {
                "role": "user",
                "content": [
                    {
                        "type": "text",
                        "text": "cacheable prompt ".repeat(1200),
                        "cache_control": {"type": "ephemeral"}
                    }
                ]
            }
        ]
    });
    let report_context = json!({
        "original_request_body": request_body,
        "kiro_simulated_cache_enabled": true,
    });
    let plan = ExecutionPlan {
        target: Default::default(),
        request_id: "req-kiro-cache-stream".into(),
        candidate_id: Some("cand-kiro-cache-stream".into()),
        provider_name: Some("Kiro".into()),
        provider_id: "provider-kiro-cache-stream".into(),
        endpoint_id: "endpoint-kiro-cache-stream".into(),
        key_id: "key-kiro-cache-stream".into(),
        method: "POST".into(),
        url: "https://q.us-east-1.amazonaws.com/generateAssistantResponse?beta=true".into(),
        headers: BTreeMap::new(),
        content_type: Some("application/json".into()),
        content_encoding: None,
        body: RequestBody::from_json(json!({"conversationState": {}})),
        stream: true,
        client_api_format: "claude:messages".into(),
        provider_api_format: "claude:messages".into(),
        model_name: Some("claude-opus-4-7".into()),
        proxy: None,
        transport_profile: None,
        timeouts: None,
    };
    let state = test_state();

    let mut first_summary = Some(ExecutionStreamTerminalSummary {
        standardized_usage: Some(StandardizedUsage {
            input_tokens: 6_000,
            output_tokens: 17,
            ..StandardizedUsage::new()
        }),
        ..ExecutionStreamTerminalSummary::default()
    });
    maybe_apply_kiro_prompt_cache_usage_to_stream_summary(
        &state,
        &plan,
        Some(&report_context),
        &mut first_summary,
    )
    .await;
    let first_usage = first_summary
        .as_ref()
        .and_then(|summary| summary.standardized_usage.as_ref())
        .expect("first usage should exist");
    assert!(first_usage.cache_creation_tokens > 0);
    assert_eq!(first_usage.cache_read_tokens, 0);
    assert_eq!(
        first_usage.token_source,
        Some(aether_contracts::UsageTokenSource::Mixed)
    );

    let mut second_summary = Some(ExecutionStreamTerminalSummary {
        standardized_usage: Some(StandardizedUsage {
            input_tokens: 6_000,
            output_tokens: 19,
            ..StandardizedUsage::new()
        }),
        ..ExecutionStreamTerminalSummary::default()
    });
    maybe_apply_kiro_prompt_cache_usage_to_stream_summary(
        &state,
        &plan,
        Some(&report_context),
        &mut second_summary,
    )
    .await;
    let second_usage = second_summary
        .as_ref()
        .and_then(|summary| summary.standardized_usage.as_ref())
        .expect("second usage should exist");
    assert!(second_usage.cache_read_tokens > 0);
    assert_eq!(second_usage.cache_creation_tokens, 0);
    assert!(second_usage.input_tokens < 6_000);
    assert_eq!(second_usage.output_tokens, 19);
    assert_eq!(
        second_usage.token_source,
        Some(aether_contracts::UsageTokenSource::Mixed)
    );
}

#[tokio::test]
async fn kiro_stream_summary_reads_cached_prefix_within_prompt_cache_lookback_window() {
    let first_request_body = json!({
        "model": "claude-sonnet-4.6",
        "messages": [{
            "role": "user",
            "content": [{
                "type": "text",
                "text": "shared first turn ".repeat(600),
                "cache_control": {"type": "ephemeral"}
            }]
        }]
    });
    let mut second_messages = vec![json!({
        "role": "user",
        "content": [{
            "type": "text",
            "text": "shared first turn ".repeat(600)
        }]
    })];
    for index in 0..12 {
        second_messages.push(json!({
            "role": if index % 2 == 0 { "assistant" } else { "user" },
            "content": format!("intermediate stream turn {index}")
        }));
    }
    second_messages.push(json!({
        "role": "user",
        "content": [{
            "type": "text",
            "text": "new tail turn ".repeat(600),
            "cache_control": {"type": "ephemeral"}
        }]
    }));
    let second_request_body = json!({
        "model": "claude-sonnet-4.6",
        "messages": second_messages
    });
    let plan = ExecutionPlan {
        target: Default::default(),
        request_id: "req-kiro-cache-stream-long-tail".into(),
        candidate_id: Some("cand-kiro-cache-stream-long-tail".into()),
        provider_name: Some("Kiro".into()),
        provider_id: "provider-kiro-cache-stream-long-tail".into(),
        endpoint_id: "endpoint-kiro-cache-stream-long-tail".into(),
        key_id: "key-kiro-cache-stream-long-tail".into(),
        method: "POST".into(),
        url: "https://q.us-east-1.amazonaws.com/generateAssistantResponse?beta=true".into(),
        headers: BTreeMap::new(),
        content_type: Some("application/json".into()),
        content_encoding: None,
        body: RequestBody::from_json(json!({"conversationState": {}})),
        stream: true,
        client_api_format: "claude:messages".into(),
        provider_api_format: "claude:messages".into(),
        model_name: Some("claude-sonnet-4.6".into()),
        proxy: None,
        transport_profile: None,
        timeouts: None,
    };
    let first_report_context = json!({
        "original_request_body": first_request_body,
        "kiro_simulated_cache_enabled": true,
    });
    let second_report_context = json!({
        "original_request_body": second_request_body,
        "kiro_simulated_cache_enabled": true,
    });
    let state = test_state();

    let mut first_summary = Some(ExecutionStreamTerminalSummary {
        standardized_usage: Some(StandardizedUsage {
            input_tokens: 4_000,
            output_tokens: 17,
            ..StandardizedUsage::new()
        }),
        ..ExecutionStreamTerminalSummary::default()
    });
    maybe_apply_kiro_prompt_cache_usage_to_stream_summary(
        &state,
        &plan,
        Some(&first_report_context),
        &mut first_summary,
    )
    .await;
    let first_usage = first_summary
        .as_ref()
        .and_then(|summary| summary.standardized_usage.as_ref())
        .expect("first usage should exist");
    assert!(first_usage.cache_creation_tokens > 0);
    assert_eq!(first_usage.cache_read_tokens, 0);

    let mut second_summary = Some(ExecutionStreamTerminalSummary {
        standardized_usage: Some(StandardizedUsage {
            input_tokens: 8_000,
            output_tokens: 19,
            ..StandardizedUsage::new()
        }),
        ..ExecutionStreamTerminalSummary::default()
    });
    maybe_apply_kiro_prompt_cache_usage_to_stream_summary(
        &state,
        &plan,
        Some(&second_report_context),
        &mut second_summary,
    )
    .await;
    let second_usage = second_summary
        .as_ref()
        .and_then(|summary| summary.standardized_usage.as_ref())
        .expect("second usage should exist");
    assert!(
        second_usage.cache_read_tokens > 0,
        "stream summary should reuse the far earlier cached prefix"
    );
    assert!(second_usage.cache_creation_tokens > 0);
    assert_eq!(second_usage.output_tokens, 19);
}

#[tokio::test]
async fn kiro_stream_summary_seeds_input_tokens_without_cache_control() {
    let request_body = json!({
        "model": "claude-opus-4-7",
        "system": [
            {
                "type": "text",
                "text": "non cacheable system ".repeat(400)
            }
        ],
        "messages": [
            {
                "role": "user",
                "content": [
                    {
                        "type": "text",
                        "text": "non cacheable prompt ".repeat(800)
                    }
                ]
            }
        ]
    });
    let report_context = json!({
        "original_request_body": request_body,
        "kiro_simulated_cache_enabled": true,
    });
    let plan = ExecutionPlan {
        target: Default::default(),
        request_id: "req-kiro-non-cache".into(),
        candidate_id: Some("cand-kiro-non-cache".into()),
        provider_name: Some("Kiro".into()),
        provider_id: "provider-kiro-non-cache".into(),
        endpoint_id: "endpoint-kiro-non-cache".into(),
        key_id: "key-kiro-non-cache".into(),
        method: "POST".into(),
        url: "https://q.us-east-1.amazonaws.com/generateAssistantResponse?beta=true".into(),
        headers: BTreeMap::new(),
        content_type: Some("application/json".into()),
        content_encoding: None,
        body: RequestBody::from_json(json!({"conversationState": {}})),
        stream: true,
        client_api_format: "claude:messages".into(),
        provider_api_format: "claude:messages".into(),
        model_name: Some("claude-opus-4-7".into()),
        proxy: None,
        transport_profile: None,
        timeouts: None,
    };
    let state = test_state();

    let mut summary = Some(ExecutionStreamTerminalSummary {
        standardized_usage: Some(StandardizedUsage {
            input_tokens: 0,
            output_tokens: 13,
            ..StandardizedUsage::new()
        }),
        ..ExecutionStreamTerminalSummary::default()
    });

    maybe_apply_kiro_prompt_cache_usage_to_stream_summary(
        &state,
        &plan,
        Some(&report_context),
        &mut summary,
    )
    .await;

    let usage = summary
        .as_ref()
        .and_then(|summary| summary.standardized_usage.as_ref())
        .expect("usage should exist");

    assert!(usage.input_tokens > 0);
    assert_eq!(usage.cache_creation_tokens, 0);
    assert_eq!(usage.cache_read_tokens, 0);
    assert_eq!(usage.output_tokens, 13);
    assert_eq!(
        usage.token_source,
        Some(aether_contracts::UsageTokenSource::Mixed)
    );

    use aether_contracts::UsageTokenSource::{Estimated, Mixed};
    for (hint, source, input, output, cache, expected) in [
        (Some("estimated"), None, 0, 13, 0, Some(Estimated)),
        (None, Some(Estimated), 0, 13, 0, Some(Estimated)),
        (None, None, 0, 0, 200, Some(Mixed)),
        (None, None, 0, 0, 0, Some(Estimated)),
        (None, None, 50, 13, 0, None),
    ] {
        let mut context = report_context.clone();
        if let Some(hint) = hint {
            context["usage_token_source"] = json!(hint);
        }
        let mut summary = Some(ExecutionStreamTerminalSummary {
            standardized_usage: Some(StandardizedUsage {
                token_source: source,
                input_tokens: input,
                output_tokens: output,
                cache_read_tokens: cache,
                ..StandardizedUsage::new()
            }),
            ..Default::default()
        });
        maybe_apply_kiro_prompt_cache_usage_to_stream_summary(
            &state,
            &plan,
            Some(&context),
            &mut summary,
        )
        .await;
        let usage = summary.unwrap().standardized_usage.unwrap();
        assert!(usage.input_tokens > 0);
        assert_eq!(usage.output_tokens, output);
        assert_eq!(usage.cache_read_tokens, cache);
        assert_eq!(
            usage.token_source, expected,
            "hint={hint:?}, source={source:?}"
        );
    }
}

#[tokio::test]
async fn kiro_stream_summary_bills_existing_cache_usage_when_input_is_zero() {
    let request_body = json!({
        "model": "claude-opus-4-7",
        "system": [
            {
                "type": "text",
                "text": "cached system ".repeat(800)
            }
        ],
        "messages": [
            {
                "role": "user",
                "content": [
                    {
                        "type": "text",
                        "text": "cached prompt ".repeat(1400)
                    }
                ]
            }
        ]
    });
    let report_context = json!({
        "original_request_body": request_body,
        "kiro_simulated_cache_enabled": true,
    });
    let plan = ExecutionPlan {
        target: Default::default(),
        request_id: "req-kiro-existing-cache".into(),
        candidate_id: Some("cand-kiro-existing-cache".into()),
        provider_name: Some("Kiro".into()),
        provider_id: "provider-kiro-existing-cache".into(),
        endpoint_id: "endpoint-kiro-existing-cache".into(),
        key_id: "key-kiro-existing-cache".into(),
        method: "POST".into(),
        url: "https://q.us-east-1.amazonaws.com/generateAssistantResponse?beta=true".into(),
        headers: BTreeMap::new(),
        content_type: Some("application/json".into()),
        content_encoding: None,
        body: RequestBody::from_json(json!({"conversationState": {}})),
        stream: true,
        client_api_format: "claude:messages".into(),
        provider_api_format: "claude:messages".into(),
        model_name: Some("claude-opus-4-7".into()),
        proxy: None,
        transport_profile: None,
        timeouts: None,
    };
    let state = test_state();

    let mut summary = Some(ExecutionStreamTerminalSummary {
        standardized_usage: Some(StandardizedUsage {
            input_tokens: 0,
            output_tokens: 23,
            cache_read_tokens: 200,
            ..StandardizedUsage::new()
        }),
        ..ExecutionStreamTerminalSummary::default()
    });

    maybe_apply_kiro_prompt_cache_usage_to_stream_summary(
        &state,
        &plan,
        Some(&report_context),
        &mut summary,
    )
    .await;

    let usage = summary
        .as_ref()
        .and_then(|summary| summary.standardized_usage.as_ref())
        .expect("usage should exist");

    assert!(usage.input_tokens > 0);
    assert_eq!(usage.cache_read_tokens, 200);
    assert_eq!(usage.cache_creation_tokens, 0);
    assert_eq!(usage.output_tokens, 23);
}

#[tokio::test]
async fn kiro_stream_summary_clears_cache_usage_when_simulated_cache_disabled() {
    let request_body = json!({
        "model": "claude-opus-4-7",
        "system": [
            {
                "type": "text",
                "text": "disabled cache summary system ".repeat(800),
                "cache_control": {"type": "ephemeral"}
            }
        ],
        "messages": [
            {
                "role": "user",
                "content": [
                    {
                        "type": "text",
                        "text": "disabled cache summary prompt ".repeat(1400),
                        "cache_control": {"type": "ephemeral"}
                    }
                ]
            }
        ]
    });
    let report_context = json!({
        "original_request_body": request_body,
    });
    let plan = ExecutionPlan {
        target: Default::default(),
        request_id: "req-kiro-summary-cache-disabled".into(),
        candidate_id: Some("cand-kiro-summary-cache-disabled".into()),
        provider_name: Some("Kiro".into()),
        provider_id: "provider-kiro-summary-cache-disabled".into(),
        endpoint_id: "endpoint-kiro-summary-cache-disabled".into(),
        key_id: "key-kiro-summary-cache-disabled".into(),
        method: "POST".into(),
        url: "https://q.us-east-1.amazonaws.com/generateAssistantResponse?beta=true".into(),
        headers: BTreeMap::new(),
        content_type: Some("application/json".into()),
        content_encoding: None,
        body: RequestBody::from_json(json!({"conversationState": {}})),
        stream: true,
        client_api_format: "claude:messages".into(),
        provider_api_format: "claude:messages".into(),
        model_name: Some("claude-opus-4-7".into()),
        proxy: None,
        transport_profile: None,
        timeouts: None,
    };
    let state = test_state();

    let mut summary = Some(ExecutionStreamTerminalSummary {
        standardized_usage: Some(StandardizedUsage {
            input_tokens: 0,
            output_tokens: 23,
            cache_creation_tokens: 500,
            cache_read_tokens: 700,
            ..StandardizedUsage::new()
        }),
        ..ExecutionStreamTerminalSummary::default()
    });

    maybe_apply_kiro_prompt_cache_usage_to_stream_summary(
        &state,
        &plan,
        Some(&report_context),
        &mut summary,
    )
    .await;

    let usage = summary
        .as_ref()
        .and_then(|summary| summary.standardized_usage.as_ref())
        .expect("usage should exist");

    assert!(usage.input_tokens > 0);
    assert_eq!(usage.cache_creation_tokens, 0);
    assert_eq!(usage.cache_read_tokens, 0);
    assert_eq!(usage.output_tokens, 23);
}

#[tokio::test]
async fn kiro_stream_summary_does_not_subtract_cache_from_already_billed_input() {
    let request_body = json!({
        "model": "claude-opus-4-7",
        "messages": [
            {
                "role": "user",
                "content": [
                    {
                        "type": "text",
                        "text": "cached history ".repeat(400),
                        "cache_control": {"type": "ephemeral"}
                    },
                    {
                        "type": "text",
                        "text": "new user turn"
                    }
                ]
            }
        ]
    });
    let report_context = json!({
        "original_request_body": request_body,
        "input_tokens": 24_770,
        "cache_creation_input_tokens": 175,
        "cache_read_input_tokens": 24_463,
        "kiro_simulated_cache_enabled": true
    });
    let plan = ExecutionPlan {
        target: Default::default(),
        request_id: "req-kiro-billed-input".into(),
        candidate_id: Some("cand-kiro-billed-input".into()),
        provider_name: Some("Kiro".into()),
        provider_id: "provider-kiro-billed-input".into(),
        endpoint_id: "endpoint-kiro-billed-input".into(),
        key_id: "key-kiro-billed-input".into(),
        method: "POST".into(),
        url: "https://q.us-east-1.amazonaws.com/generateAssistantResponse?beta=true".into(),
        headers: BTreeMap::new(),
        content_type: Some("application/json".into()),
        content_encoding: None,
        body: RequestBody::from_json(json!({"conversationState": {}})),
        stream: true,
        client_api_format: "claude:messages".into(),
        provider_api_format: "claude:messages".into(),
        model_name: Some("claude-opus-4-7".into()),
        proxy: None,
        transport_profile: None,
        timeouts: None,
    };
    let state = test_state();

    let mut summary = Some(ExecutionStreamTerminalSummary {
        standardized_usage: Some(StandardizedUsage {
            input_tokens: 132,
            output_tokens: 167,
            cache_creation_tokens: 175,
            cache_read_tokens: 24_463,
            ..StandardizedUsage::new()
        }),
        ..ExecutionStreamTerminalSummary::default()
    });

    maybe_apply_kiro_prompt_cache_usage_to_stream_summary(
        &state,
        &plan,
        Some(&report_context),
        &mut summary,
    )
    .await;

    let usage = summary
        .as_ref()
        .and_then(|summary| summary.standardized_usage.as_ref())
        .expect("usage should exist");

    assert_eq!(usage.input_tokens, 132);
    assert_eq!(usage.cache_creation_tokens, 175);
    assert_eq!(usage.cache_read_tokens, 24_463);
    assert_eq!(usage.output_tokens, 167);
    assert_eq!(
        usage.token_source,
        Some(aether_contracts::UsageTokenSource::Mixed)
    );
}

#[tokio::test]
async fn kiro_report_context_seeds_input_tokens_from_original_request_body() {
    let request_body = json!({
        "model": "claude-opus-4-7",
        "system": [
            {
                "type": "text",
                "text": "seeded system ".repeat(600)
            }
        ],
        "messages": [
            {
                "role": "user",
                "content": [
                    {
                        "type": "text",
                        "text": "seeded prompt ".repeat(1200)
                    }
                ]
            }
        ]
    });
    let plan = ExecutionPlan {
        target: Default::default(),
        request_id: "req-kiro-seed".into(),
        candidate_id: Some("cand-kiro-seed".into()),
        provider_name: Some("Kiro".into()),
        provider_id: "provider-kiro-seed".into(),
        endpoint_id: "endpoint-kiro-seed".into(),
        key_id: "key-kiro-seed".into(),
        method: "POST".into(),
        url: "https://q.us-east-1.amazonaws.com/generateAssistantResponse?beta=true".into(),
        headers: BTreeMap::new(),
        content_type: Some("application/json".into()),
        content_encoding: None,
        body: RequestBody::from_json(json!({"conversationState": {}})),
        stream: true,
        client_api_format: "claude:messages".into(),
        provider_api_format: "claude:messages".into(),
        model_name: Some("claude-opus-4-7".into()),
        proxy: None,
        transport_profile: None,
        timeouts: None,
    };
    let mut report_context = Some(json!({
        "original_request_body": request_body,
        "kiro_simulated_cache_enabled": true,
    }));

    seed_kiro_report_context_input_tokens(&plan, &mut report_context);

    let input_tokens = report_context
        .as_ref()
        .and_then(|context| context.get("input_tokens"))
        .and_then(Value::as_u64)
        .expect("kiro input tokens should be seeded");
    assert!(input_tokens > 0);
}

#[tokio::test]
async fn kiro_report_context_seeds_prompt_cache_usage_before_stream_rewrite() {
    let request_body = json!({
        "model": "claude-opus-4-7",
        "system": [
            {
                "type": "text",
                "text": "cache seed system ".repeat(600),
                "cache_control": {"type": "ephemeral"}
            }
        ],
        "messages": [
            {
                "role": "user",
                "content": [
                    {
                        "type": "text",
                        "text": "cache seed prompt ".repeat(1200),
                        "cache_control": {"type": "ephemeral"}
                    }
                ]
            }
        ]
    });
    let plan = ExecutionPlan {
        target: Default::default(),
        request_id: "req-kiro-cache-seed".into(),
        candidate_id: Some("cand-kiro-cache-seed".into()),
        provider_name: Some("Kiro".into()),
        provider_id: "provider-kiro-cache-seed".into(),
        endpoint_id: "endpoint-kiro-cache-seed".into(),
        key_id: "key-kiro-cache-seed".into(),
        method: "POST".into(),
        url: "https://q.us-east-1.amazonaws.com/generateAssistantResponse?beta=true".into(),
        headers: BTreeMap::new(),
        content_type: Some("application/json".into()),
        content_encoding: None,
        body: RequestBody::from_json(json!({"conversationState": {}})),
        stream: true,
        client_api_format: "claude:messages".into(),
        provider_api_format: "claude:messages".into(),
        model_name: Some("claude-opus-4-7".into()),
        proxy: None,
        transport_profile: None,
        timeouts: None,
    };
    let mut report_context = Some(json!({
        "original_request_body": request_body,
        "kiro_simulated_cache_enabled": true,
    }));
    let state = AppState::new().expect("gateway state should build");

    seed_kiro_report_context_input_tokens(&plan, &mut report_context);
    seed_kiro_report_context_prompt_cache_usage(&state, &plan, &mut report_context).await;

    let context = report_context.as_ref().expect("context should exist");
    assert!(context
        .get("input_tokens")
        .and_then(Value::as_u64)
        .is_some_and(|value| value > 0));
    assert!(context
        .get("cache_creation_input_tokens")
        .and_then(Value::as_u64)
        .is_some_and(|value| value > 0));
    assert_eq!(
        context
            .get("cache_read_input_tokens")
            .and_then(Value::as_u64),
        Some(0)
    );
}

#[tokio::test]
async fn kiro_report_context_skips_prompt_cache_usage_when_disabled() {
    let request_body = json!({
        "model": "claude-opus-4-7",
        "system": [
            {
                "type": "text",
                "text": "disabled cache system ".repeat(600),
                "cache_control": {"type": "ephemeral"}
            }
        ],
        "messages": [
            {
                "role": "user",
                "content": [
                    {
                        "type": "text",
                        "text": "disabled cache prompt ".repeat(1200),
                        "cache_control": {"type": "ephemeral"}
                    }
                ]
            }
        ]
    });
    let plan = ExecutionPlan {
        target: Default::default(),
        request_id: "req-kiro-cache-disabled".into(),
        candidate_id: Some("cand-kiro-cache-disabled".into()),
        provider_name: Some("Kiro".into()),
        provider_id: "provider-kiro-cache-disabled".into(),
        endpoint_id: "endpoint-kiro-cache-disabled".into(),
        key_id: "key-kiro-cache-disabled".into(),
        method: "POST".into(),
        url: "https://q.us-east-1.amazonaws.com/generateAssistantResponse?beta=true".into(),
        headers: BTreeMap::new(),
        content_type: Some("application/json".into()),
        content_encoding: None,
        body: RequestBody::from_json(json!({"conversationState": {}})),
        stream: true,
        client_api_format: "claude:messages".into(),
        provider_api_format: "claude:messages".into(),
        model_name: Some("claude-opus-4-7".into()),
        proxy: None,
        transport_profile: None,
        timeouts: None,
    };
    let mut report_context = Some(json!({
        "original_request_body": request_body,
    }));
    let state = AppState::new().expect("gateway state should build");

    seed_kiro_report_context_input_tokens(&plan, &mut report_context);
    seed_kiro_report_context_prompt_cache_usage(&state, &plan, &mut report_context).await;

    let context = report_context.as_ref().expect("context should exist");
    assert!(context
        .get("input_tokens")
        .and_then(Value::as_u64)
        .is_some_and(|value| value > 0));
    assert_eq!(context.get("cache_creation_input_tokens"), None);
    assert_eq!(context.get("cache_read_input_tokens"), None);
}
