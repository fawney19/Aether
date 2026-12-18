use aether_provider_catalog::repository::{
    StoredProviderCatalogEndpoint, StoredProviderCatalogKey,
};
use serde_json::json;

use super::{
    aggregate_models_for_cache, apply_model_filters, build_models_fetch_url,
    build_models_fetch_url_for_client_version, merge_upstream_metadata,
    parse_codex_models_response_page, parse_models_response, parse_models_response_page,
    preset_models_for_provider, project_codex_models_for_legacy_cache,
    selected_models_fetch_endpoints, urls::build_gemini_models_url,
};

fn sample_endpoint(
    provider_id: &str,
    endpoint_id: &str,
    api_format: &str,
    base_url: &str,
) -> StoredProviderCatalogEndpoint {
    StoredProviderCatalogEndpoint::new(
        endpoint_id.to_string(),
        provider_id.to_string(),
        api_format.to_string(),
        None,
        None,
        true,
    )
    .expect("endpoint should build")
    .with_transport_fields(
        base_url.to_string(),
        None,
        None,
        None,
        None,
        None,
        None,
        None,
    )
    .expect("endpoint transport should build")
}

fn sample_key(provider_id: &str, key_id: &str, api_formats: &[&str]) -> StoredProviderCatalogKey {
    StoredProviderCatalogKey::new(
        key_id.to_string(),
        provider_id.to_string(),
        "primary".to_string(),
        "api_key".to_string(),
        None,
        true,
    )
    .expect("key should build")
    .with_transport_fields(
        Some(json!(api_formats)),
        "encrypted".to_string(),
        None,
        None,
        None,
        None,
        None,
        None,
        None,
    )
    .expect("key transport should build")
}

#[test]
fn apply_model_filters_respects_include_exclude_and_locked_models() {
    let filtered = apply_model_filters(
        &[
            "gpt-5".to_string(),
            "gpt-beta".to_string(),
            "claude-4".to_string(),
        ],
        vec!["locked-model".to_string()],
        vec!["gpt-*".to_string()],
        vec!["gpt-beta".to_string()],
    );
    assert_eq!(
        filtered,
        vec!["gpt-5".to_string(), "locked-model".to_string()]
    );
}

#[test]
fn aggregate_models_for_cache_merges_api_formats_and_sorts_by_model_id() {
    let aggregated = aggregate_models_for_cache(&[
        json!({"id":"zeta","api_formats":["openai:chat"]}),
        json!({"id":"alpha","api_formats":["openai:responses"]}),
        json!({"id":"alpha","api_formats":["openai:chat"]}),
    ]);
    assert_eq!(aggregated.len(), 2);
    assert_eq!(aggregated[0]["id"], "alpha");
    assert_eq!(aggregated[1]["id"], "zeta");
    assert_eq!(
        aggregated[0]["api_formats"],
        json!(["openai:chat", "openai:responses"])
    );
}

#[test]
fn aggregate_models_for_cache_orders_api_formats_by_canonical_priority() {
    let aggregated = aggregate_models_for_cache(&[
        json!({"id":"claude-sonnet-4-6","api_formats":["claude:messages"]}),
        json!({"id":"claude-sonnet-4-6","api_formats":["openai:responses"]}),
        json!({"id":"claude-sonnet-4-6","api_formats":["openai:chat"]}),
    ]);
    assert_eq!(aggregated.len(), 1);
    assert_eq!(
        aggregated[0]["api_formats"],
        json!(["openai:chat", "openai:responses", "claude:messages"])
    );
}

#[test]
fn aggregate_models_for_cache_preserves_legacy_api_format_field() {
    let aggregated = aggregate_models_for_cache(&[json!({
        "id":"gpt-5",
        "api_format":"openai:chat"
    })]);
    assert_eq!(aggregated.len(), 1);
    assert_eq!(aggregated[0]["api_formats"], json!(["openai:chat"]));
    assert!(aggregated[0].get("api_format").is_none());
}

