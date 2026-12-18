use super::*;

/// Gemini runs `googleSearch` inside Google, so a grounded streaming answer
/// carries its evidence as `groundingMetadata` on the final chunk and never
/// as a tool call. Each client family has to receive it in its own citation
/// shape, or the answer streams out unverifiable.
#[test]
fn streams_gemini_grounding_to_every_client_as_native_citations() {
    let text = "今天是 2026 年";
    let first = json!({
        "responseId": "resp_grounded",
        "modelVersion": "gemini-3.8-flash",
        "candidates": [{
            "index": 0,
            "content": {"role": "model", "parts": [{"text": text}]}
        }]
    });
    let last = json!({
        "responseId": "resp_grounded",
        "modelVersion": "gemini-3.8-flash",
        "candidates": [{
            "index": 0,
            "finishReason": "STOP",
            "content": {"role": "model", "parts": [{"text": text}]},
            "groundingMetadata": {
                "webSearchQueries": ["current UTC date"],
                "groundingChunks": [{
                    "web": {"uri": "https://time.gov/", "title": "time.gov"}
                }],
                "groundingSupports": [{
                    "segment": {"startIndex": 0, "endIndex": 15},
                    "groundingChunkIndices": [0]
                }]
            }
        }]
    });

    for (client_api_format, marker) in [
        ("openai:chat", "\"annotations\":[{\"type\":\"url_citation\""),
        (
            "openai:responses",
            "event: response.output_text.annotation.added\n",
        ),
        ("claude:messages", "\"type\":\"citations_delta\""),
    ] {
        let context = report_context("gemini:generate_content", client_api_format);
        let mut matrix = StreamingStandardFormatMatrix::default();
        let mut output = matrix
            .transform_line(&context, data_line(first.clone()))
            .expect("text chunk");
        output.extend(
            matrix
                .transform_line(&context, data_line(last.clone()))
                .expect("grounded chunk"),
        );
        output.extend(matrix.finish(&context).expect("finish"));
        let sse = String::from_utf8(output).expect("valid SSE");

        assert!(
            sse.contains(marker),
            "{client_api_format} missing citations: {sse}"
        );
        assert!(
            sse.contains("https://time.gov/"),
            "{client_api_format} missing source url: {sse}"
        );
    }
}

/// The citation frame is emitted once the answer is whole, so a provider
/// that closes the stream without a `finishReason` must still deliver it.
#[test]
fn streams_gemini_grounding_even_when_the_provider_never_sends_a_finish_reason() {
    let context = report_context("gemini:generate_content", "openai:chat");
    let mut matrix = StreamingStandardFormatMatrix::default();
    let mut output = matrix
        .transform_line(
            &context,
            data_line(json!({
                "responseId": "resp_grounded",
                "modelVersion": "gemini-3.8-flash",
                "candidates": [{
                    "index": 0,
                    "content": {"role": "model", "parts": [{"text": "grounded"}]},
                    "groundingMetadata": {
                        "groundingChunks": [{"web": {"uri": "https://time.gov/"}}]
                    }
                }]
            })),
        )
        .expect("grounded chunk");
    output.extend(matrix.finish(&context).expect("finish"));
    let sse = String::from_utf8(output).expect("valid SSE");

    assert!(
        sse.contains("url_citation") && sse.contains("https://time.gov/"),
        "{sse}"
    );
}

#[test]
fn streams_gemini_web_search_function_call_to_responses_function_call_for_function_tool() {
    let mut context = report_context("gemini:generate_content", "openai:responses");
    context["original_request_body"] = json!({
        "model": "gemini-3.8-flash",
        "tools": [{
            "type": "function",
            "name": "web_search",
            "parameters": {"type": "object", "properties": {"query": {"type": "string"}}}
        }]
    });
    let mut matrix = StreamingStandardFormatMatrix::default();
    let mut output = matrix
        .transform_line(
            &context,
            data_line(json!({
                "response": {
                    "responseId": "resp_ws_function",
                    "modelVersion": "gemini-3.8-flash",
                    "candidates": [{
                        "index": 0,
                        "content": {
                            "role": "model",
                            "parts": [{
                                "thoughtSignature": "signature",
                                "functionCall": {
                                    "name": "web_search",
                                    "args": {"query": "conpty newline"},
                                    "id": "call_109312"
                                }
                            }]
                        },
                        "finishReason": "STOP"
                    }]
                }
            })),
        )
        .expect("Gemini function call should transform");
    output.extend(matrix.finish(&context).expect("stream should finish"));

    let events = json_data_events(&output);
    let completed = events
        .iter()
        .find(|event| event["type"] == "response.completed")
        .expect("response should complete");
    let items = completed["response"]["output"]
        .as_array()
        .expect("completed response should carry output");
    assert!(
        items.iter().all(|item| item["type"] != "web_search_call"),
        "{items:?}"
    );
    let call = items
        .iter()
        .find(|item| item["type"] == "function_call")
        .expect("function tool call should stay a function_call");
    assert_eq!(call["name"], "web_search");
    assert_eq!(call["call_id"], "call_109312");
}

