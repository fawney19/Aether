use super::*;

#[tokio::test]
async fn stream_capture_budget_exhaustion_preserves_inline_bytes_and_terminal_usage() {
    use super::super::super::capture_budget::{StreamBodyCapture, StreamCaptureBudget};

    let chunks = [
            Bytes::from_static(b"data: {\"id\":\"x\",\"model\":\"gpt\",\"choices\":[{\"index\":0,\"delta\":{\"content\":\"hello\"},\"finish_reason\":null}]}\n\n"),
            Bytes::from_static(b"data: {\"id\":\"x\",\"model\":\"gpt\",\"choices\":[{\"index\":0,\"delta\":{},\"finish_reason\":\"stop\"}],\"usage\":{\"prompt_tokens\":11,\"completion_tokens\":7,\"prompt_tokens_details\":{\"cached_tokens\":3}}}\n\n"),
            Bytes::from_static(b"data: [DONE]\n\n"),
        ];
    for budget_bytes in [0, 64] {
        let budget = StreamCaptureBudget::new(budget_bytes);
        let mut state = direct_anthropic_inline_state(
            "capture-budget-inline",
            chunks.iter().cloned().map(Ok).collect(),
        );
        let core = state.finalizer.as_mut().unwrap().core_mut();
        core.requires_anthropic_message_stop = false;
        core.plan.provider_api_format = "openai:chat".to_string();
        core.plan.client_api_format = "openai:chat".to_string();
        core.stream_usage_report_context = Some(json!({
            "provider_api_format": "openai:chat", "client_api_format": "openai:chat"
        }));
        core.stream_usage_observer = Some(StreamingStandardTerminalObserver::default());
        core.provider_buffered_body = StreamBodyCapture::with_budget(Arc::clone(&budget));
        core.buffered_body = StreamBodyCapture::with_budget(budget);
        for expected in &chunks {
            let (actual, next) = state.next_item().await.expect("streamed chunk");
            assert_eq!(actual.unwrap(), *expected);
            state = next;
        }
        let core = state.finalizer.as_mut().unwrap().core_mut();
        assert!(core.terminal_failure.is_none());
        assert!(core.client_visible_stream_completed);
        assert!(core.provider_body_truncated);
        assert!(core.client_body_truncated);
        assert!(core.provider_buffered_body.len() + core.buffered_body.len() <= budget_bytes);
        let summary = finalize_stream_usage_observer(
            &mut core.stream_usage_observer,
            core.stream_usage_report_context.as_ref(),
            &mut core.stream_usage_observer_buffered,
            false,
        )
        .unwrap();
        assert!(summary.observed_finish);
        assert!(summary.parser_error.is_none());
        let payload = build_stream_usage_payload(
            "capture-budget-inline".to_string(),
            "openai_chat_stream".to_string(),
            core.stream_usage_report_context.clone(),
            200,
            BTreeMap::new(),
            &core.provider_buffered_body,
            core.provider_body_truncated,
            &core.buffered_body,
            core.client_body_truncated,
            Some(summary),
            None,
        );
        let seed = aether_usage_runtime::build_stream_terminal_usage_payload_seed(&payload);
        let usage = seed.standardized_usage.unwrap();
        assert_eq!(usage.input_tokens, 11);
        assert_eq!(usage.output_tokens, 7);
        assert_eq!(usage.cache_read_tokens, 3);
        assert_eq!(
            payload.provider_body_state,
            Some(UsageBodyCaptureState::Truncated)
        );
        assert_eq!(
            payload.client_body_state,
            Some(UsageBodyCaptureState::Truncated)
        );
        discard_direct_test_finalizer(&mut state);
    }
}

