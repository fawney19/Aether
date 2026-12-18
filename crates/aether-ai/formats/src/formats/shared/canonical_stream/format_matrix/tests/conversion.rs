use super::*;

#[test]
fn event_only_stream_types_convert_across_standard_formats() {
    let responses_payload = json!({
        "response": {
            "id": "resp_event_only_123",
            "model": "gpt-5.4",
            "status": "in_progress",
            "output": [],
        },
    });

    let mut claude_matrix = StreamingStandardFormatMatrix::default();
    let claude_context = report_context("openai:responses", "claude:messages");
    assert!(claude_matrix
        .transform_line(&claude_context, event_only_line("response.created"))
        .expect("event should parse")
        .is_empty());
    let claude_output = claude_matrix
        .transform_line(&claude_context, data_line(responses_payload))
        .expect("response.created should convert to Claude");
    assert!(String::from_utf8_lossy(&claude_output).contains("event: message_start"));

    let mut gemini_matrix = StreamingStandardFormatMatrix::default();
    let gemini_context = report_context("openai:responses", "gemini:generate_content");
    gemini_matrix
        .transform_line(
            &gemini_context,
            event_only_line("response.output_text.delta"),
        )
        .expect("event should parse");
    let gemini_output = gemini_matrix
        .transform_line(
            &gemini_context,
            data_line(json!({
                "response_id": "resp_event_only_123",
                "delta": "hello",
            })),
        )
        .expect("text delta should convert to Gemini");
    assert!(String::from_utf8_lossy(&gemini_output).contains("\"text\":\"hello\""));

    let mut chat_matrix = StreamingStandardFormatMatrix::default();
    let chat_context = report_context("claude:messages", "openai:chat");
    chat_matrix
        .transform_line(&chat_context, event_only_line("message_start"))
        .expect("event should parse");
    let chat_output = chat_matrix
        .transform_line(
            &chat_context,
            data_line(json!({
                "message": {
                    "id": "msg_event_only_123",
                    "model": "claude-sonnet-4-5",
                },
            })),
        )
        .expect("message_start should convert to Chat");
    assert!(String::from_utf8_lossy(&chat_output).contains("\"delta\":{\"role\":\"assistant\"}"));
}

#[test]
fn transforms_openai_responses_text_snapshot_deltas_to_openai_chat_without_duplicates() {
    let report_context = report_context("openai:responses", "openai:chat");
    let mut matrix = StreamingStandardFormatMatrix::default();
    let mut output = Vec::new();

    for line in [
        data_line(json!({
            "type": "response.output_text.delta",
            "response_id": "resp_snapshot_delta",
            "output_index": 0,
            "content_index": 0,
            "delta": {
                "text": "Hello",
            }
        })),
        data_line(json!({
            "type": "response.output_text.delta",
            "response_id": "resp_snapshot_delta",
            "output_index": 0,
            "content_index": 0,
            "delta": {
                "text": "Hello world",
            }
        })),
        data_line(json!({
            "type": "response.output_text.done",
            "response_id": "resp_snapshot_delta",
            "output_index": 0,
            "content_index": 0,
            "text": "Hello world",
        })),
        data_line(json!({
            "type": "response.completed",
            "response": {
                "id": "resp_snapshot_delta",
                "object": "response",
                "model": "gpt-5.4",
                "status": "completed",
                "output": [{
                    "type": "message",
                    "id": "msg_snapshot_delta",
                    "role": "assistant",
                    "status": "completed",
                    "content": [{
                        "type": "output_text",
                        "text": "Hello world",
                        "annotations": [],
                    }]
                }],
            }
        })),
    ] {
        output.extend(
            matrix
                .transform_line(&report_context, line)
                .expect("responses stream line should convert"),
        );
    }

    let sse = String::from_utf8(output).expect("sse should be utf8");
    let content = sse
        .lines()
        .filter_map(|line| line.strip_prefix("data: "))
        .filter_map(|payload| serde_json::from_str::<Value>(payload).ok())
        .filter_map(|value| {
            value
                .pointer("/choices/0/delta/content")
                .and_then(Value::as_str)
                .map(ToOwned::to_owned)
        })
        .collect::<String>();

    assert_eq!(content, "Hello world");
    assert!(!sse.contains("HelloHello"));
}

