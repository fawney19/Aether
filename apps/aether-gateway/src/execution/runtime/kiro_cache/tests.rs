use super::*;
use aether_runtime_state::MemoryRuntimeStateConfig;

fn long_text(label: &str) -> String {
    format!("{} {}", label, "cacheable prompt chunk ".repeat(300))
}

#[test]
fn profile_strips_cache_control_from_fingerprint() {
    let default_ttl_body = serde_json::json!({
        "model": "claude-sonnet-4.6",
        "system": [{
            "type": "text",
            "text": long_text("system"),
            "cache_control": {"type": "ephemeral"}
        }],
        "messages": [{"role": "user", "content": "Perform a web search for the query: Shanghai weather"}],
        "tools": [{"type": "web_search_20250305", "name": "web_search"}]
    });
    let one_hour_body = serde_json::json!({
        "model": "claude-sonnet-4.6",
        "system": [{
            "type": "text",
            "text": long_text("system"),
            "cache_control": {"type": "ephemeral", "ttl": "1h"}
        }],
        "messages": [{"role": "user", "content": "Perform a web search for the query: Shanghai weather"}],
        "tools": [{"type": "web_search_20250305", "name": "web_search"}]
    });

    let default_profile = build_kiro_prompt_cache_profile(&default_ttl_body, 1800)
        .expect("default ttl body should build a cache profile");
    let one_hour_profile = build_kiro_prompt_cache_profile(&one_hour_body, 1800)
        .expect("one hour body should build a cache profile");

    assert_eq!(
        default_profile
            .breakpoints
            .last()
            .map(|value| value.fingerprint),
        one_hour_profile
            .breakpoints
            .last()
            .map(|value| value.fingerprint)
    );
    assert_eq!(
        default_profile.breakpoints.last().map(|value| value.ttl),
        Some(DEFAULT_CACHE_TTL)
    );
    assert_eq!(
        one_hour_profile.breakpoints.last().map(|value| value.ttl),
        Some(ONE_HOUR_CACHE_TTL)
    );
}

#[test]
fn profile_reads_top_level_automatic_cache_control() {
    let request = serde_json::json!({
        "model": "claude-sonnet-4.6",
        "cache_control": {"type": "ephemeral"},
        "messages": [{
            "role": "user",
            "content": long_text("automatic cached turn")
        }]
    });

    let profile =
        build_kiro_prompt_cache_profile(&request, estimate_kiro_prompt_input_tokens(&request))
            .expect("top-level cache_control should create an automatic cache profile");
    let tracker = KiroPromptCacheTracker::default();
    let usage = tracker.compute_and_update("cred".to_string(), &profile);

    assert_eq!(profile.breakpoints.len(), 1);
    assert!(usage.cache_creation_input_tokens > 0);
}

#[test]
fn profile_does_not_create_message_end_breakpoints_from_explicit_cache_control() {
    let request = serde_json::json!({
        "model": "claude-sonnet-4.6",
        "system": [{
            "type": "text",
            "text": long_text("explicit cached system"),
            "cache_control": {"type": "ephemeral"}
        }],
        "messages": [{
            "role": "user",
            "content": long_text("uncached later turn")
        }]
    });

    let profile =
        build_kiro_prompt_cache_profile(&request, estimate_kiro_prompt_input_tokens(&request))
            .expect("explicit cache_control should create a cache profile");

    assert_eq!(profile.breakpoints.len(), 1);
    assert!(profile.breakpoints[0].cumulative_tokens < profile.total_input_tokens);
}

