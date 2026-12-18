use super::{map_usage, map_usage_from_response};

#[test]
fn maps_openai_usage() {
    let usage = map_usage(
        &serde_json::json!({
            "prompt_tokens": 12,
            "completion_tokens": 8,
            "prompt_tokens_details": {
                "cached_tokens": 2,
                "cached_creation_tokens": 1
            },
            "completion_tokens_details": { "reasoning_tokens": 3 }
        }),
        "openai:chat",
    );

    assert_eq!(usage.input_tokens, 12);
    assert_eq!(usage.output_tokens, 8);
    assert_eq!(usage.cache_creation_tokens, 1);
    assert_eq!(usage.cache_read_tokens, 2);
    assert_eq!(usage.reasoning_tokens, 3);
}

#[test]
fn maps_openai_responses_usage_from_response() {
    let usage = map_usage_from_response(
        &serde_json::json!({
            "usage": {
                "input_tokens": 14,
                "output_tokens": 6,
                "total_tokens": 20,
                "input_tokens_details": {
                    "cached_tokens": 3,
                    "cached_creation_tokens": 2
                },
                "output_tokens_details": {
                    "reasoning_tokens": 1
                }
            }
        }),
        "openai:responses",
    );

    assert_eq!(usage.input_tokens, 14);
    assert_eq!(usage.output_tokens, 6);
    assert_eq!(usage.cache_creation_tokens, 2);
    assert_eq!(usage.cache_read_tokens, 3);
    assert_eq!(usage.reasoning_tokens, 1);
}

#[test]
fn maps_openai_responses_cache_write_tokens() {
    let usage = map_usage_from_response(
        &serde_json::json!({
            "usage": {
                "input_tokens": 32_963,
                "input_tokens_details": {
                    "cache_write_tokens": 512,
                    "cached_creation_tokens": 1,
                    "cached_tokens": 30_336
                },
                "output_tokens": 129,
                "output_tokens_details": {
                    "reasoning_tokens": 8
                },
                "total_tokens": 33_092
            }
        }),
        "openai:responses",
    );

    assert_eq!(usage.input_tokens, 32_963);
    assert_eq!(usage.output_tokens, 129);
    assert_eq!(usage.cache_creation_tokens, 512);
    assert_eq!(usage.cache_read_tokens, 30_336);
    assert_eq!(usage.reasoning_tokens, 8);
}

#[test]
fn maps_openai_responses_usage_with_missing_input_from_total() {
    let usage = map_usage_from_response(
        &serde_json::json!({
            "usage": {
                "output_tokens": 899,
                "total_tokens": 53_499,
                "input_tokens_details": {
                    "cached_tokens": 52_600
                }
            }
        }),
        "openai:responses",
    );

    assert_eq!(usage.input_tokens, 52_600);
    assert_eq!(usage.output_tokens, 899);
    assert_eq!(usage.cache_read_tokens, 52_600);
}

#[test]
fn keeps_missing_input_derivation_scoped_to_openai() {
    let usage = map_usage_from_response(
        &serde_json::json!({
            "usage": {
                "output_tokens": 7,
                "total_tokens": 17,
                "cache_read_input_tokens": 10
            }
        }),
        "claude:messages",
    );

    assert_eq!(usage.input_tokens, 0);
    assert_eq!(usage.output_tokens, 7);
    assert_eq!(usage.cache_read_tokens, 10);
}

#[test]
fn maps_openai_responses_with_top_level_cache_fields() {
    let usage = map_usage_from_response(
        &serde_json::json!({
            "usage": {
                "input_tokens": 6,
                "output_tokens": 20,
                "cache_creation_input_tokens": 42_262,
                "cache_read_input_tokens": 0
            }
        }),
        "openai:chat",
    );

    assert_eq!(usage.input_tokens, 6);
    assert_eq!(usage.output_tokens, 20);
    assert_eq!(usage.cache_creation_tokens, 42_262);
    assert_eq!(usage.cache_read_tokens, 0);
}

