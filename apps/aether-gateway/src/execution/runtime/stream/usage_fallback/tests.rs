use super::*;
use serde_json::json;

#[test]
fn stream_capture_fallback_preserves_present_null_usage_lookup_barriers() {
    let previous = json!({
        "usage": {"prompt_tokens": 10, "completion_tokens": 20},
        "usageMetadata": {"promptTokenCount": 10, "candidatesTokenCount": 20}
    });
    let cases = [
        (
            "openai:chat",
            json!({"chunks": [
                {"usage": {"prompt_tokens": 10, "completion_tokens": 20}},
                {"usage": null}
            ]}),
        ),
        (
            "openai:responses",
            json!({"usage": null, "response": {
                "usage": {"input_tokens": 10, "output_tokens": 20}
            }}),
        ),
        (
            "gemini:generate_content",
            json!({"chunks": [
                {"usageMetadata": {"promptTokenCount": 10, "candidatesTokenCount": 20}},
                {"usageMetadata": null}
            ]}),
        ),
        (
            "gemini:generate_content",
            json!({"usageMetadata": null, "response": {
                "usageMetadata": {"promptTokenCount": 10, "candidatesTokenCount": 20}
            }}),
        ),
        (
            "gemini:generate_content",
            json!({"candidates": [
                {"usageMetadata": null},
                {"usageMetadata": {"promptTokenCount": 10, "candidatesTokenCount": 20}}
            ]}),
        ),
    ];
    for (format, original) in cases {
        let context = json!({"provider_api_format": format});
        let expected = map_usage_from_response(&original, format);
        assert_eq!(expected.input_tokens, 0);
        assert_eq!(expected.output_tokens, 0);
        assert!(contains_explicit_usage(&original));
        let projected = serde_json::from_value::<UsageEnvelope>(original.clone())
            .unwrap()
            .into_value();
        assert_eq!(map_usage_from_response(&projected, format), expected);
        assert!(contains_explicit_usage(&projected));

        let json = serde_json::to_vec(&original).unwrap();
        let sse = format!("data: {original}\r\n\r\n");
        for chunk_size in [1, 3, 17, sse.len()] {
            let mut fallback = StreamUsageFallback::new(1024);
            for chunk in json.chunks(chunk_size) {
                fallback.observe(&context, chunk);
            }
            assert_eq!(fallback.finish(&context), Some(expected.clone()));

            let mut fallback = StreamUsageFallback::new(1024);
            fallback.observe(&context, format!("data: {previous}\n\n").as_bytes());
            assert_eq!(fallback.latest_usage.as_ref().unwrap().output_tokens, 20);
            for chunk in sse.as_bytes().chunks(chunk_size) {
                fallback.observe(&context, chunk);
            }
            assert_eq!(fallback.finish(&context), Some(expected.clone()));
        }
    }
}

#[test]
fn stream_capture_fallback_distinguishes_missing_and_null_usage_without_new_signal() {
    let missing = serde_json::from_value::<UsageEnvelope>(json!({})).unwrap();
    assert!(missing.usage.is_none());
    assert!(missing.usage_metadata.is_none());
    assert!(missing.is_empty());
    for (format, key, tokens) in [
        (
            "openai:chat",
            "usage",
            json!({"prompt_tokens": 10, "completion_tokens": 20}),
        ),
        (
            "gemini:generate_content",
            "usageMetadata",
            json!({"promptTokenCount": 10, "candidatesTokenCount": 20}),
        ),
    ] {
        let context = json!({"provider_api_format": format});
        let null = json!({key: null});
        let projected = serde_json::from_value::<UsageEnvelope>(null.clone()).unwrap();
        assert!(!projected.is_empty());
        assert_eq!(projected.into_value(), null);
        assert!(!contains_explicit_usage(&null));
        let valid = json!({"response": {key: tokens}});
        let expected = map_usage_from_response(&valid, format);
        assert_eq!(expected.output_tokens, 20);
        let mut fallback = StreamUsageFallback::new(1024);
        let sse = format!("data: {valid}\n\ndata: {null}\n\n");
        for chunk in sse.as_bytes().chunks(3) {
            fallback.observe(&context, chunk);
        }
        assert_eq!(fallback.finish(&context), Some(expected));
    }
}