#[tokio::test]
async fn runtime_state_tracker_reads_cached_prefix_across_calls() {
    let request = serde_json::json!({
        "model": "claude-sonnet-4.6",
        "system": [{
            "type": "text",
            "text": long_text("runtime shared system"),
            "cache_control": {"type": "ephemeral"}
        }],
        "messages": [{"role": "user", "content": "reuse runtime cache"}]
    });
    let profile =
        build_kiro_prompt_cache_profile(&request, estimate_kiro_prompt_input_tokens(&request))
            .expect("cacheable request should create a cache profile");
    let runtime = RuntimeState::memory(MemoryRuntimeStateConfig::default());

    let first =
        compute_kiro_prompt_cache_usage(&runtime, "runtime-cred".to_string(), &profile).await;
    let second =
        compute_kiro_prompt_cache_usage(&runtime, "runtime-cred".to_string(), &profile).await;

    assert!(first.cache_creation_input_tokens > 0);
    assert_eq!(first.cache_read_input_tokens, 0);
    assert_eq!(second.cache_creation_input_tokens, 0);
    assert!(second.cache_read_input_tokens > 0);
}

#[tokio::test]
async fn runtime_state_tracker_trims_oldest_entries_to_capacity() {
    let runtime = RuntimeState::memory(MemoryRuntimeStateConfig::default());
    let now_ms = current_unix_ms();
    let keys = [
        "kiro:prompt-cache:test-oldest".to_string(),
        "kiro:prompt-cache:test-middle".to_string(),
        "kiro:prompt-cache:test-newest".to_string(),
    ];

    for (index, key) in keys.iter().enumerate() {
        runtime
            .kv_set(
                key,
                encode_kiro_prompt_cache_runtime_entry(KiroPromptCacheRuntimeEntry {
                    token_count: 100 + index as u64,
                    ttl_secs: 120,
                }),
                Some(Duration::from_secs(120)),
            )
            .await
            .expect("cache entry should store");
        runtime
            .score_set(
                KIRO_PROMPT_CACHE_INDEX_KEY,
                key,
                now_ms.saturating_add(60_000 + index as u64 * 1_000) as f64,
            )
            .await
            .expect("cache index should store");
    }

    trim_kiro_prompt_cache_runtime_state(&runtime, 2).await;

    assert_eq!(
        runtime
            .kv_get(&keys[0])
            .await
            .expect("oldest entry should read"),
        None
    );
    assert!(runtime
        .kv_get(&keys[1])
        .await
        .expect("middle entry should read")
        .is_some());
    assert!(runtime
        .kv_get(&keys[2])
        .await
        .expect("newest entry should read")
        .is_some());
    assert_eq!(
        runtime
            .score_range_by_min(KIRO_PROMPT_CACHE_INDEX_KEY, 0.0)
            .await
            .expect("cache index should read"),
        vec![keys[1].clone(), keys[2].clone()]
    );
}

#[test]
fn tracker_refreshes_cached_prefix_ttl_on_read() {
    let base = serde_json::json!({
        "model": "claude-sonnet-4.6",
        "system": [{
            "type": "text",
            "text": long_text("shared system"),
            "cache_control": {"type": "ephemeral"}
        }],
        "messages": [{"role": "user", "content": "Perform a web search for the query: Shanghai weather"}],
        "tools": [{"type": "web_search_20250305", "name": "web_search"}]
    });
    let extended = serde_json::json!({
        "model": "claude-sonnet-4.6",
        "system": [{
            "type": "text",
            "text": long_text("shared system"),
            "cache_control": {"type": "ephemeral"}
        }],
        "messages": [
            {"role": "user", "content": "Perform a web search for the query: Shanghai weather"},
            {"role": "assistant", "content": "Previous answer"},
            {"role": "user", "content": "Perform a web search for the query: Shanghai weather tomorrow"}
        ],
        "tools": [{"type": "web_search_20250305", "name": "web_search"}]
    });
    let base_profile =
        build_kiro_prompt_cache_profile(&base, 1800).expect("base should be cacheable");
    let extended_profile =
        build_kiro_prompt_cache_profile(&extended, 2200).expect("extended should be cacheable");
    let tracker = KiroPromptCacheTracker::default();
    let start = Instant::now();

    let first = tracker.compute_and_update_at("cred".to_string(), &base_profile, start);
    assert!(first.cache_creation_input_tokens > 0);
    assert_eq!(first.cache_read_input_tokens, 0);

    let hit = tracker.compute_and_update_at(
        "cred".to_string(),
        &extended_profile,
        start + Duration::from_secs(299),
    );
    assert!(hit.cache_read_input_tokens > 0);

    let refreshed = tracker.compute_and_update_at(
        "cred".to_string(),
        &base_profile,
        start + Duration::from_secs(301),
    );
    assert_eq!(refreshed.cache_creation_input_tokens, 0);
    assert!(refreshed.cache_read_input_tokens > 0);
}

