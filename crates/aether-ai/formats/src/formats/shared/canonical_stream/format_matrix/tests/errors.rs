use super::*;

#[test]
fn transforms_provider_errors_to_openai_chat_error_bodies() {
    let cases = [
        (
            "openai:chat",
            data_line(json!({
                "error": {
                    "message": "bad request",
                    "type": "invalid_request_error",
                    "code": "invalid_request",
                }
            })),
            "\"message\":\"bad request\"",
            "\"type\":\"invalid_request_error\"",
            "\"code\":\"invalid_request\"",
        ),
        (
            "claude:messages",
            data_line(json!({
                "type": "error",
                "error": {
                    "message": "slow down",
                    "type": "rate_limit_error",
                    "code": "rate_limit",
                }
            })),
            "\"message\":\"slow down\"",
            "\"type\":\"rate_limit_error\"",
            "\"code\":\"rate_limit\"",
        ),
        (
            "gemini:generate_content",
            data_line(json!({
                "error": {
                    "code": 429,
                    "message": "quota exceeded",
                    "status": "RESOURCE_EXHAUSTED",
                }
            })),
            "\"message\":\"quota exceeded\"",
            "\"type\":\"rate_limit_error\"",
            "\"code\":\"429\"",
        ),
    ];

    for (provider_api_format, line, message, err_type, code) in cases {
        let report_context = report_context(provider_api_format, "openai:chat");
        let mut matrix = StreamingStandardFormatMatrix::default();
        let output = matrix
            .transform_line(&report_context, line)
            .expect("error should convert");
        let sse = String::from_utf8(output).expect("sse should be utf8");

        assert!(sse.starts_with("data: {\"error\":"));
        assert!(!sse.contains("event: "));
        assert!(sse.contains(message));
        assert!(sse.contains(err_type));
        assert!(sse.contains(code));
        assert!(matrix
            .finish(&report_context)
            .expect("finish should succeed")
            .is_empty());
    }
}

#[test]
fn transforms_provider_errors_to_claude_error_events() {
    let cases = [
        (
            "openai:chat",
            data_line(json!({
                "error": {
                    "message": "bad request",
                    "type": "invalid_request_error",
                    "code": "invalid_request",
                }
            })),
            "\"message\":\"bad request\"",
            "\"type\":\"invalid_request_error\"",
            "\"code\":\"invalid_request\"",
        ),
        (
            "claude:messages",
            data_line(json!({
                "type": "error",
                "error": {
                    "message": "slow down",
                    "type": "rate_limit_error",
                    "code": "rate_limit",
                }
            })),
            "\"message\":\"slow down\"",
            "\"type\":\"rate_limit_error\"",
            "\"code\":\"rate_limit\"",
        ),
        (
            "gemini:generate_content",
            data_line(json!({
                "error": {
                    "code": 429,
                    "message": "quota exceeded",
                    "status": "RESOURCE_EXHAUSTED",
                }
            })),
            "\"message\":\"quota exceeded\"",
            "\"type\":\"rate_limit_error\"",
            "\"code\":\"429\"",
        ),
    ];

    for (provider_api_format, line, message, err_type, code) in cases {
        let report_context = report_context(provider_api_format, "claude:messages");
        let mut matrix = StreamingStandardFormatMatrix::default();
        let output = matrix
            .transform_line(&report_context, line)
            .expect("error should convert");
        let sse = String::from_utf8(output).expect("sse should be utf8");

        assert!(sse.starts_with("event: error\n"));
        assert!(sse.contains("data: {"));
        assert!(sse.contains("\"type\":\"error\""));
        assert!(sse.contains("\"error\":{"));
        assert!(sse.contains(message));
        assert!(sse.contains(err_type));
        assert!(sse.contains(code));
        assert!(matrix
            .finish(&report_context)
            .expect("finish should succeed")
            .is_empty());
    }
}