#[test]
fn maps_openai_responses_usage_from_stream_chunks() {
    let usage = map_usage_from_response(
        &serde_json::json!({
            "chunks": [
                {
                    "type": "response.created",
                    "response": {
                        "id": "resp_123",
                        "object": "response"
                    }
                },
                {
                    "type": "response.completed",
                    "response": {
                        "id": "resp_123",
                        "object": "response",
                        "usage": {
                            "input_tokens": 9,
                            "output_tokens": 4,
                            "total_tokens": 13,
                            "input_tokens_details": {
                                "cached_tokens": 5,
                                "cached_creation_tokens": 2
                            },
                            "output_tokens_details": {
                                "reasoning_tokens": 1
                            }
                        }
                    }
                }
            ]
        }),
        "openai:responses",
    );

    assert_eq!(usage.input_tokens, 9);
    assert_eq!(usage.output_tokens, 4);
    assert_eq!(usage.cache_creation_tokens, 2);
    assert_eq!(usage.cache_read_tokens, 5);
    assert_eq!(usage.reasoning_tokens, 1);
}

#[test]
fn maps_claude_usage() {
    let usage = map_usage(
        &serde_json::json!({
            "input_tokens": 10,
            "output_tokens": 5,
            "cache_creation_input_tokens": 4,
            "cache_read_input_tokens": 1
        }),
        "claude:messages",
    );

    assert_eq!(usage.input_tokens, 10);
    assert_eq!(usage.output_tokens, 5);
    assert_eq!(usage.cache_creation_tokens, 4);
    assert_eq!(usage.cache_read_tokens, 1);
}

#[test]
fn maps_claude_usage_from_stream_chunks() {
    let usage = map_usage_from_response(
        &serde_json::json!({
            "chunks": [
                {
                    "type": "message_start",
                    "message": {
                        "usage": {
                            "input_tokens": 5,
                            "cache_creation_input_tokens": 59_573,
                            "cache_read_input_tokens": 0,
                            "output_tokens": 0
                        }
                    }
                },
                {
                    "type": "message_delta",
                    "usage": {
                        "input_tokens": 5,
                        "cache_creation_input_tokens": 59_573,
                        "cache_read_input_tokens": 0,
                        "output_tokens": 162
                    }
                }
            ]
        }),
        "claude:messages",
    );

    assert_eq!(usage.input_tokens, 5);
    assert_eq!(usage.output_tokens, 162);
    assert_eq!(usage.cache_creation_tokens, 59_573);
    assert_eq!(usage.cache_read_tokens, 0);
}

#[test]
fn maps_claude_usage_from_message_start_chunk() {
    let usage = map_usage_from_response(
        &serde_json::json!({
            "chunks": [
                {
                    "type": "message_start",
                    "message": {
                        "usage": {
                            "input_tokens": 5,
                            "cache_creation_input_tokens": 59_573,
                            "cache_read_input_tokens": 0,
                            "output_tokens": 0
                        }
                    }
                }
            ]
        }),
        "claude:messages",
    );

    assert_eq!(usage.input_tokens, 5);
    assert_eq!(usage.output_tokens, 0);
    assert_eq!(usage.cache_creation_tokens, 59_573);
    assert_eq!(usage.cache_read_tokens, 0);
}

#[test]
fn maps_claude_usage_with_large_cache_read_tokens_without_subtracting_input() {
    let usage = map_usage(
        &serde_json::json!({
            "input_tokens": 4941,
            "cache_creation_input_tokens": 687,
            "cache_read_input_tokens": 52873,
            "output_tokens": 973
        }),
        "claude:messages",
    );

    assert_eq!(usage.input_tokens, 4941);
    assert_eq!(usage.cache_creation_tokens, 687);
    assert_eq!(usage.cache_read_tokens, 52873);
    assert_eq!(usage.output_tokens, 973);
}