#[test]
fn ignores_openai_responses_keepalive_events_for_chat_clients() {
    let report_context = report_context("openai:responses", "openai:chat");
    let mut matrix = StreamingStandardFormatMatrix::default();
    let mut output = Vec::new();

    let keepalive = matrix
        .transform_line(
            &report_context,
            data_line(json!({
                "type": "keepalive",
                "sequence_number": 1,
            })),
        )
        .expect("keepalive should be ignored");
    assert!(keepalive.is_empty());

    let ping = matrix
        .transform_line(
            &report_context,
            data_line(json!({
                "type": "ping",
                "cost": "0",
            })),
        )
        .expect("provider ping should be ignored");
    assert!(ping.is_empty());

    for line in [
        data_line(json!({
            "type": "response.output_text.delta",
            "response_id": "resp_keepalive_123",
            "output_index": 0,
            "content_index": 0,
            "delta": "pong",
        })),
        data_line(json!({
            "type": "response.completed",
            "response": {
                "id": "resp_keepalive_123",
                "object": "response",
                "model": "gpt-5.4",
                "status": "completed",
                "output": [],
            },
        })),
    ] {
        output.extend(
            matrix
                .transform_line(&report_context, line)
                .expect("keepalive and text should convert"),
        );
    }

    let sse = String::from_utf8(output).expect("sse should be utf8");
    assert!(!sse.contains("Unsupported provider stream event"), "{sse}");
    assert!(!sse.contains("unsupported_stream_event"), "{sse}");
    assert!(sse.contains("pong"), "{sse}");
    assert!(sse.contains("chat.completion.chunk"), "{sse}");
}

#[test]
fn ignores_openai_responses_keepalive_events_for_responses_clients() {
    let mut report_context = report_context("openai:chat", "openai:responses");
    report_context["provider_stream_event_api_format"] = json!("openai:responses");
    let mut matrix = StreamingStandardFormatMatrix::default();
    let mut output = Vec::new();

    let keepalive = matrix
        .transform_line(
            &report_context,
            data_line(json!({
                "type": "keepalive",
                "sequence_number": 1,
            })),
        )
        .expect("keepalive should be ignored");
    assert!(keepalive.is_empty());

    for line in [
        data_line(json!({
            "type": "response.output_text.delta",
            "response_id": "resp_keepalive_456",
            "output_index": 0,
            "content_index": 0,
            "delta": "pong",
        })),
        data_line(json!({
            "type": "response.completed",
            "response": {
                "id": "resp_keepalive_456",
                "object": "response",
                "model": "gpt-5.4",
                "status": "completed",
                "output": [],
            },
        })),
    ] {
        output.extend(
            matrix
                .transform_line(&report_context, line)
                .expect("keepalive and text should convert"),
        );
    }

    let sse = String::from_utf8(output).expect("sse should be utf8");
    assert!(!sse.contains("Unsupported provider stream event"), "{sse}");
    assert!(!sse.contains("unsupported_stream_event"), "{sse}");
    assert!(sse.contains("pong"), "{sse}");
    assert!(sse.contains("event: response.output_text.delta"), "{sse}");
}

#[test]
fn permissive_stream_keeps_known_output_after_unknown_event_and_native_item() {
    let ctx = report_context("openai:responses", "claude:messages");
    let mut matrix = StreamingStandardFormatMatrix::default();
    let mut out = Vec::new();
    for event in [
        json!({"type":"response.future.delta", "payload":"vendor-private"}),
        json!({"type":"response.output_item.done","item":{"type":"compaction","encrypted_content":"opaque"}}),
        json!({"type":"response.output_text.delta","response_id":"r","output_index":0,"content_index":0,"delta":"hello"}),
        json!({"type":"response.completed","response":{"id":"r","status":"completed"}}),
    ] {
        out.extend(matrix.transform_line(&ctx, data_line(event)).unwrap());
    }
    out.extend(matrix.finish(&ctx).unwrap());
    let output = String::from_utf8(out).unwrap();
    assert!(
        output.contains("hello") && output.contains("event: message_stop"),
        "{output}"
    );
    assert!(
        !output.contains("event: error") && !output.contains("opaque"),
        "{output}"
    );
}