#[test]
fn tracker_reads_cached_prefix_when_cache_control_moves_to_new_tail() {
    let first = serde_json::json!({
        "model": "claude-sonnet-4.6",
        "messages": [{
            "role": "user",
            "content": [{
                "type": "text",
                "text": long_text("shared first turn"),
                "cache_control": {"type": "ephemeral"}
            }]
        }]
    });
    let second = serde_json::json!({
        "model": "claude-sonnet-4.6",
        "messages": [
            {
                "role": "user",
                "content": [{
                    "type": "text",
                    "text": long_text("shared first turn")
                }]
            },
            {
                "role": "assistant",
                "content": "cached response"
            },
            {
                "role": "user",
                "content": [{
                    "type": "text",
                    "text": long_text("new tail turn"),
                    "cache_control": {"type": "ephemeral"}
                }]
            }
        ]
    });
    let first_profile =
        build_kiro_prompt_cache_profile(&first, estimate_kiro_prompt_input_tokens(&first))
            .expect("first request should be cacheable");
    let second_profile =
        build_kiro_prompt_cache_profile(&second, estimate_kiro_prompt_input_tokens(&second))
            .expect("second request should be cacheable");
    let tracker = KiroPromptCacheTracker::default();
    let start = Instant::now();

    let created = tracker.compute_and_update_at("cred".to_string(), &first_profile, start);
    assert!(created.cache_creation_input_tokens > 0);
    assert_eq!(created.cache_read_input_tokens, 0);

    let hit = tracker.compute_and_update_at(
        "cred".to_string(),
        &second_profile,
        start + Duration::from_secs(60),
    );
    assert!(hit.cache_read_input_tokens > 0);
    assert!(hit.cache_creation_input_tokens > 0);
}

#[test]
fn tracker_reads_cached_prefix_within_prompt_cache_lookback_window() {
    let first = serde_json::json!({
        "model": "claude-sonnet-4.6",
        "messages": [{
            "role": "user",
            "content": [{
                "type": "text",
                "text": long_text("shared first turn"),
                "cache_control": {"type": "ephemeral"}
            }]
        }]
    });
    let mut second_messages = vec![serde_json::json!({
        "role": "user",
        "content": [{
            "type": "text",
            "text": long_text("shared first turn")
        }]
    })];
    for index in 0..12 {
        second_messages.push(serde_json::json!({
            "role": if index % 2 == 0 { "assistant" } else { "user" },
            "content": format!("intermediate turn {index}")
        }));
    }
    second_messages.push(serde_json::json!({
        "role": "user",
        "content": [{
            "type": "text",
            "text": long_text("new tail turn"),
            "cache_control": {"type": "ephemeral"}
        }]
    }));
    let second = serde_json::json!({
        "model": "claude-sonnet-4.6",
        "messages": second_messages
    });
    let first_profile =
        build_kiro_prompt_cache_profile(&first, estimate_kiro_prompt_input_tokens(&first))
            .expect("first request should be cacheable");
    let second_profile =
        build_kiro_prompt_cache_profile(&second, estimate_kiro_prompt_input_tokens(&second))
            .expect("second request should be cacheable");
    let tracker = KiroPromptCacheTracker::default();
    let start = Instant::now();

    let created = tracker.compute_and_update_at("cred".to_string(), &first_profile, start);
    assert!(created.cache_creation_input_tokens > 0);
    assert_eq!(created.cache_read_input_tokens, 0);

    let hit = tracker.compute_and_update_at(
        "cred".to_string(),
        &second_profile,
        start + Duration::from_secs(60),
    );
    assert!(hit.cache_read_input_tokens > 0);
    assert!(hit.cache_creation_input_tokens > 0);
}