#[test]
fn stream_capture_fallback_image_counts_match_response_mapper_without_retaining_images() {
    let cases = [
        json!({}),
        json!({"unknown": [1, 2, 3]}),
        json!({"data": null, "result": null}),
        json!({"data": [], "result": []}),
        json!({"data": {}, "result": {}}),
        json!({"data": "ignored", "result": " \n\t "}),
        json!({"data": true, "result": 3.5}),
        json!({"data": false, "result": true}),
        json!({"data": [null, false, 1], "result": [1, 2]}),
        json!({"data": [], "result": [null, false]}),
        json!({"data": [null], "result": [1, 2, 3]}),
        json!({"data": {"ignored": 1}, "result": {"url": "image"}}),
        json!({"data": 1, "result": " image "}),
        json!({"result": "escaped\nimage"}),
        json!({"response": {"data": [1, 2]}, "chunks": [{"result": [1, 2]}]}),
        json!({"data": [{"b64_json": "x".repeat(64 * 1024)}, null]}),
    ];
    for mut original in cases {
        original.as_object_mut().unwrap().insert(
            "usage".to_owned(),
            json!({"prompt_tokens": 10, "completion_tokens": 20}),
        );
        let bytes = serde_json::to_vec(&original).unwrap();
        let projected = serde_json::from_slice::<UsageEnvelope>(&bytes).unwrap();
        let image_count = projected.image_count();
        let compact = projected.into_value();
        assert!(compact.get("data").is_none());
        assert!(compact.get("result").is_none());
        assert!(serde_json::to_vec(&compact).unwrap().len() < 256);
        for format in [
            " OpenAI : Image ",
            "openai:chat",
            "gemini:generate_content",
            "unknown:api",
        ] {
            let expected = map_usage_from_response(&original, format);
            if is_openai_image_api(format) {
                assert_eq!(
                    image_count.map(Value::from).as_ref(),
                    expected.dimensions.get("image_count")
                );
            }
            let context = json!({"provider_api_format": format});
            let sse = format!("data: {original}\r\n\r\n");
            for chunk_size in [3, 17, sse.len()] {
                for input in [bytes.as_slice(), sse.as_bytes()] {
                    let mut fallback = StreamUsageFallback::new(128 * 1024);
                    for chunk in input.chunks(chunk_size) {
                        fallback.observe(&context, chunk);
                    }
                    assert_eq!(fallback.finish(&context), Some(expected.clone()));
                }
            }
        }
    }
}

#[test]
fn stream_capture_fallback_image_only_records_keep_count_signal() {
    for original in [
        json!({"data": [null, null]}),
        json!({"result": [null, null, null]}),
        json!({"result": {"url": "image"}}),
        json!({"result": "image"}),
    ] {
        let context = json!({"provider_api_format": "openai:image"});
        let expected = map_usage_from_response(&original, "openai:image");
        let json = serde_json::to_vec(&original).unwrap();
        let sse = format!("data: {original}\n\n");
        for input in [json.as_slice(), sse.as_bytes()] {
            for chunk_size in [1, 3, input.len()] {
                let mut fallback = StreamUsageFallback::new(1024);
                for chunk in input.chunks(chunk_size) {
                    fallback.observe(&context, chunk);
                }
                assert_eq!(fallback.finish(&context), Some(expected.clone()));
            }
        }
        let context = json!({"provider_api_format": "openai:chat"});
        let mut fallback = StreamUsageFallback::new(1024);
        fallback.observe(&context, sse.as_bytes());
        assert_eq!(fallback.finish(&context), None);
    }
}