#[test]
fn aggregate_models_for_cache_preserves_opaque_api_format_on_projected_cards() {
    let card = json!({
        "slug": "gpt-slug-only-future",
        "api_format": "opaque-upstream-protocol",
        "model_messages": {"instructions_template": "Future instructions"},
        "future_capability": {"opaque": true}
    });
    let cards = vec![card];
    let projected = project_codex_models_for_legacy_cache([("openai:responses", cards.as_slice())]);

    let aggregated = aggregate_models_for_cache(&projected);

    assert_eq!(aggregated.len(), 1);
    assert_eq!(aggregated[0]["id"], "gpt-slug-only-future");
    assert_eq!(aggregated[0]["api_format"], "opaque-upstream-protocol");
    assert_eq!(aggregated[0]["api_formats"], json!(["openai:responses"]));
    assert_eq!(aggregated[0]["future_capability"]["opaque"], true);
}

#[test]
fn build_gemini_models_url_preserves_base_query() {
    let url = build_gemini_models_url("https://generativelanguage.googleapis.com/v1beta?key=abc")
        .expect("gemini models url should build");
    assert_eq!(
        url,
        "https://generativelanguage.googleapis.com/v1beta/models?key=abc"
    );
}

#[test]
fn build_models_fetch_url_supports_openai_responses() {
    assert_eq!(
        build_models_fetch_url("openai", "openai:responses", "https://example.com"),
        Some((
            "https://example.com/models".to_string(),
            "openai:responses".to_string()
        ))
    );
}

#[test]
fn build_models_fetch_url_uses_codex_backend_models_endpoint() {
    let client_version = aether_ai_formats::codex_client_version();
    assert_eq!(
        build_models_fetch_url(
            "codex",
            "openai:responses",
            "https://chatgpt.com/backend-api/codex"
        ),
        Some((
            format!(
                "https://chatgpt.com/backend-api/codex/models?client_version={}",
                client_version
            ),
            "openai:responses".to_string()
        ))
    );
}

#[test]
fn build_models_fetch_url_uses_explicit_codex_client_version() {
    assert_eq!(
        build_models_fetch_url_for_client_version(
            "codex",
            "openai:responses",
            "https://chatgpt.com/backend-api/codex",
            Some("0.145.2"),
        ),
        Some((
            "https://chatgpt.com/backend-api/codex/models?client_version=0.145.2".to_string(),
            "openai:responses".to_string()
        ))
    );
}

#[test]
fn explicit_codex_client_version_cannot_inject_query_parameters() {
    let (url, _) = build_models_fetch_url_for_client_version(
        "codex",
        "openai:responses",
        "https://chatgpt.com/backend-api/codex",
        Some("0.145.2&admin=true#fragment"),
    )
    .expect("models URL should build");

    assert_eq!(
        url,
        "https://chatgpt.com/backend-api/codex/models?client_version=0.145.2%26admin%3Dtrue%23fragment"
    );
}

#[test]
fn explicit_codex_client_version_replaces_stale_base_query_value() {
    assert_eq!(
        build_models_fetch_url_for_client_version(
            "codex",
            "openai:responses",
            "https://chatgpt.com/backend-api/codex?feature=on&client_version=0.144.1",
            Some("0.145.2"),
        ),
        Some((
            "https://chatgpt.com/backend-api/codex/models?feature=on&client_version=0.145.2"
                .to_string(),
            "openai:responses".to_string()
        ))
    );
}

#[test]
fn explicit_codex_client_version_preserves_preencoded_base_query_values() {
    assert_eq!(
        build_models_fetch_url_for_client_version(
            "codex",
            "openai:responses",
            "https://chatgpt.com/backend-api/codex?feature=beta%2Bdesktop",
            Some("0.145.2"),
        ),
        Some((
            "https://chatgpt.com/backend-api/codex/models?feature=beta%2Bdesktop&client_version=0.145.2"
                .to_string(),
            "openai:responses".to_string()
        ))
    );
}