#[test]
fn tracker_does_not_read_cached_prefix_outside_prompt_cache_lookback_window() {
    let first = serde_json::json!({
        "model": "claude-sonnet-4.6",
        "messages": [{
            "role": "user",
            "content": [{
                "type": "text",
                "text": long_text("shared first turn"),
                "cache_control": {"type": "ephemeral"}
            }]
        }]
    });
    let mut second_messages = vec![serde_json::json!({
        "role": "user",
        "content": [{
            "type": "text",
            "text": long_text("shared first turn")
        }]
    })];
    for index in 0..20 {
        second_messages.push(serde_json::json!({
            "role": if index % 2 == 0 { "assistant" } else { "user" },
            "content": format!("intermediate turn {index}")
        }));
    }
    second_messages.push(serde_json::json!({
        "role": "user",
        "content": [{
            "type": "text",
            "text": long_text("new tail turn"),
            "cache_control": {"type": "ephemeral"}
        }]
    }));
    let second = serde_json::json!({
        "model": "claude-sonnet-4.6",
        "messages": second_messages
    });
    let first_profile =
        build_kiro_prompt_cache_profile(&first, estimate_kiro_prompt_input_tokens(&first))
            .expect("first request should be cacheable");
    let second_profile =
        build_kiro_prompt_cache_profile(&second, estimate_kiro_prompt_input_tokens(&second))
            .expect("second request should be cacheable");
    let tracker = KiroPromptCacheTracker::default();
    let start = Instant::now();

    let created = tracker.compute_and_update_at("cred".to_string(), &first_profile, start);
    assert!(created.cache_creation_input_tokens > 0);
    assert_eq!(created.cache_read_input_tokens, 0);

    let miss = tracker.compute_and_update_at(
        "cred".to_string(),
        &second_profile,
        start + Duration::from_secs(60),
    );
    assert!(miss.cache_creation_input_tokens > 0);
    assert_eq!(miss.cache_read_input_tokens, 0);
}

#[test]
fn profile_reads_message_level_cache_control() {
    let request = serde_json::json!({
        "model": "claude-sonnet-4.6",
        "messages": [{
            "role": "system",
            "content": long_text("message level cached system"),
            "cache_control": {"type": "ephemeral"}
        }]
    });

    let profile =
        build_kiro_prompt_cache_profile(&request, estimate_kiro_prompt_input_tokens(&request))
            .expect("message-level cache_control should create a cache profile");
    let tracker = KiroPromptCacheTracker::default();
    let usage = tracker.compute_and_update("cred".to_string(), &profile);

    assert!(usage.cache_creation_input_tokens > 0);
}

#[test]
fn billed_input_tokens_subtracts_cache_usage() {
    assert_eq!(
        billed_input_tokens(
            100,
            KiroPromptCacheUsage {
                cache_creation_input_tokens: 30,
                cache_read_input_tokens: 40,
            },
        ),
        30
    );
    assert_eq!(
        billed_input_tokens(
            20,
            KiroPromptCacheUsage {
                cache_creation_input_tokens: 30,
                cache_read_input_tokens: 40,
            },
        ),
        0
    );
}