#[test]
fn stream_capture_fallback_claude_projection_matches_original_raw_merge() {
    for provider_format in ["claude:messages", " Anthropic:messages "] {
        let context = json!({"provider_api_format": provider_format});
        let mut fallback = StreamUsageFallback::new(64 * 1024);
        let mut raw_merged = serde_json::Map::new();
        let mut expected_usage = None;
        let mut expected_tier = None;
        let events = [
            json!({"type": "message_start", "message": {"usage": {"unknown": [1, 2]}}}),
            json!({"type": "message_delta", "usage": {}}),
            json!({"type": "message_delta", "usage": {
                "input_tokens": 100, "output_tokens": 10, "total_tokens": 110,
                "cache_creation_input_tokens": 7, "cache_read_input_tokens": 30,
                "cache_creation": {"ephemeral_5m_input_tokens": 5, "ephemeral_1h_input_tokens": 2},
                "speed": " FAST "
            }}),
            json!({"type": "message_delta", "usage": {
                "input_tokens": 0, "output_tokens": 500, "total_tokens": 500,
                "cache_read_input_tokens": 0, "cache_creation_input_tokens": 0,
                "cache_creation": {"ephemeral_1h_input_tokens": 3},
                "service_tier": "priority"
            }}),
            json!({"type": "message_delta", "usage": {
                "input_tokens": "12", "output_tokens": null, "total_tokens": "500",
                "cache_read_input_tokens": [10], "cache_creation_input_tokens": {"nested": 20},
                "cache_creation": {}, "speed": "standard"
            }}),
            json!({"type": "message_delta", "usage": {
                "input_tokens": -1, "output_tokens": u64::MAX, "total_tokens": u64::MAX,
                "cache_creation": {"ephemeral_5m_input_tokens": 1.5, "ephemeral_1h_input_tokens": false}
            }}),
            json!({"type": "message_delta", "usage": {"cache_creation": [7]}}),
            json!({"type": "message_start", "message": {"usage": {}}}),
            json!({"type": "message_delta", "usage": {"unknown_only": false}}),
            json!({"type": "message_delta", "usage": null}),
        ];
        for event in events {
            if let Some(tier) = extract_provider_actual_service_tier_from_response(Some(&event)) {
                expected_tier = Some(tier);
            }
            let raw_usage = match event.get("type").and_then(Value::as_str) {
                Some("message_start") => {
                    raw_merged.clear();
                    event.pointer("/message/usage")
                }
                Some("message_delta") => event.get("usage"),
                _ => None,
            };
            let original = if let Some(raw_usage) = raw_usage.and_then(Value::as_object) {
                raw_merged.extend(raw_usage.clone());
                json!({"usage": raw_merged})
            } else {
                event.clone()
            };
            let mapped = map_usage_from_response(&original, provider_format);
            if mapped.has_token_signal() || contains_explicit_usage(&original) {
                expected_usage = Some(mapped);
            }
            fallback.observe(&context, format!("data: {event}\n\n").as_bytes());
            assert_eq!(fallback.latest_usage, expected_usage, "event={event}");
            assert_eq!(fallback.latest_service_tier, expected_tier, "event={event}");
        }
    }
}

#[test]
fn stream_capture_fallback_claude_unknown_fields_do_not_accumulate() {
    let context = json!({"provider_api_format": "claude:messages"});
    let mut fallback = StreamUsageFallback::new(16 * 1024);
    for index in 0..256 {
        let event = json!({"type": "message_delta", "usage": {
            format!("unknown_{index}"): "x".repeat(4096),
            "output_tokens": index,
            "cache_read_input_tokens": 0
        }});
        fallback.observe(&context, format!("data: {event}\n\n").as_bytes());
        let retained = fallback.claude_usage.as_object().unwrap();
        assert_eq!(retained.len(), 2);
        assert_eq!(retained.get("output_tokens"), Some(&json!(index)));
        assert_eq!(retained.get("cache_read_input_tokens"), Some(&json!(0)));
        assert_eq!(fallback.record.capacity(), 0);
    }
    let usage = fallback.finish(&context).unwrap();
    assert_eq!(usage.output_tokens, 255);
    assert_eq!(usage.cache_read_tokens, 0);
}

