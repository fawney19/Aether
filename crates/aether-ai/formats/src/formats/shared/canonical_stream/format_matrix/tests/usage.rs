use super::*;

#[test]
fn terminal_observer_preserves_claude_cache_usage() {
    let report_context = report_context("claude:messages", "openai:chat");
    let mut observer = StreamingStandardTerminalObserver::default();

    observer
        .push_line(
            &report_context,
            data_line(json!({
                "type": "message_start",
                "message": {
                    "id": "msg_cache_123",
                    "model": "claude-sonnet-4-5"
                }
            })),
        )
        .expect("message_start should parse");
    observer
        .push_line(
            &report_context,
            data_line(json!({
                "type": "message_delta",
                "delta": {
                    "stop_reason": "end_turn"
                },
                "usage": {
                    "input_tokens": 6,
                    "output_tokens": 20,
                    "cache_creation_input_tokens": 42262,
                    "cache_read_input_tokens": 0
                }
            })),
        )
        .expect("message_delta should parse");

    let summary = observer
        .latest_summary()
        .cloned()
        .expect("summary should exist");
    let usage = summary
        .standardized_usage
        .expect("standardized usage should exist");

    assert_eq!(usage.input_tokens, 6);
    assert_eq!(usage.output_tokens, 20);
    assert_eq!(usage.cache_creation_tokens, 42_262);
    assert_eq!(usage.cache_read_tokens, 0);
}

#[test]
fn terminal_observer_uses_explicit_provider_stream_event_api_format() {
    let mut report_context = report_context("openai:chat", "openai:responses");
    report_context["provider_stream_event_api_format"] = json!("openai:responses");
    let mut observer = StreamingStandardTerminalObserver::default();

    observer
        .push_line(
            &report_context,
            data_line(json!({
                "type": "response.completed",
                "response": {
                    "id": "resp_codex_123",
                    "object": "response",
                    "model": "gpt-5.5",
                    "status": "completed",
                    "error": null,
                    "incomplete_details": null,
                    "output": [],
                    "usage": {
                        "input_tokens": 26,
                        "input_tokens_details": {
                            "cached_tokens": 0,
                        },
                        "output_tokens": 137,
                        "output_tokens_details": {
                            "reasoning_tokens": 10,
                        },
                        "total_tokens": 163,
                    },
                },
                "sequence_number": 139,
            })),
        )
        .expect("response.completed should parse");

    let summary = observer
        .latest_summary()
        .cloned()
        .expect("summary should exist");
    assert!(summary.observed_finish);
    assert_eq!(summary.parser_error, None);
    let usage = summary
        .standardized_usage
        .expect("standardized usage should exist");

    assert_eq!(usage.input_tokens, 26);
    assert_eq!(usage.output_tokens, 137);
    assert_eq!(usage.reasoning_tokens, 10);
    assert_eq!(usage.cache_read_tokens, 0);
}

#[test]
fn terminal_observer_uses_event_type_when_data_omits_type() {
    let report_context = report_context("openai:responses", "openai:chat");
    let mut observer = StreamingStandardTerminalObserver::default();

    observer
        .push_line(&report_context, event_only_line("response.completed"))
        .expect("event should parse");
    observer
        .push_line(
            &report_context,
            data_line(json!({
                "response": {
                    "id": "resp_terminal_event_only_123",
                    "model": "gpt-5.4",
                    "status": "completed",
                    "output": [],
                    "usage": {
                        "input_tokens": 2,
                        "output_tokens": 3,
                        "total_tokens": 5,
                    },
                },
            })),
        )
        .expect("response.completed should parse");

    let summary = observer.latest_summary().expect("summary should exist");
    assert!(summary.observed_finish);
    assert_eq!(
        summary.response_id.as_deref(),
        Some("resp_terminal_event_only_123")
    );
    assert_eq!(
        summary
            .standardized_usage
            .as_ref()
            .map(|usage| usage.input_tokens),
        Some(2)
    );
}

#[test]
fn terminal_observer_does_not_infer_provider_stream_event_api_format() {
    let report_context = report_context("openai:chat", "openai:responses");
    let mut observer = StreamingStandardTerminalObserver::default();

    observer
        .push_line(
            &report_context,
            data_line(json!({
                "type": "response.completed",
                "response": {
                    "usage": {
                        "input_tokens": 26,
                        "output_tokens": 137,
                        "total_tokens": 163,
                    },
                },
            })),
        )
        .expect("line should be ignored by explicitly selected chat parser");

    assert!(
        observer.latest_summary().is_none(),
        "provider stream parser selection must come from report context, not event sniffing"
    );
}

