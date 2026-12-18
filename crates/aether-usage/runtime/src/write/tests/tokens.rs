use super::*;

#[test]
fn extracts_openai_usage_tokens() {
    let tokens = extract_token_counts_from_json(&json!({
        "usage": {
            "input_tokens": 3,
            "output_tokens": 5,
            "total_tokens": 8
        }
    }))
    .expect("tokens should exist");

    assert_eq!(tokens, (3, 5, 8));
}

#[test]
fn extracts_openai_usage_tokens_with_cache_components() {
    let tokens = extract_token_counts_from_json(&json!({
        "usage": {
            "input_tokens": 3,
            "output_tokens": 5,
            "total_tokens": 8,
            "input_tokens_details": {
                "cached_tokens": 2,
                "cached_creation_tokens": 1
            }
        }
    }))
    .expect("tokens should exist");

    assert_eq!(tokens, (3, 5, 8));
}

#[test]
fn extracts_openai_usage_tokens_with_prompt_token_details() {
    let tokens = extract_token_counts_from_json(&json!({
        "usage": {
            "prompt_tokens": 3,
            "completion_tokens": 5,
            "total_tokens": 8,
            "prompt_tokens_details": {
                "cached_tokens": 2,
                "cached_creation_tokens": 1
            }
        }
    }))
    .expect("tokens should exist");

    assert_eq!(tokens, (3, 5, 8));
}

#[test]
fn extracts_claude_usage_tokens_with_cache_components() {
    let tokens = extract_token_counts_from_json(&json!({
        "usage": {
            "input_tokens": 6,
            "output_tokens": 20,
            "cache_creation_input_tokens": 41857,
            "cache_read_input_tokens": 0
        }
    }))
    .expect("tokens should exist");

    assert_eq!(tokens, (6, 20, 26));
}

#[test]
fn extracts_gemini_usage_tokens_without_adding_cached_content_twice() {
    let tokens = extract_token_counts_from_json(&json!({
        "usageMetadata": {
            "promptTokenCount": 14,
            "candidatesTokenCount": 6,
            "cachedContentTokenCount": 2,
            "totalTokenCount": 20
        }
    }))
    .expect("tokens should exist");

    assert_eq!(tokens, (14, 6, 20));
}

#[test]
fn extracts_usage_tokens_from_last_matching_chunk() {
    let tokens = extract_token_counts_from_json(&json!({
        "chunks": [
            {
                "response": {
                    "usage": {
                        "input_tokens": 1,
                        "output_tokens": 2,
                        "total_tokens": 3
                    }
                }
            },
            {
                "response": {
                    "usage": {
                        "input_tokens": 9,
                        "output_tokens": 4,
                        "total_tokens": 13,
                        "input_tokens_details": {
                            "cached_tokens": 5,
                            "cached_creation_tokens": 2
                        }
                    }
                }
            }
        ]
    }))
    .expect("tokens should exist");

    assert_eq!(tokens, (9, 4, 13));
}

#[test]
fn trim_owned_non_empty_string_preserves_clean_values_and_drops_blank_ones() {
    assert_eq!(
        trim_owned_non_empty_string("body-ref-1".to_string()),
        Some("body-ref-1".to_string()),
    );
    assert_eq!(
        trim_owned_non_empty_string("  body-ref-1  ".to_string()),
        Some("body-ref-1".to_string()),
    );
    assert_eq!(trim_owned_non_empty_string("   ".to_string()), None);
}