#[test]
fn stream_capture_fallback_after_skipped_event_updates_tokens_zero_cache_and_tier() {
    let context = json!({"provider_api_format": "openai:chat"});
    let mut observer = Some(StreamingStandardTerminalObserver::default());
    let mut buffer = StreamUsageObservationBuffer::new(BASIC_STREAM_BODY_ANALYSIS_LIMIT_BYTES);
    observe_stream_usage_bytes(observer.as_mut().unwrap(), &context, &mut buffer,
            b"data: {\"id\":\"x\",\"model\":\"gpt\",\"choices\":[{\"index\":0,\"delta\":{},\"finish_reason\":\"stop\"}],\"usage\":{\"prompt_tokens\":100,\"completion_tokens\":10,\"prompt_tokens_details\":{\"cached_tokens\":30}}}\n\n");
    let oversized = format!(
        "data: {{\"content\":\"{}\"}}\n\n",
        "x".repeat(SSE_TERMINAL_DETECTOR_MAX_LINE_BYTES)
    );
    for part in oversized.as_bytes().chunks(4096) {
        observe_stream_usage_bytes(observer.as_mut().unwrap(), &context, &mut buffer, part);
    }
    observe_stream_usage_bytes(observer.as_mut().unwrap(), &context, &mut buffer,
            b"data: {\"\\u0075sage\":{\"prompt_tokens\":100,\"completion_tokens\":500,\"prompt_tokens_details\":{\"cached_tokens\":0}},\"service_tier\":\"priority\"}\n\n");
    let summary =
        finalize_stream_usage_observer(&mut observer, Some(&context), &mut buffer, false).unwrap();
    assert!(summary
        .observation_error
        .as_deref()
        .unwrap()
        .contains("exceeded"));
    assert!(summary.parser_error.is_none());
    assert!(summary.observed_finish);
    assert_eq!(
        summary.provider_actual_service_tier.as_deref(),
        Some("priority")
    );
    let usage = summary.standardized_usage.as_ref().unwrap();
    assert_eq!(usage.input_tokens, 100);
    assert_eq!(usage.output_tokens, 500);
    assert_eq!(usage.cache_read_tokens, 0);

    let eof_summary = ExecutionStreamTerminalSummary {
        standardized_usage: Some(StandardizedUsage {
            input_tokens: 100,
            output_tokens: 10,
            cache_read_tokens: 30,
            ..StandardizedUsage::new()
        }),
        response_id: Some("authoritative-eof-id".to_string()),
        finish_reason: Some("stop".to_string()),
        observed_finish: true,
        ..ExecutionStreamTerminalSummary::default()
    };
    let merged =
        merge_observed_stream_terminal_summary(Some(eof_summary), Some(summary), &buffer).unwrap();
    assert_eq!(merged.response_id.as_deref(), Some("authoritative-eof-id"));
    assert_eq!(merged.finish_reason.as_deref(), Some("stop"));
    assert!(merged.observed_finish);
    assert!(merged
        .observation_error
        .as_deref()
        .unwrap()
        .contains("exceeded"));
    assert!(!stream_terminal_summary_represents_failure_with_requirement(Some(&merged), true));
    let usage = merged.standardized_usage.unwrap();
    assert_eq!(usage.input_tokens, 100);
    assert_eq!(usage.output_tokens, 500);
    assert_eq!(usage.cache_read_tokens, 0);
}