#[test]
fn permissive_stream_maps_unrecognized_stop_and_observes_original_reason() {
    let ctx = report_context("openai:chat", "claude:messages");
    let line = data_line(json!({
        "id":"c", "choices":[{"delta":{"content":"ok"},"finish_reason":"vendor_done"}],
        "usage":{"prompt_tokens":1,"completion_tokens":1}
    }));
    let mut matrix = StreamingStandardFormatMatrix::default();
    let mut output = matrix.transform_line(&ctx, line.clone()).unwrap();
    output.extend(matrix.finish(&ctx).unwrap());
    let output = String::from_utf8(output).unwrap();
    assert!(output.contains("\"stop_reason\":\"end_turn\""), "{output}");
    let mut observer = StreamingStandardTerminalObserver::default();
    observer.push_line(&ctx, line).unwrap();
    let summary = observer.finish(&ctx).unwrap().unwrap();
    assert_eq!(summary.finish_reason.as_deref(), Some("vendor_done"));
    assert!(summary.parser_error.is_none());
}

#[test]
fn responses_compaction_output_is_lossless_within_family_and_rejected_cross_format() {
    let compaction_event = json!({
        "type": "response.output_item.done",
        "item": {
            "type": "compaction",
            "encrypted_content": "ENCRYPTED_CONTEXT_COMPACTION_SUMMARY"
        }
    });

    let mut responses_matrix = StreamingStandardFormatMatrix::default();
    let responses_context = report_context("openai:responses", "openai:responses");
    let mut responses_output = responses_matrix
        .transform_line(&responses_context, data_line(compaction_event.clone()))
        .expect("same-family compaction output should convert");
    responses_output.extend(
        responses_matrix
            .transform_line(
                &responses_context,
                data_line(json!({
                    "type": "response.completed",
                    "response": {
                        "id": "resp-compact",
                        "model": "gpt-5.6-sol",
                        "usage": {
                            "input_tokens": 0,
                            "output_tokens": 0,
                            "total_tokens": 0
                        }
                    }
                })),
            )
            .expect("terminal response should convert"),
    );
    let responses_sse = String::from_utf8(responses_output).expect("valid Responses SSE");
    assert!(responses_sse.contains("event: response.output_item.done\n"));
    assert!(responses_sse.contains("\"type\":\"compaction\""));
    assert!(!responses_sse.contains("\"output_index\""));
    assert!(responses_sse.contains("event: response.completed\n"));

    for client_api_format in ["openai:chat", "claude:messages", "gemini:generate_content"] {
        let mut matrix = StreamingStandardFormatMatrix::default();
        let context = strict_report_context("openai:responses", client_api_format);
        let output = matrix
            .transform_line(&context, data_line(compaction_event.clone()))
            .expect("cross-format rejection should be encoded for the client");
        let sse = String::from_utf8(output).expect("valid error SSE");
        assert!(
            sse.contains("Unsupported provider stream event cannot be converted losslessly")
                && sse.contains("compaction"),
            "{client_api_format}: {sse}"
        );
        if client_api_format == "gemini:generate_content" {
            assert!(sse.contains("\"status\":\"INTERNAL\""), "{sse}");
        } else {
            assert!(sse.contains("unsupported_stream_event"), "{sse}");
        }
    }
}