#[test]
fn explicit_codex_client_version_is_forwarded_through_compatible_proxy_roots() {
    assert_eq!(
        build_models_fetch_url_for_client_version(
            "codex",
            "openai:responses",
            "https://proxy.example.com/api?feature=on&client_version=0.144.1",
            Some("0.145.2"),
        ),
        Some((
            "https://proxy.example.com/api/models?feature=on&client_version=0.145.2".to_string(),
            "openai:responses".to_string()
        ))
    );
}

#[test]
fn build_models_fetch_url_supports_bigmodel_coding_paas_root() {
    assert_eq!(
        build_models_fetch_url(
            "openai",
            "openai:chat",
            "https://open.bigmodel.cn/api/coding/paas/v4"
        ),
        Some((
            "https://open.bigmodel.cn/api/coding/paas/v4/models".to_string(),
            "openai:chat".to_string()
        ))
    );
    assert_eq!(
        build_models_fetch_url(
            "codex",
            "openai:responses",
            "https://open.bigmodel.cn/api/coding/paas/v4"
        ),
        Some((
            "https://open.bigmodel.cn/api/coding/paas/v4/models".to_string(),
            "openai:responses".to_string()
        ))
    );
    assert_eq!(
        build_models_fetch_url_for_client_version(
            "codex",
            "openai:responses",
            "https://open.bigmodel.cn/api/coding/paas/v4?tenant=demo&client_version=0.144.1",
            Some("0.145.2"),
        ),
        Some((
            "https://open.bigmodel.cn/api/coding/paas/v4/models?tenant=demo&client_version=0.145.2"
                .to_string(),
            "openai:responses".to_string()
        ))
    );
}

#[test]
fn build_models_fetch_url_preserves_unversioned_api_root() {
    assert_eq!(
        build_models_fetch_url("openai", "openai:chat", "https://proxy.example.com/api"),
        Some((
            "https://proxy.example.com/api/models".to_string(),
            "openai:chat".to_string()
        ))
    );
    assert_eq!(
        build_models_fetch_url("openai", "openai:chat", "https://proxy.example.com/openai"),
        Some((
            "https://proxy.example.com/openai/models".to_string(),
            "openai:chat".to_string()
        ))
    );
    assert_eq!(
        build_models_fetch_url("openai", "openai:chat", "https://proxy.example.com"),
        Some((
            "https://proxy.example.com/models".to_string(),
            "openai:chat".to_string()
        ))
    );
    assert_eq!(
        build_models_fetch_url("openai", "openai:chat", "https://api.deepseek.com"),
        Some((
            "https://api.deepseek.com/models".to_string(),
            "openai:chat".to_string()
        ))
    );
    assert_eq!(
        build_models_fetch_url("codex", "openai:responses", "https://proxy.example.com/api"),
        Some((
            "https://proxy.example.com/api/models".to_string(),
            "openai:responses".to_string()
        ))
    );
    assert_eq!(
        build_models_fetch_url(
            "anthropic",
            "claude:messages",
            "https://proxy.example.com/api"
        ),
        Some((
            "https://proxy.example.com/api/models".to_string(),
            "claude:messages".to_string()
        ))
    );
}

#[test]
fn build_models_fetch_url_uses_deepseek_openai_models_for_anthropic_base() {
    assert_eq!(
        build_models_fetch_url(
            "custom",
            "claude:messages",
            "https://api.deepseek.com/anthropic"
        ),
        Some((
            "https://api.deepseek.com/models".to_string(),
            "claude:messages".to_string()
        ))
    );
}

#[test]
fn parse_models_response_normalizes_openai_payload() {
    let parsed = parse_models_response(
        "openai:chat",
        &json!({"data": [{"id": "gpt-5"}, {"id": "gpt-5"}]}),
    )
    .expect("response should parse");
    assert_eq!(parsed.fetched_model_ids, vec!["gpt-5".to_string()]);
    assert_eq!(
        parsed.cached_models[0]["api_formats"],
        json!(["openai:chat"])
    );
}