#[test]
fn terminal_observer_marks_malformed_gemini_function_call_as_failure() {
    let context = report_context("gemini:generate_content", "openai:responses");
    let mut observer = StreamingStandardTerminalObserver::default();
    observer
        .push_line(
            &context,
            data_line(json!({
                "response": {
                    "responseId": "resp_malformed_tool_call",
                    "modelVersion": "gemini-3.7-flash-tiered",
                    "candidates": [{
                        "index": 0,
                        "content": {
                            "role": "model",
                            "parts": [{"thoughtSignature": "signature", "text": ""}]
                        },
                        "finishReason": "MALFORMED_FUNCTION_CALL",
                        "finishMessage": "Malformed function call: Function call is empty - no input to parse."
                    }],
                    "usageMetadata": {
                        "promptTokenCount": 206744,
                        "cachedContentTokenCount": 203947,
                        "thoughtsTokenCount": 1130,
                        "totalTokenCount": 207874
                    }
                },
                "responseId": "resp_malformed_tool_call"
            })),
        )
        .expect("Gemini terminal frame should parse");

    let summary = observer
        .finish(&context)
        .expect("terminal observation should finish")
        .expect("Gemini terminal frame should produce a summary");

    assert!(summary.observed_finish);
    assert_eq!(summary.finish_reason.as_deref(), Some("error"));
    assert_eq!(
        summary.parser_error.as_deref(),
        Some("Malformed function call: Function call is empty - no input to parse.")
    );
    let usage = summary
        .standardized_usage
        .expect("failed Gemini terminal should preserve usage");
    assert_eq!(usage.input_tokens, 206744);
    assert_eq!(usage.output_tokens, 1130);
    assert_eq!(usage.cache_read_tokens, 203947);
}

#[test]
fn streams_gemini_thought_text_to_openai_responses_immediately() {
    let context = report_context("gemini:generate_content", "openai:responses");
    let mut matrix = StreamingStandardFormatMatrix::default();
    let output = matrix
        .transform_line(
            &context,
            data_line(json!({
                "response": {
                    "responseId": "resp_reasoning_123",
                    "modelVersion": "gemini-3.7-flash-tiered",
                    "candidates": [{
                        "index": 0,
                        "content": {
                            "role": "model",
                            "parts": [{"thought": true, "text": "checking"}]
                        }
                    }]
                }
            })),
        )
        .expect("first Gemini thought chunk should transform");
    let sse = String::from_utf8(output).expect("reasoning SSE should be utf8");

    assert!(
        sse.contains("event: response.reasoning_text.delta\n"),
        "{sse}"
    );
    assert!(
        !sse.contains("event: response.reasoning_summary_text.delta\n"),
        "{sse}"
    );
    assert!(sse.contains("\"delta\":\"checking\""), "{sse}");
}

#[test]
fn transforms_malformed_gemini_function_call_to_responses_failed() {
    let context = report_context("gemini:generate_content", "openai:responses");
    let mut matrix = StreamingStandardFormatMatrix::default();
    let output = matrix
        .transform_line(
            &context,
            data_line(json!({
                "response": {
                    "responseId": "resp_malformed_tool_call",
                    "modelVersion": "gemini-3.7-flash-tiered",
                    "candidates": [{
                        "index": 0,
                        "content": {
                            "role": "model",
                            "parts": [{
                                "text": "",
                                "thoughtSignature": "opaque-thought-signature"
                            }]
                        },
                        "finishReason": "MALFORMED_FUNCTION_CALL",
                        "finishMessage": "Malformed function call: Function call is empty - no input to parse."
                    }],
                    "usageMetadata": {
                        "promptTokenCount": 206744,
                        "cachedContentTokenCount": 203947,
                        "thoughtsTokenCount": 1130,
                        "totalTokenCount": 207874
                    }
                }
            })),
        )
        .expect("malformed Gemini terminal should transform to a stream error");
    let sse = String::from_utf8(output).expect("failed response SSE should be utf8");

    assert!(sse.contains("event: response.failed\n"), "{sse}");
    assert!(sse.contains("\"type\":\"response.failed\""), "{sse}");
    assert!(
        sse.contains("\"code\":\"MALFORMED_FUNCTION_CALL\""),
        "{sse}"
    );
    assert!(
        sse.contains(
            "\"message\":\"Malformed function call: Function call is empty - no input to parse.\""
        ),
        "{sse}"
    );
    assert!(sse.contains("\"input_tokens\":206744"), "{sse}");
    assert!(sse.contains("\"output_tokens\":1130"), "{sse}");
    assert!(sse.contains("\"cached_tokens\":203947"), "{sse}");
    assert!(!sse.contains("unsupported_finish_reason"), "{sse}");
    assert!(matrix
        .finish(&context)
        .expect("failed matrix should stay terminated")
        .is_empty());
}