#[test]
fn stream_capture_budget_zero_preserves_conversion_bytes_and_usage() {
    use super::super::super::capture_budget::{StreamBodyCapture, StreamCaptureBudget};

    let context = json!({
        "provider_api_format": "openai:chat",
        "client_api_format": "claude:messages",
        "needs_conversion": true,
    });
    let chunks: [&[u8]; 3] = [
            b"data: {\"id\":\"x\",\"model\":\"gpt\",\"choices\":[{\"index\":0,\"delta\":{\"role\":\"assistant\",\"content\":\"hello\"},\"finish_reason\":null}]}\n\n",
            b"data: {\"id\":\"x\",\"model\":\"gpt\",\"choices\":[{\"index\":0,\"delta\":{},\"finish_reason\":\"stop\"}],\"usage\":{\"prompt_tokens\":11,\"completion_tokens\":7,\"prompt_tokens_details\":{\"cached_tokens\":3}}}\n\n",
            b"data: [DONE]\n\n",
        ];
    let mut expected = None;
    for bytes in [32 * 1024, 0] {
        let budget = StreamCaptureBudget::new(bytes);
        let mut provider = StreamBodyCapture::with_budget(Arc::clone(&budget));
        let mut client = StreamBodyCapture::with_budget(budget);
        let mut provider_truncated = false;
        let mut client_truncated = false;
        let mut observer = Some(StreamingStandardTerminalObserver::default());
        let mut buffer = StreamUsageObservationBuffer::new(32 * 1024);
        let mut rewriter = maybe_build_stream_response_rewriter(Some(&context)).unwrap();
        let mut delivered = Vec::new();
        for (index, chunk) in chunks.into_iter().enumerate() {
            provider.append(chunk, 32 * 1024, &mut provider_truncated);
            observe_stream_usage_bytes(observer.as_mut().unwrap(), &context, &mut buffer, chunk);
            let output = rewriter.push_chunk(chunk).unwrap();
            client.append(&output, 32 * 1024, &mut client_truncated);
            delivered.extend(output);
            if index == 0 {
                // Task handoff must also work when audit admits no bytes.
                rewriter = rewriter.into_owned();
            }
        }
        let tail = rewriter.finish().unwrap();
        client.append(&tail, 32 * 1024, &mut client_truncated);
        delivered.extend(tail);
        let summary =
            finalize_stream_usage_observer(&mut observer, Some(&context), &mut buffer, false)
                .unwrap();
        assert!(summary.observed_finish);
        assert!(summary.parser_error.is_none());
        let payload = build_stream_usage_payload(
            "capture-budget-conversion".to_string(),
            "claude_chat_stream".to_string(),
            Some(context.clone()),
            200,
            BTreeMap::new(),
            &provider,
            provider_truncated,
            &client,
            client_truncated,
            Some(summary),
            None,
        );
        let seed = aether_usage_runtime::build_stream_terminal_usage_payload_seed(&payload);
        let usage = seed.standardized_usage.unwrap();
        assert_eq!(usage.input_tokens, 11);
        assert_eq!(usage.output_tokens, 7);
        assert_eq!(usage.cache_read_tokens, 3);
        assert!(String::from_utf8_lossy(&delivered).contains("message_stop"));
        if let Some(expected) = &expected {
            assert_eq!(&delivered, expected);
            assert_eq!(
                payload.provider_body_state,
                Some(UsageBodyCaptureState::Truncated)
            );
            assert_eq!(
                payload.client_body_state,
                Some(UsageBodyCaptureState::Truncated)
            );
        } else {
            expected = Some(delivered);
        }
    }
}

#[test]
fn stream_capture_budget_zero_preserves_sync_json_bridge_terminal_usage_and_tier() {
    use super::super::super::capture_budget::{StreamBodyCapture, StreamCaptureBudget};

    let response = json!({
        "id": "chatcmpl-capture", "object": "chat.completion", "model": "gpt",
        "choices": [{"index": 0, "message": {"role": "assistant", "content": "hello"}, "finish_reason": "stop"}],
        "usage": {"prompt_tokens": 11, "completion_tokens": 7, "total_tokens": 18,
            "prompt_tokens_details": {"cached_tokens": 3}},
        "service_tier": "priority",
    });
    let outcome =
        maybe_bridge_standard_sync_json_to_stream(&response, "openai:chat", "openai:chat", None)
            .unwrap()
            .unwrap();
    let delivered = outcome.sse_body;
    assert!(String::from_utf8_lossy(&delivered).contains("hello"));
    assert!(String::from_utf8_lossy(&delivered).contains("[DONE]"));
    let budget = StreamCaptureBudget::new(0);
    let mut provider = StreamBodyCapture::with_budget(Arc::clone(&budget));
    let mut client = StreamBodyCapture::with_budget(budget);
    let mut provider_truncated = false;
    let mut client_truncated = false;
    provider.append(
        &serde_json::to_vec(&response).unwrap(),
        32 * 1024,
        &mut provider_truncated,
    );
    client.append(&delivered, 32 * 1024, &mut client_truncated);
    let summary = outcome.terminal_summary.unwrap();
    assert!(summary.observed_finish);
    assert!(summary.parser_error.is_none());
    assert_eq!(
        summary.provider_actual_service_tier.as_deref(),
        Some("priority")
    );
    let payload = build_stream_usage_payload(
        "capture-budget-sync-bridge".to_string(),
        "openai_chat_stream".to_string(),
        None,
        200,
        BTreeMap::new(),
        &provider,
        provider_truncated,
        &client,
        client_truncated,
        Some(summary),
        None,
    );
    assert!(payload.provider_body_base64.is_none());
    assert!(payload.client_body_base64.is_none());
    assert_eq!(
        payload.provider_body_state,
        Some(UsageBodyCaptureState::Truncated)
    );
    let seed = aether_usage_runtime::build_stream_terminal_usage_payload_seed(&payload);
    let usage = seed.standardized_usage.unwrap();
    assert_eq!(usage.input_tokens, 11);
    assert_eq!(usage.output_tokens, 7);
    assert_eq!(usage.cache_read_tokens, 3);
    assert_eq!(
        seed.provider_actual_service_tier.as_deref(),
        Some("priority")
    );
}

