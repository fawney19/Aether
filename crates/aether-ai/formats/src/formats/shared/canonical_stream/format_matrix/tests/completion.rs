use super::*;

#[test]
fn upstream_eof_requires_a_wire_terminal_only_on_identified_routes() {
    let chat = json!({"choices":[{"index":0,"delta":{"content":"partial"}}]});
    let gemini = json!({"candidates":[{"content":{"parts":[{"text":"partial"}]}}]});
    for (source, url, chunk, missing) in [
        (
            "openai:chat",
            "https://api.openai.com/v1/chat/completions",
            chat.clone(),
            true,
        ),
        (
            "openai:chat",
            "https://generativelanguage.googleapis.com/v1beta/openai/chat/completions",
            chat.clone(),
            true,
        ),
        (
            "openai:chat",
            "https://proxy.example/v1/chat/completions",
            chat,
            false,
        ),
        (
            "gemini:generate_content",
            "https://us-central1-aiplatform.googleapis.com/v1",
            gemini.clone(),
            true,
        ),
        (
            "gemini:generate_content",
            "https://proxy.example/v1",
            gemini,
            false,
        ),
        (
            "claude:messages",
            "https://api.anthropic.com/v1/messages",
            json!({"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"partial"}}),
            true,
        ),
        (
            "openai:responses",
            "https://proxy.example/v1/responses",
            json!({"type":"response.output_text.delta","delta":"partial"}),
            true,
        ),
    ] {
        let mut ctx = report_context(source, "claude:messages");
        ctx["upstream_url"] = json!(url);
        let mut matrix = StreamingStandardFormatMatrix::default();
        let mut observer = StreamingStandardTerminalObserver::default();
        matrix
            .transform_line(&ctx, data_line(chunk.clone()))
            .unwrap();
        observer.push_line(&ctx, data_line(chunk)).unwrap();
        let tail = String::from_utf8(matrix.finish(&ctx).unwrap()).unwrap();
        assert_eq!(
            tail.contains("event: error"),
            missing,
            "{source} {url}: {tail}"
        );
        assert_eq!(
            tail.contains("event: message_stop"),
            !missing,
            "{source} {url}: {tail}"
        );
        let summary = observer.finish(&ctx).unwrap().unwrap();
        assert_eq!(summary.parser_error.is_some(), missing, "{source} {url}");
        assert_eq!(summary.observed_finish, !missing, "{source} {url}");
    }
}

#[test]
fn chat_done_marker_allows_the_existing_successful_flush() {
    let mut ctx = report_context("openai:chat", "claude:messages");
    ctx["upstream_url"] = json!("https://api.openai.com/v1/chat/completions");
    let mut matrix = StreamingStandardFormatMatrix::default();
    matrix
        .transform_line(
            &ctx,
            data_line(json!({"choices":[{"delta":{"content":"whole"}}]})),
        )
        .unwrap();
    let before_done = matrix
        .transform_line(
            &ctx,
            data_line(json!({"usage":{"completion_tokens":6,"prompt_tokens":2}})),
        )
        .unwrap();
    assert!(!String::from_utf8(before_done)
        .unwrap()
        .contains("message_stop"));
    let mut end = matrix
        .transform_line(&ctx, b"data: [DONE]\r\n".to_vec())
        .unwrap();
    end.extend(matrix.finish(&ctx).unwrap());
    let tail = String::from_utf8(end).unwrap();
    assert!(tail.contains("event: message_stop"), "{tail}");
    assert!(tail.contains("\"output_tokens\":6"), "{tail}");
}

#[test]
fn transforms_openai_responses_incomplete_max_tokens_as_normal_finish() {
    let report_context = report_context("openai:responses", "claude:messages");
    let mut matrix = StreamingStandardFormatMatrix::default();
    let output = matrix
        .transform_line(
            &report_context,
            data_line(json!({
                "type": "response.incomplete",
                "response": {
                    "id": "resp_incomplete_123",
                    "object": "response",
                    "model": "gpt-5.4",
                    "status": "incomplete",
                    "incomplete_details": {
                        "reason": "max_output_tokens",
                    },
                    "output": [{
                        "type": "message",
                        "id": "msg_incomplete_123",
                        "role": "assistant",
                        "status": "incomplete",
                        "content": [{
                            "type": "output_text",
                            "text": "partial answer",
                        }],
                    }],
                    "usage": {
                        "input_tokens": 10,
                        "output_tokens": 20,
                        "total_tokens": 30,
                    },
                },
            })),
        )
        .expect("incomplete max token response should convert as length finish");

    let sse = String::from_utf8(output).expect("sse should be utf8");
    assert!(!sse.contains("Response incomplete"), "{sse}");
    assert!(!sse.contains("unsupported_stream_event"), "{sse}");
    assert!(sse.contains("partial answer"), "{sse}");
    assert!(sse.contains("\"stop_reason\":\"max_tokens\""), "{sse}");
    assert!(matrix
        .finish(&report_context)
        .expect("finish should be terminated")
        .is_empty());
}

#[test]
fn openai_responses_client_emits_incomplete_for_length_finish_reason() {
    let report_context = report_context("openai:chat", "openai:responses");
    let mut matrix = StreamingStandardFormatMatrix::default();
    let output = matrix
        .transform_line(
            &report_context,
            data_line(json!({
                "id": "chatcmpl_length_finish",
                "object": "chat.completion.chunk",
                "model": "gpt-5.4",
                "choices": [{
                    "index": 0,
                    "delta": {},
                    "finish_reason": "length"
                }],
                "usage": {
                    "prompt_tokens": 1,
                    "completion_tokens": 2,
                    "total_tokens": 3
                }
            })),
        )
        .expect("length finish reason should map to response.incomplete");
    let sse = String::from_utf8(output).expect("sse should be utf8");

    assert!(sse.contains("event: response.incomplete\n"));
    assert!(sse.contains("\"status\":\"incomplete\""));
    assert!(sse.contains("\"incomplete_details\":{\"reason\":\"max_output_tokens\"}"));
    assert!(!sse.contains("event: response.completed\n"));
}