#[test]
fn transforms_provider_errors_to_gemini_error_bodies() {
    let cases = [
        (
            "openai:chat",
            data_line(json!({
                "error": {
                    "message": "bad request",
                    "type": "invalid_request_error",
                    "code": "invalid_request",
                }
            })),
            "\"message\":\"bad request\"",
            "\"code\":400",
            "\"status\":\"INVALID_ARGUMENT\"",
        ),
        (
            "claude:messages",
            data_line(json!({
                "type": "error",
                "error": {
                    "message": "slow down",
                    "type": "rate_limit_error",
                    "code": "rate_limit",
                }
            })),
            "\"message\":\"slow down\"",
            "\"code\":429",
            "\"status\":\"RESOURCE_EXHAUSTED\"",
        ),
        (
            "gemini:generate_content",
            data_line(json!({
                "error": {
                    "code": 429,
                    "message": "quota exceeded",
                    "status": "RESOURCE_EXHAUSTED",
                }
            })),
            "\"message\":\"quota exceeded\"",
            "\"code\":429",
            "\"status\":\"RESOURCE_EXHAUSTED\"",
        ),
    ];

    for (provider_api_format, line, message, code, status) in cases {
        let report_context = report_context(provider_api_format, "gemini:generate_content");
        let mut matrix = StreamingStandardFormatMatrix::default();
        let output = matrix
            .transform_line(&report_context, line)
            .expect("error should convert");
        let sse = String::from_utf8(output).expect("sse should be utf8");

        assert!(sse.starts_with("data: {\"error\":"));
        assert!(!sse.contains("event: "));
        assert!(sse.contains(message));
        assert!(sse.contains(code));
        assert!(sse.contains(status));
        assert!(matrix
            .finish(&report_context)
            .expect("finish should succeed")
            .is_empty());
    }
}

#[test]
fn transforms_provider_errors_to_openai_responses_failed_events() {
    let cases = [
        (
            "openai:chat",
            data_line(json!({
                "error": {
                    "message": "bad request",
                    "type": "invalid_request_error",
                    "code": "invalid_request",
                }
            })),
            "\"message\":\"bad request\"",
            "\"type\":\"invalid_request_error\"",
            "\"code\":\"invalid_request\"",
        ),
        (
            "claude:messages",
            data_line(json!({
                "type": "error",
                "error": {
                    "message": "slow down",
                    "type": "rate_limit_error",
                    "code": "rate_limit",
                }
            })),
            "\"message\":\"slow down\"",
            "\"type\":\"rate_limit_error\"",
            "\"code\":\"rate_limit\"",
        ),
        (
            "gemini:generate_content",
            data_line(json!({
                "error": {
                    "code": 429,
                    "message": "quota exceeded",
                    "status": "RESOURCE_EXHAUSTED",
                }
            })),
            "\"message\":\"quota exceeded\"",
            "\"type\":\"rate_limit_error\"",
            "\"code\":\"429\"",
        ),
    ];

    for (provider_api_format, line, message, err_type, code) in cases {
        let report_context = report_context(provider_api_format, "openai:responses");
        let mut matrix = StreamingStandardFormatMatrix::default();
        let output = matrix
            .transform_line(&report_context, line)
            .expect("error should convert");
        let sse = String::from_utf8(output).expect("sse should be utf8");

        assert!(sse.starts_with("event: response.failed\n"));
        assert!(sse.contains("\"sequence_number\":1"));
        assert!(sse.contains(message));
        assert!(sse.contains(err_type));
        assert!(sse.contains(code));
        assert!(matrix
            .finish(&report_context)
            .expect("finish should succeed")
            .is_empty());
    }
}