#[test]
fn stream_capture_hard_caps_a_single_oversized_chunk() {
    let mut buffer = vec![1, 2];
    let mut truncated = false;

    append_stream_capture_bytes(&mut buffer, &[3, 4, 5, 6], 4, &mut truncated);

    assert_eq!(buffer, vec![1, 2, 3, 4]);
    assert!(truncated);
}

#[test]
fn stream_capture_encoding_defensively_caps_an_oversized_slice() {
    let (body, state) = build_stream_body_capture_with_limit(b"abcdef", false, 3);
    let decoded = base64::engine::general_purpose::STANDARD
        .decode(body.expect("bounded capture should be encoded"))
        .expect("capture should be valid base64");

    assert_eq!(decoded, b"abc");
    assert_eq!(state, Some(UsageBodyCaptureState::Truncated));
}

#[test]
fn execution_stream_data_chunk_decode_is_bounded_before_allocation() {
    assert_eq!(
        decode_stream_data_chunk_with_limit(Some("YWJj"), None, 3).expect("three decoded bytes"),
        b"abc"
    );
    assert!(decode_stream_data_chunk_with_limit(Some("YWJjZA=="), None, 3).is_err());
    assert!(decode_stream_data_chunk_with_limit(None, Some("abcd"), 3).is_err());
}

#[test]
fn stream_capture_policy_hard_caps_full_and_basic_analysis_buffers() {
    let oversized_chunk = vec![b'x'; BASIC_STREAM_BODY_ANALYSIS_LIMIT_BYTES + 1];

    let full_limit = stream_body_buffer_limit_for_record_level(UsageRequestRecordLevel::Full);
    assert_eq!(
        full_limit,
        crate::execution::runtime::MAX_STREAM_BODY_CAPTURE_BYTES
    );
    let mut full_buffer = Vec::new();
    let mut full_truncated = false;
    append_stream_capture_bytes(
        &mut full_buffer,
        &oversized_chunk,
        full_limit,
        &mut full_truncated,
    );
    assert_eq!(full_buffer, oversized_chunk);
    assert!(!full_truncated);
    let (full_body, full_state) = build_stream_body_capture(&full_buffer, full_truncated);
    assert!(full_body.is_some());
    assert_eq!(full_state, Some(UsageBodyCaptureState::Inline));
    drop(full_body);

    let basic_limit = stream_body_buffer_limit_for_record_level(UsageRequestRecordLevel::Basic);
    assert_eq!(basic_limit, BASIC_STREAM_BODY_ANALYSIS_LIMIT_BYTES);
    let mut basic_buffer = Vec::new();
    let mut basic_truncated = false;
    append_stream_capture_bytes(
        &mut basic_buffer,
        &oversized_chunk,
        basic_limit,
        &mut basic_truncated,
    );
    assert_eq!(basic_buffer.len(), basic_limit);
    assert!(basic_truncated);
    let (basic_body, basic_state) = build_stream_body_capture(&basic_buffer, basic_truncated);
    assert!(basic_body.is_some());
    assert_eq!(basic_state, Some(UsageBodyCaptureState::Truncated));

    let mut event = UsageEvent::new(
        UsageEventType::Completed,
        "req-basic-stream-capture",
        UsageEventData {
            provider_name: "provider".to_string(),
            model: "model".to_string(),
            response_body: basic_body.map(Value::String),
            response_body_state: basic_state,
            client_response_body: Some(json!("captured client body")),
            client_response_body_state: Some(UsageBodyCaptureState::Truncated),
            ..UsageEventData::default()
        },
    );
    apply_usage_body_capture_policy_to_event(
        UsageBodyCapturePolicy {
            record_level: UsageRequestRecordLevel::Basic,
            ..UsageBodyCapturePolicy::default()
        },
        &mut event,
    );

    assert_eq!(event.data.response_body, None);
    assert_eq!(
        event.data.response_body_state,
        Some(UsageBodyCaptureState::Disabled)
    );
    assert_eq!(event.data.client_response_body, None);
    assert_eq!(
        event.data.client_response_body_state,
        Some(UsageBodyCaptureState::Disabled)
    );
}