#[test]
fn estimated_input_keeps_serialized_message_overhead_outside_cache() {
    let tracker = KiroPromptCacheTracker::default();
    let first = serde_json::json!({
        "model": "claude-sonnet-4-6",
        "messages": [{
            "role": "user",
            "content": [{
                "type": "text",
                "text": "cacheable prompt chunk ".repeat(500),
                "cache_control": {"type": "ephemeral"}
            }]
        }]
    });
    let second = serde_json::json!({
        "model": "claude-sonnet-4-6",
        "messages": [
            {
                "role": "user",
                "content": [{
                    "type": "text",
                    "text": "cacheable prompt chunk ".repeat(500),
                    "cache_control": {"type": "ephemeral"}
                }]
            },
            {
                "role": "assistant",
                "content": "cached reply"
            },
            {
                "role": "user",
                "content": "new user turn"
            }
        ]
    });

    let first_estimated = estimate_kiro_prompt_input_tokens(&first);
    let first_profile = build_kiro_prompt_cache_profile(&first, first_estimated)
        .expect("first request should be cacheable");
    tracker.compute_and_update("cred".to_string(), &first_profile);

    let second_estimated = estimate_kiro_prompt_input_tokens(&second);
    let second_profile = build_kiro_prompt_cache_profile(&second, second_estimated)
        .expect("second request should be cacheable");
    let usage = tracker.compute_and_update("cred".to_string(), &second_profile);

    assert!(
        second_estimated
            > usage
                .cache_creation_input_tokens
                .saturating_add(usage.cache_read_input_tokens)
    );
    assert!(billed_input_tokens(second_estimated, usage) > 0);
}

#[test]
fn estimated_input_tokens_include_message_overhead() {
    let request = serde_json::json!({
        "model": "claude-opus-4-7",
        "system": [{
            "type": "text",
            "text": "cacheable system ".repeat(400),
            "cache_control": {"type": "ephemeral"}
        }],
        "messages": [{
            "role": "user",
            "content": [{
                "type": "text",
                "text": "cacheable prompt ".repeat(800),
                "cache_control": {"type": "ephemeral"}
            }]
        }]
    });

    let estimated = estimate_kiro_prompt_input_tokens(&request);
    let profile = build_kiro_prompt_cache_profile(&request, estimated)
        .expect("request should produce a cache profile");
    let tracker = KiroPromptCacheTracker::default();
    let usage = tracker.compute_and_update("cred".to_string(), &profile);

    let last_breakpoint_tokens = profile
        .breakpoints
        .last()
        .map(|breakpoint| breakpoint.cumulative_tokens)
        .expect("cache profile should have a breakpoint");

    assert!(estimated > last_breakpoint_tokens);
    assert!(billed_input_tokens(estimated, usage) > 0);
}

#[test]
fn estimated_input_tokens_do_not_count_inline_image_base64_as_text() {
    let request = serde_json::json!({
        "model": "claude-sonnet-4-6",
        "messages": [{
            "role": "user",
            "content": [
                {
                    "type": "text",
                    "text": "Please inspect this screenshot."
                },
                {
                    "type": "image",
                    "source": {
                        "type": "base64",
                        "media_type": "image/png",
                        "data": "a".repeat(200_000)
                    }
                }
            ]
        }]
    });

    let estimated = estimate_kiro_prompt_input_tokens(&request);

    assert!(
        estimated < 1_000,
        "estimated input tokens should ignore inline image bytes, got {estimated}"
    );
}

#[test]
fn kiro_simulated_cache_enabled_defaults_to_false_when_missing() {
    assert!(!kiro_simulated_cache_enabled_from_provider_config(None));
    assert!(!kiro_simulated_cache_enabled_from_provider_config(Some(
        &serde_json::json!({})
    )));
    assert!(!kiro_simulated_cache_enabled_from_provider_config(Some(
        &serde_json::json!({"kiro": {}})
    )));
    assert!(!kiro_simulated_cache_enabled_from_provider_config(Some(
        &serde_json::json!({"kiro": {"simulated_cache_enabled": false}})
    )));
}

#[test]
fn kiro_simulated_cache_enabled_reads_nested_provider_config() {
    assert!(kiro_simulated_cache_enabled_from_provider_config(Some(
        &serde_json::json!({"kiro": {"simulated_cache_enabled": true}})
    )));
}

#[test]
fn kiro_simulated_cache_enabled_reads_report_context_flag() {
    assert!(!kiro_simulated_cache_enabled_from_report_context(None));
    assert!(!kiro_simulated_cache_enabled_from_report_context(Some(
        &serde_json::json!({})
    )));
    assert!(kiro_simulated_cache_enabled_from_report_context(Some(
        &serde_json::json!({"kiro_simulated_cache_enabled": true})
    )));
}