#[test]
fn transforms_unknown_provider_stream_events_to_visible_client_errors() {
    let cases = [
        (
            "openai:chat",
            "data: {\"error\":",
            "\"code\":\"unsupported_stream_event\"",
        ),
        (
            "openai:responses",
            "event: response.failed\n",
            "\"code\":\"unsupported_stream_event\"",
        ),
        (
            "claude:messages",
            "event: error\n",
            "\"code\":\"unsupported_stream_event\"",
        ),
        (
            "gemini:generate_content",
            "data: {\"error\":",
            "\"status\":\"INTERNAL\"",
        ),
    ];

    for (client_api_format, prefix, marker) in cases {
        let mut report_context = strict_report_context("openai:responses", client_api_format);
        report_context["provider_stream_event_api_format"] = json!("openai:responses");
        let mut matrix = StreamingStandardFormatMatrix::default();
        let output = matrix
            .transform_line(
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
            .expect("unknown provider event should fail closed visibly");
        let sse = String::from_utf8(output).expect("sse should be utf8");

        assert!(sse.contains(prefix), "{client_api_format}: {sse}");
        assert!(
            sse.contains("Unsupported provider stream event cannot be converted losslessly"),
            "{client_api_format}: {sse}"
        );
        assert!(
            sse.contains("field $.type = \\\"response.future.delta\\\""),
            "{sse}"
        );
        assert!(sse.contains(marker), "{client_api_format}: {sse}");
        assert!(matrix
            .finish(&report_context)
            .expect("finish should succeed")
            .is_empty());
        assert!(matrix
            .transform_line(
                &report_context,
                data_line(json!({
                    "type": "response.output_text.delta",
                    "response_id": "resp_unknown_123",
                    "output_index": 0,
                    "content_index": 0,
                    "delta": "after",
                })),
            )
            .expect("terminated matrix should ignore later lines")
            .is_empty());
    }
}

#[test]
fn terminal_observer_treats_claude_error_finish_reason_as_upstream_failure() {
    for upstream_message in [None, Some("Provider temporarily overloaded")] {
        let context = report_context("claude:messages", "claude:messages");
        let mut observer = StreamingStandardTerminalObserver::default();
        observer
            .push_line(
                &context,
                data_line(json!({
                    "type": "message_start",
                    "message": {
                        "id": "msg_error_finish",
                        "model": "claude-sonnet-4-5",
                        "usage": {
                            "input_tokens": 22,
                            "cache_read_input_tokens": 7,
                            "cache_creation_input_tokens": 3,
                            "cache_creation": { "ephemeral_5m_input_tokens": 3 }
                        }
                    }
                })),
            )
            .expect("message start should be observed");
        if let Some(message) = upstream_message {
            observer
                .push_line(
                    &context,
                    data_line(json!({
                        "type": "error",
                        "error": { "type": "overloaded_error", "message": message }
                    })),
                )
                .expect("upstream error should be observed");
        }
        observer
            .push_line(
                &context,
                data_line(json!({
                    "type": "message_delta",
                    "delta": { "stop_reason": "error" },
                    "usage": { "output_tokens": 5 }
                })),
            )
            .expect("error finish reason should be observed");
        let summary = observer
            .finish(&context)
            .expect("terminal observation should finish")
            .expect("failed stream should have a summary");

        assert!(summary.observed_finish);
        assert_eq!(summary.finish_reason.as_deref(), Some("error"));
        assert_eq!(
            summary.parser_error.as_deref(),
            Some(upstream_message.unwrap_or("Upstream stream ended with finish reason: error"))
        );
        let usage = summary
            .standardized_usage
            .expect("usage should be retained");
        assert_eq!(usage.input_tokens, 22);
        assert_eq!(usage.output_tokens, 5);
        assert_eq!(usage.cache_read_tokens, 7);
        assert_eq!(usage.cache_creation_tokens, 3);
        assert_eq!(usage.cache_creation_ephemeral_5m_tokens, 3);
    }
}

#[test]
fn transforms_claude_error_finish_reason_to_terminal_errors() {
    let cases = [
        (
            "openai:chat",
            "data: {\"error\":",
            "\"code\":\"stream_terminal_error\"",
        ),
        (
            "openai:responses",
            "event: response.failed\n",
            "\"code\":\"stream_terminal_error\"",
        ),
        (
            "claude:messages",
            "event: error\n",
            "\"code\":\"stream_terminal_error\"",
        ),
        (
            "gemini:generate_content",
            "data: {\"error\":",
            "\"status\":\"INTERNAL\"",
        ),
    ];
    for (client_api_format, prefix, marker) in cases {
        let context = report_context("claude:messages", client_api_format);
        let mut matrix = StreamingStandardFormatMatrix::default();
        let mut output = matrix
            .transform_line(
                &context,
                data_line(json!({
                    "type": "content_block_delta",
                    "index": 0,
                    "delta": { "type": "text_delta", "text": "Partial answer" }
                })),
            )
            .expect("partial response should be emitted");
        output.extend(
            matrix
                .transform_line(
                    &context,
                    data_line(json!({
                        "type": "message_delta",
                        "delta": { "stop_reason": "error" },
                        "usage": { "output_tokens": 5 }
                    })),
                )
                .expect("error finish reason should emit a terminal error"),
        );
        let sse = String::from_utf8(output).expect("sse should be utf8");

        assert!(sse.contains("Partial answer"), "{client_api_format}: {sse}");
        assert!(sse.contains(prefix), "{client_api_format}: {sse}");
        assert!(sse.contains(marker), "{client_api_format}: {sse}");
        assert!(
            sse.contains("Upstream stream ended with finish reason: error"),
            "{client_api_format}: {sse}"
        );
        assert!(
            !sse.contains("unsupported_finish_reason"),
            "{client_api_format}: {sse}"
        );
        assert!(
            !sse.contains("response.completed"),
            "{client_api_format}: {sse}"
        );
        assert!(
            !sse.contains("\"stop_reason\":\"end_turn\""),
            "{client_api_format}: {sse}"
        );
        assert!(
            !sse.contains("\"finish_reason\":\"stop\""),
            "{client_api_format}: {sse}"
        );
        assert!(matrix
            .transform_line(
                &context,
                data_line(json!({
                    "type": "message_delta",
                    "delta": { "stop_reason": "end_turn" }
                }))
            )
            .expect("events after the error should be ignored")
            .is_empty());
        assert!(matrix
            .finish(&context)
            .expect("failed matrix should stay terminated")
            .is_empty());
    }
}

#[test]
fn transforms_unknown_stream_finish_reasons_to_visible_client_errors() {
    let cases = [
        (
            "openai:chat",
            "data: {\"error\":",
            "\"code\":\"unsupported_finish_reason\"",
        ),
        (
            "openai:responses",
            "event: response.failed\n",
            "\"code\":\"unsupported_finish_reason\"",
        ),
        (
            "claude:messages",
            "event: error\n",
            "\"code\":\"unsupported_finish_reason\"",
        ),
        (
            "gemini:generate_content",
            "data: {\"error\":",
            "\"status\":\"INTERNAL\"",
        ),
    ];

    for (client_api_format, prefix, marker) in cases {
        let report_context = strict_report_context("openai:chat", client_api_format);
        let mut matrix = StreamingStandardFormatMatrix::default();
        let output = matrix
            .transform_line(
                &report_context,
                data_line(json!({
                    "id": "chatcmpl_unknown_finish",
                    "object": "chat.completion.chunk",
                    "model": "gpt-5.4",
                    "choices": [{
                        "index": 0,
                        "delta": {},
                        "finish_reason": "future_reason"
                    }],
                    "usage": {
                        "prompt_tokens": 1,
                        "completion_tokens": 2,
                        "total_tokens": 3
                    }
                })),
            )
            .expect("unknown finish reason should fail closed visibly");
        let sse = String::from_utf8(output).expect("sse should be utf8");

        assert!(sse.contains(prefix), "{client_api_format}: {sse}");
        assert!(
            sse.contains("Unsupported provider stream finish reason"),
            "{client_api_format}: {sse}"
        );
        assert!(
            sse.contains("field $.finish_reason = \\\"future_reason\\\""),
            "{client_api_format}: {sse}"
        );
        assert!(sse.contains("future_reason"), "{client_api_format}: {sse}");
        assert!(sse.contains(marker), "{client_api_format}: {sse}");
        assert!(matrix
            .finish(&report_context)
            .expect("finish should succeed")
            .is_empty());
    }
}

#[test]
fn transforms_unmappable_gemini_stream_finish_reasons_to_visible_client_errors() {
    let cases = [
        (
            "openai:chat",
            "data: {\"error\":",
            "\"code\":\"unsupported_finish_reason\"",
        ),
        (
            "openai:responses",
            "event: response.failed\n",
            "\"code\":\"unsupported_finish_reason\"",
        ),
        (
            "claude:messages",
            "event: error\n",
            "\"code\":\"unsupported_finish_reason\"",
        ),
        (
            "gemini:generate_content",
            "data: {\"error\":",
            "\"status\":\"INTERNAL\"",
        ),
    ];

    for (client_api_format, prefix, marker) in cases {
        let report_context = strict_report_context("gemini:generate_content", client_api_format);
        let mut matrix = StreamingStandardFormatMatrix::default();
        let output = matrix
            .transform_line(
                &report_context,
                data_line(json!({
                    "responseId": "gemini_unmappable_finish",
                    "modelVersion": "gemini-2.5-pro",
                    "candidates": [{
                        "index": 0,
                        "content": {
                            "role": "model",
                            "parts": [{"text": "partial"}]
                        },
                        "finishReason": "OTHER"
                    }],
                    "usageMetadata": {
                        "promptTokenCount": 1,
                        "candidatesTokenCount": 2,
                        "totalTokenCount": 3
                    }
                })),
            )
            .expect("unmappable Gemini finish reason should fail closed visibly");
        let sse = String::from_utf8(output).expect("sse should be utf8");

        assert!(sse.contains(prefix), "{client_api_format}: {sse}");
        assert!(
            sse.contains("Unsupported provider stream finish reason"),
            "{client_api_format}: {sse}"
        );
        assert!(
            sse.contains("field $.finish_reason = \\\"OTHER\\\""),
            "{client_api_format}: {sse}"
        );
        assert!(sse.contains("OTHER"), "{client_api_format}: {sse}");
        assert!(sse.contains(marker), "{client_api_format}: {sse}");
        assert!(matrix
            .finish(&report_context)
            .expect("finish should succeed")
            .is_empty());
    }
}

#[test]
fn transforms_unknown_claude_stream_stop_reasons_to_visible_client_errors() {
    let cases = [
        (
            "openai:chat",
            "data: {\"error\":",
            "\"code\":\"unsupported_finish_reason\"",
        ),
        (
            "openai:responses",
            "event: response.failed\n",
            "\"code\":\"unsupported_finish_reason\"",
        ),
        (
            "claude:messages",
            "event: error\n",
            "\"code\":\"unsupported_finish_reason\"",
        ),
        (
            "gemini:generate_content",
            "data: {\"error\":",
            "\"status\":\"INTERNAL\"",
        ),
    ];

    for (client_api_format, prefix, marker) in cases {
        let report_context = strict_report_context("claude:messages", client_api_format);
        let mut matrix = StreamingStandardFormatMatrix::default();
        let output = matrix
            .transform_line(
                &report_context,
                data_line(json!({
                    "type": "message_delta",
                    "delta": {
                        "stop_reason": "future_reason"
                    },
                    "usage": {
                        "input_tokens": 1,
                        "output_tokens": 2
                    }
                })),
            )
            .expect("unknown Claude stop reason should fail closed visibly");
        let sse = String::from_utf8(output).expect("sse should be utf8");

        assert!(sse.contains(prefix), "{client_api_format}: {sse}");
        assert!(
            sse.contains("Unsupported provider stream finish reason"),
            "{client_api_format}: {sse}"
        );
        assert!(sse.contains("future_reason"), "{client_api_format}: {sse}");
        assert!(sse.contains(marker), "{client_api_format}: {sse}");
        assert!(matrix
            .finish(&report_context)
            .expect("finish should succeed")
            .is_empty());
    }
}