#[test]
fn stream_capture_fallback_array_projection_skips_empty_envelopes_without_shifting_first() {
    let mut empty = vec![
        Value::Null,
        json!(false),
        json!(3),
        json!({"content": "unused"}),
    ];
    empty.extend(std::iter::repeat_n(Value::Null, 10_000));
    let empty_response = json!({"candidates": empty, "chunks": empty});
    let projected = serde_json::from_value::<UsageEnvelope>(empty_response).unwrap();
    assert!(projected.candidates.as_ref().unwrap().is_empty());
    assert!(projected.chunks.as_ref().unwrap().is_empty());

    let original = json!({
        "candidates": [null, {"usageMetadata": {"promptTokenCount": 99}}],
        "chunks": [null, {"content": "unused"}, {"usage": {
            "input_tokens": 10, "output_tokens": 7, "cache_read_input_tokens": 0
        }, "service_tier": "priority"}, null, {}, {"usageMetadata": {
            "promptTokenCount": 12, "candidatesTokenCount": 0
        }, "speed": "fast"}, null]
    });
    let projected = serde_json::from_value::<UsageEnvelope>(original.clone()).unwrap();
    assert_eq!(projected.candidates.as_ref().unwrap().len(), 2);
    assert_eq!(projected.chunks.as_ref().unwrap().len(), 3);
    let compact = projected.into_value();
    for format in [
        "openai:chat",
        "openai:responses",
        "openai:image",
        "gemini:generate_content",
        "claude:messages",
        "unknown:format",
    ] {
        assert_eq!(
            map_usage_from_response(&compact, format),
            map_usage_from_response(&original, format)
        );
    }
    assert_eq!(
        contains_explicit_usage(&compact),
        contains_explicit_usage(&original)
    );
    assert_eq!(
        extract_provider_actual_service_tier_from_response(Some(&compact)),
        extract_provider_actual_service_tier_from_response(Some(&original))
    );
}

#[test]
fn stream_capture_fallback_complete_records_borrow_transport_bytes() {
    let context = json!({"provider_api_format": "openai:chat"});
    let chunk = format!(
            "data: {{\"content\":\"{}\"}}\n\ndata: {{\"usage\":{{\"prompt_tokens\":10,\"completion_tokens\":20}}}}\n\n",
            "x".repeat(32 * 1024)
        );
    let mut borrowed = StreamUsageFallback::new(64 * 1024);
    let mut buffered = StreamUsageFallback::new(64 * 1024);
    borrowed.observe(&context, chunk.as_bytes());
    buffered.observe_inner::<false>(&context, chunk.as_bytes());
    assert_eq!(borrowed.copied_record_bytes, 0);
    assert_eq!(buffered.copied_record_bytes, chunk.len());
    assert_eq!(borrowed.latest_usage, buffered.latest_usage);
    assert_eq!(borrowed.finish(&context).unwrap().output_tokens, 20);
}