#[test]
fn parse_models_response_accepts_codex_models_array_payload() {
    let parsed = parse_models_response(
        "openai:responses",
        &json!({"models": [{"id": "gpt-5-codex"}, {"slug": "gpt-5.4"}]}),
    )
    .expect("response should parse");
    assert_eq!(
        parsed.fetched_model_ids,
        vec!["gpt-5-codex".to_string(), "gpt-5.4".to_string()]
    );
    assert_eq!(
        parsed.cached_models[0]["api_formats"],
        json!(["openai:responses"])
    );
}

#[test]
fn parse_models_response_preserves_gpt_5_6_model_card_capabilities() {
    let card = json!({
        "slug": "gpt-5.6-sol",
        "default_reasoning_level": "low",
        "supported_reasoning_levels": [
            {"effort": "low"},
            {"effort": "max"},
            {"effort": "ultra"}
        ],
        "multi_agent_version": "v2",
        "supports_image_detail_original": true,
        "future_capability": {"mode": "preserve-me"}
    });
    let parsed = parse_models_response("openai:responses", &json!({"models": [card]}))
        .expect("Codex model card should parse");

    let cached = &parsed.cached_models[0];
    assert_eq!(cached["id"], "gpt-5.6-sol");
    assert_eq!(cached["default_reasoning_level"], "low");
    assert_eq!(cached["supported_reasoning_levels"][2]["effort"], "ultra");
    assert_eq!(cached["multi_agent_version"], "v2");
    assert_eq!(cached["supports_image_detail_original"], true);
    assert_eq!(cached["future_capability"]["mode"], "preserve-me");
    assert_eq!(cached["api_formats"], json!(["openai:responses"]));
}

#[test]
fn strict_codex_parser_preserves_opaque_cards_without_cache_projection() {
    let card = json!({
        "id": "gpt-future-dynamic",
        "slug": "gpt-future-dynamic",
        "api_format": "future-protocol-field",
        "model_messages": {"instructions_template": "Future instructions"},
        "available_in_plans": ["plus"],
        "future_capability": {"opaque": true}
    });
    let parsed = parse_codex_models_response_page(&json!({"models": [card.clone()]}))
        .expect("opaque Codex card should parse");

    assert_eq!(parsed.fetched_model_ids, vec!["gpt-future-dynamic"]);
    assert_eq!(parsed.cached_models, vec![card]);
}

#[test]
fn codex_legacy_projector_adds_internal_identity_and_only_successful_endpoint_formats() {
    let card = json!({
        "id": "opaque-upstream-id",
        "slug": "gpt-slug-only-future",
        "api_format": "opaque-upstream-protocol",
        "api_formats": ["opaque-upstream-format-list"],
        "model_messages": {"instructions_template": "Future instructions"},
        "future_capability": {"opaque": true}
    });
    let cards = vec![card.clone()];

    let projected = project_codex_models_for_legacy_cache([
        ("openai:responses", cards.as_slice()),
        ("openai:chat", cards.as_slice()),
    ]);

    assert_eq!(cards, vec![card]);
    assert_eq!(projected.len(), 1);
    assert_eq!(projected[0]["id"], "gpt-slug-only-future");
    assert_eq!(
        projected[0]["api_formats"],
        json!(["openai:chat", "openai:responses"])
    );
    assert_eq!(projected[0]["api_format"], "opaque-upstream-protocol");
    assert_eq!(
        projected[0]["model_messages"]["instructions_template"],
        "Future instructions"
    );
    assert_eq!(projected[0]["future_capability"]["opaque"], true);
}

#[test]
fn strict_codex_parser_rejects_empty_models_array() {
    let error = parse_codex_models_response_page(&json!({"models": []}))
        .expect_err("empty Codex catalog must fail");

    assert!(error.contains("no models"));
}

#[test]
fn strict_codex_parser_merges_only_exact_duplicate_cards() {
    let card = json!({
        "id": "gpt-future-duplicate",
        "slug": "gpt-future-duplicate",
        "model_messages": {"instructions_template": "Opaque instructions"},
        "future_capability": {"opaque": true}
    });
    let parsed = parse_codex_models_response_page(&json!({
        "models": [card.clone(), card.clone()]
    }))
    .expect("exact duplicate Codex cards should merge");

    assert_eq!(parsed.fetched_model_ids, vec!["gpt-future-duplicate"]);
    assert_eq!(parsed.cached_models, vec![card]);
}