#[test]
fn terminal_observer_counts_unknown_provider_stream_events() {
    let mut report_context = report_context("openai:chat", "openai:responses");
    report_context["provider_stream_event_api_format"] = json!("openai:responses");
    let mut observer = StreamingStandardTerminalObserver::default();

    observer
        .push_line(
            &report_context,
            data_line(json!({
                "type": "response.future.delta",
                "response": {
                    "id": "resp_unknown_123",
                    "model": "gpt-5.4",
                },
                "payload": {
                    "kept": true,
                },
            })),
        )
        .expect("unknown stream event should be observed");

    let summary = observer
        .latest_summary()
        .cloned()
        .expect("summary should exist");
    assert_eq!(summary.response_id.as_deref(), Some("resp_unknown_123"));
    assert_eq!(summary.model.as_deref(), Some("gpt-5.4"));
    assert_eq!(summary.unknown_event_count, 1);
    assert!(!summary.observed_finish);
}

#[test]
fn terminal_observer_marks_openai_responses_failed_event_as_terminal_error() {
    let mut report_context = report_context("openai:chat", "openai:responses");
    report_context["provider_stream_event_api_format"] = json!("openai:responses");
    let mut observer = StreamingStandardTerminalObserver::default();

    observer
        .push_line(
            &report_context,
            data_line(json!({
                "type": "response.failed",
                "response": {
                    "id": "resp_failed_123",
                    "model": "gpt-5.4",
                    "status": "failed",
                    "error": {
                        "message": "policy failure",
                        "type": "invalid_request_error",
                        "code": "cyber_policy"
                    }
                }
            })),
        )
        .expect("failed event should be observed");

    let summary = observer
        .latest_summary()
        .cloned()
        .expect("summary should exist");
    assert!(summary.observed_finish);
    assert_eq!(summary.finish_reason.as_deref(), Some("error"));
    assert_eq!(summary.parser_error.as_deref(), Some("policy failure"));
    assert_eq!(summary.unknown_event_count, 1);
}

#[test]
fn terminal_observer_marks_openai_responses_incomplete_as_length_finish() {
    let mut report_context = report_context("openai:chat", "openai:responses");
    report_context["provider_stream_event_api_format"] = json!("openai:responses");
    let mut observer = StreamingStandardTerminalObserver::default();

    observer
        .push_line(
            &report_context,
            data_line(json!({
                "type": "response.incomplete",
                "response": {
                    "id": "resp_incomplete_123",
                    "model": "gpt-5.4",
                    "status": "incomplete",
                    "incomplete_details": {
                        "reason": "max_output_tokens",
                    },
                    "output": [],
                    "usage": {
                        "input_tokens": 10,
                        "output_tokens": 20,
                        "total_tokens": 30,
                    },
                },
            })),
        )
        .expect("incomplete event should be observed as terminal finish");

    let summary = observer
        .latest_summary()
        .cloned()
        .expect("summary should exist");
    assert!(summary.observed_finish);
    assert_eq!(summary.finish_reason.as_deref(), Some("length"));
    assert_eq!(summary.parser_error, None);
    assert_eq!(summary.unknown_event_count, 0);
}

#[test]
fn terminal_observer_preserves_actual_service_tier_without_response_capture() {
    let chat_context = report_context("openai:chat", "openai:chat");
    let mut chat_observer = StreamingStandardTerminalObserver::default();
    chat_observer
        .push_line(
            &chat_context,
            data_line(json!({
                "id": "chatcmpl_tier_1",
                "object": "chat.completion.chunk",
                "model": "gpt-5.6",
                "service_tier": "Default",
                "choices": [{"index": 0, "delta": {}, "finish_reason": "stop"}],
                "usage": {"prompt_tokens": 10, "completion_tokens": 2, "total_tokens": 12},
            })),
        )
        .expect("Chat terminal tier should be observed");
    assert_eq!(
        chat_observer
            .latest_summary()
            .and_then(|summary| summary.provider_actual_service_tier.as_deref()),
        Some("default")
    );
    let chat_summary = chat_observer
        .latest_summary()
        .expect("Chat summary should exist");
    assert!(chat_summary.observed_finish);
    assert_eq!(
        chat_summary
            .standardized_usage
            .as_ref()
            .map(|usage| (usage.input_tokens, usage.output_tokens)),
        Some((10, 2))
    );

    let responses_context = report_context("openai:responses", "openai:responses");
    let mut responses_observer = StreamingStandardTerminalObserver::default();
    responses_observer
        .push_line(
            &responses_context,
            data_line(json!({
                "type": "response.completed",
                "response": {
                    "id": "resp_tier_1",
                    "model": "gpt-5.6",
                    "status": "completed",
                    "service_tier": "Flex",
                    "output": [],
                    "usage": {"input_tokens": 10, "output_tokens": 2, "total_tokens": 12},
                },
                "sequence_number": 1,
            })),
        )
        .expect("Responses terminal tier should be observed");
    assert_eq!(
        responses_observer
            .latest_summary()
            .and_then(|summary| summary.provider_actual_service_tier.as_deref()),
        Some("flex")
    );
    let responses_summary = responses_observer
        .latest_summary()
        .expect("Responses summary should exist");
    assert!(responses_summary.observed_finish);
    assert_eq!(
        responses_summary
            .standardized_usage
            .as_ref()
            .map(|usage| (usage.input_tokens, usage.output_tokens)),
        Some((10, 2))
    );
}