#[test]
fn stream_capture_fallback_borrowed_records_match_buffered_limits_and_split_endings() {
    let context = json!({"provider_api_format": "openai:chat"});
    for ending in ["\n", "\r\n", "\r"] {
        let first = format!(
                "data: {{\"usage\":{{\"prompt_tokens\":100,\"completion_tokens\":10}},\"content\":\"{}\"}}{ending}{ending}",
                "x".repeat(80)
            );
        let input = format!(
                ": comment{ending}{ending}{first}data: {{\"\\u0075sage\":{ending}data: {{\"completion_tokens\":20}},\"service_tier\":\"priority\"}}{ending}{ending}data: [DONE]{ending}{ending}data: {{\"usage\":{{\"completion_tokens\":30}}}}"
            );
        for limit in [8, 64, first.len() - 1, first.len(), first.len() + 1, 512] {
            for chunk_size in [1, 2, 3, 7, 16, 64, input.len()] {
                let mut borrowed = StreamUsageFallback::new(limit);
                let mut buffered = StreamUsageFallback::new(limit);
                for chunk in input.as_bytes().chunks(chunk_size) {
                    borrowed.observe(&context, chunk);
                    buffered.observe_inner::<false>(&context, chunk);
                    assert_eq!(
                        borrowed.record, buffered.record,
                        "ending={ending:?} limit={limit} chunk={chunk_size}"
                    );
                    assert_eq!(
                        borrowed.dropping_record, buffered.dropping_record,
                        "ending={ending:?} limit={limit} chunk={chunk_size}"
                    );
                    assert_eq!(
                        borrowed.latest_usage, buffered.latest_usage,
                        "ending={ending:?} limit={limit} chunk={chunk_size}"
                    );
                    assert_eq!(
                        borrowed.latest_service_tier, buffered.latest_service_tier,
                        "ending={ending:?} limit={limit} chunk={chunk_size}"
                    );
                }
                assert_eq!(borrowed.finish(&context), buffered.finish(&context));
                assert_eq!(borrowed.take_service_tier(), buffered.take_service_tier());
            }
        }
    }
}

#[test]
fn stream_capture_fallback_keeps_latest_split_record_usage_and_releases_capacity() {
    let context = json!({"provider_api_format": "openai:chat"});
    let mut fallback = StreamUsageFallback::new(1024);
    let events = b"data: {\"usage\":{\"prompt_tokens\":100,\"completion_tokens\":10}}\r\n\r\ndata: {\"usage\":{\"prompt_tokens\":100,\"completion_tokens\":20,\"prompt_tokens_details\":{\"cached_tokens\":30}}}\r\n\r\n";
    for part in events.chunks(7) {
        fallback.observe(&context, part);
    }
    let usage = fallback.finish(&context).expect("last usage signal");
    assert_eq!(usage.input_tokens, 100);
    assert_eq!(usage.output_tokens, 20);
    assert_eq!(usage.cache_read_tokens, 30);
    assert_eq!(fallback.record.capacity(), 0);
}

#[test]
fn stream_capture_fallback_recovers_after_an_oversized_record() {
    let context = json!({"provider_api_format": "openai:chat"});
    for ending in ["\n", "\r\n", "\r"] {
        for chunk_size in 1..=16 {
            let mut fallback = StreamUsageFallback::new(96);
            let events = format!(
                    "data: {}{ending}{ending}data: {{\"usage\":{{\"completion_tokens\":12}}}}{ending}{ending}",
                    "x".repeat(128),
                );
            for chunk in events.as_bytes().chunks(chunk_size) {
                fallback.observe(&context, chunk);
            }
            assert_eq!(
                fallback.finish(&context).unwrap().output_tokens,
                12,
                "ending={ending:?}, chunk_size={chunk_size}"
            );
            assert_eq!(fallback.record.capacity(), 0);
        }
    }
}

#[test]
fn stream_capture_fallback_handles_nested_gemini_usage() {
    let context = json!({"provider_api_format": "gemini:generate_content"});
    let mut fallback = StreamUsageFallback::new(1024);
    fallback.observe(&context, b"data: {\"response\":{\"usageMetadata\":{\"promptTokenCount\":11,\"candidatesTokenCount\":7,\"cachedContentTokenCount\":3}}}\n\n");
    let usage = fallback.finish(&context).unwrap();
    assert_eq!(usage.input_tokens, 11);
    assert_eq!(usage.output_tokens, 7);
    assert_eq!(usage.cache_read_tokens, 3);
}