#[test]
fn strict_codex_parser_rejects_same_or_cross_identity_conflicts() {
    let conflicts = [
        json!({
            "models": [
                {"id": "gpt-conflict", "slug": "gpt-conflict", "future": 1},
                {"id": "gpt-conflict", "slug": "gpt-conflict", "future": 2}
            ]
        }),
        json!({
            "models": [
                {"id": "gpt-id-one", "slug": "gpt-cross-identity", "future": 1},
                {"id": "gpt-cross-identity", "slug": "gpt-slug-two", "future": 2}
            ]
        }),
    ];

    for body in conflicts {
        let error = parse_codex_models_response_page(&body)
            .expect_err("ambiguous Codex identities must fail");
        assert!(error.contains("conflicting cards"));
    }
}

#[test]
fn strict_codex_parser_rejects_non_object_or_synthetic_identity_cards() {
    for body in [
        json!({"models": ["gpt-future-dynamic"]}),
        json!({"models": [{"model": "gpt-future-dynamic"}]}),
        json!({"models": [{"name": "gpt-future-dynamic"}]}),
        json!({"models": [{"slug": " gpt-future-dynamic "}]}),
    ] {
        assert!(parse_codex_models_response_page(&body).is_err());
    }
}

#[test]
fn strict_codex_parser_does_not_impose_an_ascii_symbol_allowlist_on_identities() {
    let card = json!({
        "slug": "gpt+future@dynamic",
        "model_messages": {"instructions_template": "Future instructions"}
    });
    let parsed = parse_codex_models_response_page(&json!({"models": [card.clone()]}))
        .expect("future identity punctuation should remain opaque");

    assert_eq!(parsed.fetched_model_ids, vec!["gpt+future@dynamic"]);
    assert_eq!(parsed.cached_models, vec![card]);
}

#[test]
fn parse_models_response_page_reads_claude_pagination_state() {
    let parsed = parse_models_response_page(
        "claude:messages",
        &json!({
            "data": [{"id": "claude-sonnet-4"}],
            "has_more": true,
            "last_id": "cursor-2"
        }),
    )
    .expect("response should parse");
    assert!(parsed.has_more);
    assert_eq!(parsed.next_after_id.as_deref(), Some("cursor-2"));
}

#[test]
fn selected_models_fetch_endpoints_prefers_chat_then_responses() {
    let key = sample_key("provider-1", "key-1", &["openai:chat", "openai:responses"]);
    let endpoints = vec![
        sample_endpoint(
            "provider-1",
            "endpoint-responses",
            "openai:responses",
            "https://example.com",
        ),
        sample_endpoint(
            "provider-1",
            "endpoint-compact",
            "openai:responses:compact",
            "https://example.com",
        ),
        sample_endpoint(
            "provider-1",
            "endpoint-chat",
            "openai:chat",
            "https://example.com",
        ),
    ];
    let selected = selected_models_fetch_endpoints(&endpoints, &key);
    assert_eq!(selected.len(), 1);
    assert_eq!(selected[0].id, "endpoint-chat");

    let key = sample_key("provider-1", "key-1", &["openai:responses"]);
    let endpoints = vec![
        sample_endpoint(
            "provider-1",
            "endpoint-compact",
            "openai:responses:compact",
            "https://example.com",
        ),
        sample_endpoint(
            "provider-1",
            "endpoint-responses",
            "openai:responses",
            "https://example.com",
        ),
    ];
    let selected = selected_models_fetch_endpoints(&endpoints, &key);
    assert_eq!(selected.len(), 1);
    assert_eq!(selected[0].id, "endpoint-responses");
}