#[test]
fn maps_claude_usage_with_cache_creation_total_and_zero_ttl_breakdown() {
    let usage = map_usage(
        &serde_json::json!({
            "cache_creation": {
                "ephemeral_1h_input_tokens": 0,
                "ephemeral_5m_input_tokens": 0
            },
            "cache_creation_input_tokens": 2051,
            "cache_read_input_tokens": 2051,
            "inference_geo": "inference_geo",
            "input_tokens": 2095,
            "output_tokens": 503,
            "server_tool_use": {
                "web_fetch_requests": 2,
                "web_search_requests": 0
            },
            "service_tier": "standard"
        }),
        "claude:messages",
    );

    assert_eq!(usage.input_tokens, 2095);
    assert_eq!(usage.cache_creation_tokens, 2051);
    assert_eq!(usage.cache_creation_ephemeral_5m_tokens, 0);
    assert_eq!(usage.cache_creation_ephemeral_1h_tokens, 0);
    assert_eq!(usage.cache_read_tokens, 2051);
    assert_eq!(usage.output_tokens, 503);
}

#[test]
fn maps_claude_usage_with_ephemeral_cache_breakdown() {
    let usage = map_usage(
        &serde_json::json!({
            "input_tokens": 1,
            "output_tokens": 8,
            "cache_creation": {
                "ephemeral_1h_input_tokens": 0,
                "ephemeral_5m_input_tokens": 5191
            },
            "cache_creation_input_tokens": 5191,
            "cache_read_input_tokens": 97634
        }),
        "claude:messages",
    );

    assert_eq!(usage.input_tokens, 1);
    assert_eq!(usage.output_tokens, 8);
    assert_eq!(usage.cache_creation_tokens, 5191);
    assert_eq!(usage.cache_creation_ephemeral_5m_tokens, 5191);
    assert_eq!(usage.cache_creation_ephemeral_1h_tokens, 0);
    assert_eq!(usage.cache_read_tokens, 97634);
}

#[test]
fn maps_gemini_usage_from_response() {
    let usage = map_usage_from_response(
        &serde_json::json!({
            "usageMetadata": {
                "promptTokenCount": 14,
                "candidatesTokenCount": 6,
                "cachedContentTokenCount": 2
            }
        }),
        "gemini:generate_content",
    );

    assert_eq!(usage.input_tokens, 14);
    assert_eq!(usage.output_tokens, 6);
    assert_eq!(usage.cache_read_tokens, 2);
}

#[test]
fn maps_gemini_usage_from_stream_chunks() {
    let usage = map_usage_from_response(
        &serde_json::json!({
            "chunks": [
                {
                    "candidates": [
                        {
                            "content": {
                                "parts": [{ "text": "hello" }]
                            }
                        }
                    ]
                },
                {
                    "usageMetadata": {
                        "promptTokenCount": 14,
                        "candidatesTokenCount": 6,
                        "cachedContentTokenCount": 2
                    }
                }
            ]
        }),
        "gemini:generate_content",
    );

    assert_eq!(usage.input_tokens, 14);
    assert_eq!(usage.output_tokens, 6);
    assert_eq!(usage.cache_read_tokens, 2);
}

#[test]
fn maps_openai_image_response_dimensions_without_usage() {
    let usage = map_usage_from_response(
        &serde_json::json!({
            "created": 1_700_000_000,
            "data": [
                { "b64_json": "abc" },
                { "url": "https://example.test/image.png" }
            ]
        }),
        "openai:image",
    );

    assert_eq!(usage.request_count, 2);
    assert_eq!(
        usage.dimensions.get("image_count"),
        Some(&serde_json::json!(2))
    );
}

#[test]
fn maps_openai_image_response_dimensions_with_native_usage() {
    let usage = map_usage_from_response(
        &serde_json::json!({
            "usage": {
                "input_tokens": 11,
                "output_tokens": 22,
                "total_tokens": 33
            },
            "data": [{ "b64_json": "abc" }]
        }),
        "openai:image",
    );

    assert_eq!(usage.input_tokens, 11);
    assert_eq!(usage.output_tokens, 22);
    assert_eq!(usage.request_count, 1);
    assert_eq!(
        usage.dimensions.get("image_count"),
        Some(&serde_json::json!(1))
    );
}