#[test]
fn stream_capture_fallback_merges_anthropic_partial_fields_and_preserves_explicit_zero() {
    for format in ["claude:messages", " Anthropic:messages "] {
        let context = json!({"provider_api_format": format});
        let mut fallback = StreamUsageFallback::new(1024);
        fallback.observe(&context, b"data: {\"type\":\"message_start\",\"message\":{\"usage\":{\"input_tokens\":100,\"cache_read_input_tokens\":30,\"cache_creation_input_tokens\":7}}}\n\n");
        fallback.observe(&context, b"data: {\"type\":\"message_delta\",\"usage\":{\"output_tokens\":20,\"cache_read_input_tokens\":0}}\n\n");
        let usage = fallback.finish(&context).unwrap();
        assert_eq!(usage.input_tokens, 100);
        assert_eq!(usage.output_tokens, 20);
        assert_eq!(usage.cache_read_tokens, 0);
        assert_eq!(usage.cache_creation_tokens, 7);
    }
}

#[test]
fn stream_capture_fallback_latest_complete_snapshot_can_reset_cache_to_zero() {
    let context = json!({"provider_api_format": "openai:chat"});
    let mut fallback = StreamUsageFallback::new(1024);
    fallback.observe(&context, b"data: {\"usage\":{\"prompt_tokens\":100,\"completion_tokens\":10,\"prompt_tokens_details\":{\"cached_tokens\":30}}}\n\n");
    fallback.observe(&context, b"data: {\"usage\":{\"prompt_tokens\":100,\"completion_tokens\":20,\"prompt_tokens_details\":{\"cached_tokens\":0}}}\n\n");
    let usage = fallback.finish(&context).unwrap();
    assert_eq!(usage.output_tokens, 20);
    assert_eq!(usage.cache_read_tokens, 0);
}

#[test]
fn stream_capture_fallback_uses_sse_event_for_claude_partial_usage_without_json_type() {
    let context = json!({"provider_api_format": "claude:messages"});
    let records = concat!(
            "event: message_start\r\ndata: {\"message\":{\"usage\":{\"input_tokens\":17}}}\r\n\r\n",
            "event: message_delta\r\ndata: {\"usage\":\r\ndata: {\"output_tokens\":3}}\r\n\r\n",
            "event: message_start\r\ndata: {\"type\":\"message_delta\",\"usage\":{\"output_tokens\":7}}\r\n\r\n"
        );
    for width in [1, 13, records.len()] {
        let mut fallback = StreamUsageFallback::new(1024);
        for chunk in records.as_bytes().chunks(width) {
            fallback.observe(&context, chunk);
        }
        let usage = fallback.finish(&context).unwrap();
        assert_eq!(usage.input_tokens, 17);
        assert_eq!(usage.output_tokens, 7);
    }
}

#[test]
fn stream_capture_fallback_accepts_escaped_keys_multiline_and_eof_records() {
    let context = json!({
        "provider_stream_event_api_format": null,
        "provider_stream_api_format": " openai:chat ",
        "provider_api_format": "gemini:generate_content"
    });
    let mut fallback = StreamUsageFallback::new(1024);
    let event = b"data: {\"\\u0075sage\":\r\ndata: {\"prompt_tokens\":11,\"completion_tokens\":7},\"service_tier\":\" PRIORITY \"}";
    for chunk in event.chunks(3) {
        fallback.observe(&context, chunk);
    }
    let usage = fallback.finish(&context).unwrap();
    assert_eq!(usage.input_tokens, 11);
    assert_eq!(usage.output_tokens, 7);
    assert_eq!(fallback.take_service_tier().as_deref(), Some("priority"));
    assert_eq!(fallback.record.capacity(), 0);
}