#[test]
fn merge_upstream_metadata_keeps_existing_reset_time_for_returned_models() {
    let merged = merge_upstream_metadata(
        Some(&json!({
            "antigravity": {
                "quota_groups": [{
                    "display_name": "Claude and GPT models",
                    "buckets": [{"bucket_id": "3p-5h", "window": "5h"}]
                }],
                "quota_groups_updated_at": 1_777_000_000u64,
                "quota_by_model": {
                    "gemini-2.5-pro": {
                        "remaining_fraction": 0.3,
                        "reset_time": "2026-04-12T00:00:00Z"
                    },
                    "stale-model": {
                        "remaining_fraction": 0.1,
                        "reset_time": "old"
                    }
                }
            }
        })),
        &json!({
            "antigravity": {
                "quota_by_model": {
                    "gemini-2.5-pro": {
                        "remaining_fraction": 0.6
                    }
                }
            }
        }),
    );
    assert_eq!(
        merged["antigravity"]["quota_by_model"]["gemini-2.5-pro"]["reset_time"],
        "2026-04-12T00:00:00Z"
    );
    assert!(merged["antigravity"]["quota_by_model"]
        .get("stale-model")
        .is_none());
    assert_eq!(
        merged["antigravity"]["quota_groups"][0]["buckets"][0]["bucket_id"],
        "3p-5h"
    );
    assert_eq!(
        merged["antigravity"]["quota_groups_updated_at"],
        json!(1_777_000_000u64)
    );
}

#[test]
fn preset_models_cover_codex_catalog() {
    let models = preset_models_for_provider("codex").expect("preset models should exist");
    let model_ids = models
        .iter()
        .map(|model| model["id"].as_str().expect("model id"))
        .collect::<Vec<_>>();
    assert_eq!(
        model_ids,
        vec![
            "gpt-6-astra",
            "gpt-6.1-sol",
            "gpt-6-sol",
            "gpt-6-luna",
            "gpt-5.6-sol",
            "gpt-5.6-terra",
            "gpt-5.6-luna",
            "gpt-daybreak-blue-latest",
            "gpt-daybreak-red-latest",
            "gpt-5.5",
            "codex-auto-review",
            "gpt-5.4",
            "gpt-5.4-mini",
            "gpt-5.2",
        ]
    );
    let sol = models
        .iter()
        .find(|model| model["id"] == "gpt-5.6-sol")
        .expect("Sol preset");
    assert_eq!(sol["default_reasoning_level"], "low");
    assert_eq!(
        sol["supported_reasoning_levels"]
            .as_array()
            .expect("reasoning levels")
            .iter()
            .filter_map(|level| level["effort"].as_str())
            .collect::<Vec<_>>(),
        vec!["low", "medium", "high", "xhigh", "max", "ultra"]
    );
    assert_eq!(sol["multi_agent_version"], "v2");
    assert_eq!(sol["supports_image_detail_original"], true);
    assert_eq!(sol["context_window"], 272_000);

    for model_id in ["gpt-5.6-sol", "gpt-5.6-terra", "gpt-5.6-luna"] {
        let model = models
            .iter()
            .find(|model| model["id"] == model_id)
            .expect("GPT-5.6 Codex preset");
        assert_eq!(model["shell_type"], "shell_command");
        assert_eq!(model["comp_hash"], "3000");
        assert_eq!(model["experimental_supported_tools"], json!([]));
        assert_eq!(model["tool_mode"], "code_mode_only");
        assert_eq!(model["prefer_websockets"], true);
        assert!(model.get("reasoning_summary_format").is_none());
        assert_eq!(model["truncation_policy"]["limit"], 10_000);
        assert_eq!(model["minimal_client_version"], "0.144.0");
        assert!(model.get("effective_context_window_percent").is_none());
    }

    let luna = models
        .iter()
        .find(|model| model["id"] == "gpt-5.6-luna")
        .expect("Luna preset");
    assert_eq!(luna["default_reasoning_level"], "medium");
    assert_eq!(luna["multi_agent_version"], "v1");
    assert!(!luna["supported_reasoning_levels"]
        .as_array()
        .expect("reasoning levels")
        .iter()
        .any(|level| level["effort"] == "ultra"));

    let auto_review = models
        .iter()
        .find(|model| model["id"] == "codex-auto-review")
        .expect("Codex auto review preset");
    assert_eq!(auto_review["visibility"], "hide");
    assert_eq!(auto_review["supported_in_api"], true);
    assert_eq!(auto_review["default_reasoning_level"], "medium");
    assert_eq!(auto_review["default_reasoning_summary"], "none");
    assert_eq!(auto_review["use_responses_lite"], true);
}