#[test]
fn transforms_openai_responses_known_sidecar_events_without_unsupported_errors() {
    let report_context = report_context("openai:responses", "claude:messages");
    let mut matrix = StreamingStandardFormatMatrix::default();
    let mut output = Vec::new();

    for line in [
        data_line(json!({
            "type": "response.created",
            "response": {
                "id": "resp_sidecar_123",
                "model": "gpt-5.4",
                "status": "in_progress",
                "output": [],
            },
        })),
        data_line(json!({
            "type": "response.output_item.added",
            "response_id": "resp_sidecar_123",
            "output_index": 0,
            "item": {
                "type": "web_search_call",
                "id": "ws_123",
                "status": "in_progress",
                "action": {"type": "search", "query": "aether format conversion"},
            },
        })),
        data_line(json!({
            "type": "response.web_search_call.searching",
            "item_id": "ws_123",
            "output_index": 0,
        })),
        data_line(json!({
            "type": "response.metadata",
            "response_id": "resp_sidecar_123",
            "sequence_number": 4,
            "metadata": {
                "candidate_id": "provider-a",
            },
        })),
        data_line(json!({
            "type": "response.output_text.annotation.added",
            "response_id": "resp_sidecar_123",
            "output_index": 1,
            "content_index": 0,
            "annotation_index": 0,
            "annotation": {"type": "url_citation", "url": "https://example.invalid"},
        })),
        data_line(json!({
            "type": "response.output_text.delta",
            "response_id": "resp_sidecar_123",
            "output_index": 1,
            "content_index": 0,
            "delta": "sidecar ok",
        })),
        data_line(json!({
            "type": "response.completed",
            "response": {
                "id": "resp_sidecar_123",
                "object": "response",
                "model": "gpt-5.4",
                "status": "completed",
                "output": [],
                "usage": {
                    "input_tokens": 1,
                    "output_tokens": 2,
                    "total_tokens": 3,
                },
            },
        })),
    ] {
        output.extend(
            matrix
                .transform_line(&report_context, line)
                .expect("known responses sidecar event should convert or be ignored"),
        );
    }

    let sse = String::from_utf8(output).expect("sse should be utf8");
    assert!(!sse.contains("unsupported_stream_event"), "{sse}");
    assert!(!sse.contains("Unsupported provider stream event"), "{sse}");
    assert!(sse.contains("sidecar ok"), "{sse}");
    assert!(sse.contains("event: message_stop"), "{sse}");
}

#[test]
fn rewrites_gemini_inline_image_streams_to_claude_image_blocks() {
    let report_context = report_context("gemini:generate_content", "claude:messages");
    let mut matrix = StreamingStandardFormatMatrix::default();
    let output = matrix
        .transform_line(
            &report_context,
            data_line(json!({
                "responseId": "resp_media_123",
                "modelVersion": "gemini-2.5-pro",
                "candidates": [{
                    "index": 0,
                    "content": {
                        "parts": [
                            { "inlineData": { "mimeType": "image/png", "data": "iVBORw0KGgo=" } }
                        ]
                    }
                }]
            })),
        )
        .expect("image chunk should rewrite");
    let sse = String::from_utf8(output).expect("sse should be utf8");

    assert!(sse.contains("event: message_start"));
    assert!(sse.contains("\"type\":\"image\""));
    assert!(sse.contains("\"media_type\":\"image/png\""));
    assert!(sse.contains("\"data\":\"iVBORw0KGgo=\""));
}

#[test]
fn rewrites_claude_image_blocks_to_gemini_inline_image_streams() {
    let report_context = report_context("claude:messages", "gemini:generate_content");
    let mut matrix = StreamingStandardFormatMatrix::default();
    let output = matrix
        .transform_line(
            &report_context,
            data_line(json!({
                "type": "content_block_start",
                "index": 0,
                "content_block": {
                    "type": "image",
                    "source": {
                        "type": "base64",
                        "media_type": "image/png",
                        "data": "iVBORw0KGgo="
                    }
                }
            })),
        )
        .expect("image chunk should rewrite");
    let sse = String::from_utf8(output).expect("sse should be utf8");

    assert!(sse.contains("\"inlineData\":{\"mimeType\":\"image/png\",\"data\":\"iVBORw0KGgo=\"}"));
}