#[test]
fn stream_capture_fallback_json_whitespace_does_not_flush_an_incomplete_response() {
    let context = json!({"provider_api_format": "openai:chat"});
    let mut fallback = StreamUsageFallback::new(1024);
    let response =
        b"{\n\n\"choices\": [],\n\n\"usage\": {\"prompt_tokens\":11,\"completion_tokens\":7}\n}";
    for chunk in response.chunks(5) {
        fallback.observe(&context, chunk);
    }
    let usage = fallback.finish(&context).unwrap();
    assert_eq!(usage.input_tokens, 11);
    assert_eq!(usage.output_tokens, 7);
    assert_eq!(fallback.record.capacity(), 0);
}

#[test]
fn stream_capture_fallback_record_boundaries_accept_all_sse_endings_and_fragment_sizes() {
    let context = json!({"provider_api_format": "openai:chat"});
    for ending in ["\n", "\r\n", "\r"] {
        for chunk_size in 1..=16 {
            let mut fallback = StreamUsageFallback::new(1024);
            let events = format!(
                    "data: {{\"usage\":{{\"prompt_tokens\":100,\"completion_tokens\":10}}}}{ending}{ending}data: {{\"usage\":{{\"prompt_tokens\":100,\"completion_tokens\":20}}}}{ending}{ending}data: [DONE]{ending}{ending}",
                );
            for chunk in events.as_bytes().chunks(chunk_size) {
                fallback.observe(&context, chunk);
            }
            let usage = fallback.finish(&context).unwrap();
            assert_eq!(
                usage.input_tokens, 100,
                "ending={ending:?}, chunk_size={chunk_size}"
            );
            assert_eq!(
                usage.output_tokens, 20,
                "ending={ending:?}, chunk_size={chunk_size}"
            );
            assert_eq!(fallback.record.capacity(), 0);
        }
    }
}

#[test]
fn stream_capture_fallback_ignores_non_object_envelopes_and_large_unknown_content() {
    let context = json!({"provider_api_format": "openai:chat"});
    let mut fallback = StreamUsageFallback::new(128 * 1024);
    let body = json!({
        "usage": {"prompt_tokens": 11, "completion_tokens": 7},
        "message": "provider diagnostic text",
        "response": false,
        "item": 42,
        "content": "x".repeat(64 * 1024),
        "chunks": [null, false, 7, "diagnostic", {"content": "unused"}],
    });
    let bytes = serde_json::to_vec(&body).unwrap();
    let compact = serde_json::from_slice::<UsageEnvelope>(&bytes)
        .unwrap()
        .into_value();
    assert!(compact.get("content").is_none());
    assert!(compact.get("message").is_none());
    assert!(compact.get("response").is_none());
    assert!(serde_json::to_vec(&compact).unwrap().len() < 256);
    fallback.observe(&context, &bytes);
    let usage = fallback.finish(&context).unwrap();
    assert_eq!(usage.input_tokens, 11);
    assert_eq!(usage.output_tokens, 7);

    let mut fallback = StreamUsageFallback::new(1024);
    fallback.observe(&context, b"data: {\"chunks\":[null,\"ignored\",{\"usage\":{\"prompt_tokens\":21,\"completion_tokens\":14}},false]}\n\n");
    let usage = fallback.finish(&context).unwrap();
    assert_eq!(usage.input_tokens, 21);
    assert_eq!(usage.output_tokens, 14);
}

#[test]
fn stream_capture_fallback_preserves_candidate_indices_for_gemini_mapping() {
    let context = json!({"provider_api_format": "gemini:generate_content"});
    let response = json!({
        "candidates": [null, {"usageMetadata": {
            "promptTokenCount": 11, "candidatesTokenCount": 7
        }}]
    });
    let expected = map_usage_from_response(&response, "gemini:generate_content");
    let mut fallback = StreamUsageFallback::new(1024);
    fallback.observe(&context, &serde_json::to_vec(&response).unwrap());
    assert_eq!(fallback.finish(&context).unwrap(), expected);
    assert_eq!(expected.input_tokens, 0);
    assert_eq!(expected.output_tokens, 0);
}