#[test]
fn preset_models_cover_kiro_catalog() {
    let models = preset_models_for_provider("kiro").expect("preset models should exist");
    let model_ids = models
        .iter()
        .map(|model| model["id"].as_str().expect("model id"))
        .collect::<Vec<_>>();
    assert_eq!(
        model_ids,
        vec![
            "auto",
            "claude-opus-4.7",
            "claude-opus-4.6",
            "claude-sonnet-4.6",
            "claude-opus-4.5",
            "claude-sonnet-4.5",
            "claude-sonnet-4",
            "claude-haiku-4.5",
            "deepseek-3.2",
            "minimax-m2.5",
            "minimax-m2.1",
            "glm-5",
            "qwen3-coder-next",
        ]
    );
    assert!(models
        .iter()
        .all(|model| model["api_formats"] == json!(["claude:messages"])));
}

#[test]
fn preset_models_cover_grok_non_video_catalog() {
    let models = preset_models_for_provider("grok").expect("preset models should exist");
    let model_ids = models
        .iter()
        .map(|model| model["id"].as_str().expect("model id"))
        .collect::<Vec<_>>();
    assert_eq!(
        model_ids,
        vec![
            "grok-4.20-0309-non-reasoning",
            "grok-4.20-0309",
            "grok-4.20-0309-reasoning",
            "grok-4.20-0309-non-reasoning-super",
            "grok-4.20-0309-super",
            "grok-4.20-0309-reasoning-super",
            "grok-4.20-0309-non-reasoning-heavy",
            "grok-4.20-0309-heavy",
            "grok-4.20-0309-reasoning-heavy",
            "grok-4.20-multi-agent-0309",
            "grok-4.20-auto",
            "grok-4.20-fast",
            "grok-4.20-expert",
            "grok-4.20-heavy",
            "grok-4.3-beta",
            "grok-imagine-image-lite",
            "grok-imagine-image",
            "grok-imagine-image-pro",
            "grok-imagine-image-edit",
        ]
    );
    assert!(!model_ids.contains(&"grok-imagine-video"));
    assert_eq!(models[0]["api_formats"], json!(["openai:chat"]));
    assert_eq!(models[10]["api_formats"], json!(["openai:chat"]));
    assert_eq!(models[15]["api_formats"], json!(["openai:image"]));
    assert_eq!(models[18]["api_formats"], json!(["openai:image"]));
}

#[test]
fn preset_models_cover_xai_cli_catalog() {
    let models = preset_models_for_provider("xai").expect("preset models should exist");
    let model_ids = models
        .iter()
        .map(|model| model["id"].as_str().expect("model id"))
        .collect::<Vec<_>>();
    assert_eq!(
        model_ids,
        vec![
            "grok-4.6",
            "grok-build-0.1",
            "grok-4.5",
            "grok-4.3",
            "grok-4.20-0309-reasoning",
            "grok-4.20-0309-non-reasoning",
            "grok-4.20-multi-agent-0309",
            "grok-3-mini",
            "grok-3-mini-fast",
            "grok-composer-2.5-fast",
            "grok-imagine-image",
            "grok-imagine-image-quality",
            "grok-imagine-video",
            "grok-imagine-video-1.5",
        ]
    );
    assert!(models.iter().all(|model| model["owned_by"] == json!("xai")));
    assert_eq!(models[0]["api_formats"], json!(["openai:responses"]));
    assert_eq!(models[10]["api_formats"], json!(["openai:image"]));
    assert_eq!(models[12]["api_formats"], json!(["openai:video"]));
    assert!(models
        .iter()
        .any(|model| model["id"] == "grok-imagine-image"));
}