#[test]
fn openai_chat_client_chunks_carry_provider_actual_service_tier() {
    let context = report_context("openai:chat", "openai:chat");
    let mut matrix = StreamingStandardFormatMatrix::default();
    let output = matrix
        .transform_line(
            &context,
            data_line(json!({
                "id": "chatcmpl_tier_stream",
                "object": "chat.completion.chunk",
                "model": "gpt-5.6",
                "service_tier": "Default",
                "choices": [{
                    "index": 0,
                    "delta": {"role": "assistant", "content": "done"},
                    "finish_reason": "stop"
                }],
                "usage": {"prompt_tokens": 10, "completion_tokens": 2, "total_tokens": 12}
            })),
        )
        .expect("Chat stream should transform");
    let events = json_data_events(&output);

    assert!(!events.is_empty());
    assert!(events
        .iter()
        .all(|event| event.get("service_tier") == Some(&json!("default"))));
}

#[test]
fn responses_actual_service_tier_reaches_transformed_chat_chunks() {
    let context = report_context("openai:responses", "openai:chat");
    let mut matrix = StreamingStandardFormatMatrix::default();
    let output = matrix
        .transform_line(
            &context,
            data_line(json!({
                "type": "response.completed",
                "response": {
                    "id": "resp_tier_stream",
                    "object": "response",
                    "model": "gpt-5.6",
                    "status": "completed",
                    "service_tier": "Flex",
                    "output": [{
                        "type": "message",
                        "id": "msg_tier_stream",
                        "role": "assistant",
                        "status": "completed",
                        "content": [{
                            "type": "output_text",
                            "text": "done",
                            "annotations": []
                        }]
                    }],
                    "usage": {"input_tokens": 10, "output_tokens": 2, "total_tokens": 12}
                }
            })),
        )
        .expect("Responses stream should transform");
    let events = json_data_events(&output);

    assert!(!events.is_empty());
    assert!(events
        .iter()
        .all(|event| event.get("service_tier") == Some(&json!("flex"))));
}

#[test]
fn terminal_observer_tracks_openai_image_stream_usage() {
    let mut report_context = report_context("openai:image", "openai:chat");
    report_context["image_request"] = json!({
        "size": "1024x1024",
        "quality": "medium",
        "output_format": "png",
    });
    let mut observer = StreamingStandardTerminalObserver::default();

    observer
        .push_line(
            &report_context,
            data_line(json!({
                "type": "response.output_item.done",
                "output_index": 0,
                "item": {
                    "id": "ig_123",
                    "type": "image_generation_call",
                    "result": "aGVsbG8=",
                },
            })),
        )
        .expect("image output item should parse");
    observer
        .push_line(&report_context, b"\n".to_vec())
        .expect("image output event should flush");
    observer
        .push_line(
            &report_context,
            data_line(json!({
                "type": "response.completed",
                "response": {
                    "id": "resp_image_123",
                    "model": "gpt-image-2",
                    "output": [],
                    "tool_usage": {
                        "image_gen": {
                            "input_tokens": 40,
                            "output_tokens": 60,
                            "total_tokens": 100,
                        },
                    },
                },
            })),
        )
        .expect("image completed should parse");
    observer
        .push_line(&report_context, b"\n".to_vec())
        .expect("image completed event should flush");

    let summary = observer
        .finish(&report_context)
        .expect("image summary should finish")
        .expect("summary should exist");
    let usage = summary
        .standardized_usage
        .expect("standardized usage should exist");

    assert_eq!(summary.response_id.as_deref(), Some("resp_image_123"));
    assert_eq!(summary.model.as_deref(), Some("gpt-image-2"));
    assert_eq!(summary.finish_reason.as_deref(), Some("stop"));
    assert!(summary.observed_finish);
    assert_eq!(usage.input_tokens, 40);
    assert_eq!(usage.output_tokens, 60);
    assert_eq!(usage.request_count, 1);
    assert_eq!(usage.dimensions.get("image_count"), Some(&json!(1)));
    assert_eq!(usage.dimensions.get("total_tokens"), Some(&json!(100)));
    assert_eq!(
        usage.dimensions.get("image_size"),
        Some(&json!("1024x1024"))
    );
    assert_eq!(
        usage.dimensions.get("image_output_format"),
        Some(&json!("png"))
    );
    assert_eq!(
        usage.dimensions.get("image_quality"),
        Some(&json!("medium"))
    );
}
