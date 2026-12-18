use super::{
    normalize_allow_auth_channel_mismatch_formats, normalize_api_format_json_object_keys,
    normalize_api_format_list, normalize_auth_type, normalize_auth_type_by_format,
    normalize_chat_pii_redaction_config, normalize_pool_advanced_config,
    normalize_provider_type_input, normalize_rate_multipliers,
    reconcile_allow_auth_channel_mismatch_formats, remove_responses_websocket_enabled,
    set_responses_websocket_enabled, validate_responses_websocket_config,
    validate_vertex_api_formats,
};
use serde_json::json;

#[test]
fn normalize_pool_advanced_preserves_empty_object() {
    assert_eq!(
        normalize_pool_advanced_config(Some(json!({}))).expect("empty object should normalize"),
        Some(json!({}))
    );
}

#[test]
fn rate_multipliers_require_non_negative_finite_numbers() {
    assert_eq!(
        normalize_rate_multipliers(Some(json!({" OPENAI:RESPONSES ": 1.25})))
            .expect("valid multiplier should normalize"),
        Some(json!({"openai:responses": 1.25}))
    );
    for value in [
        json!({"openai:responses": -0.1}),
        json!({"openai:responses": "1.0"}),
    ] {
        assert!(normalize_rate_multipliers(Some(value)).is_err());
    }
}

#[test]
fn normalize_pool_advanced_rejects_legacy_booleans() {
    assert_eq!(
        normalize_pool_advanced_config(Some(json!(true))).unwrap_err(),
        "pool_advanced 必须是 JSON 对象"
    );
    assert_eq!(
        normalize_pool_advanced_config(Some(json!(false))).unwrap_err(),
        "pool_advanced 必须是 JSON 对象"
    );
}

#[test]
fn normalize_chat_pii_redaction_requires_enabled_boolean_only() {
    assert_eq!(
        normalize_chat_pii_redaction_config(Some(json!({ "enabled": true })))
            .expect("chat pii redaction should normalize"),
        Some(json!({ "enabled": true }))
    );
    assert_eq!(
        normalize_chat_pii_redaction_config(Some(
            json!({ "enabled": true, "entities": ["email"] })
        ))
        .unwrap_err(),
        "chat_pii_redaction 仅支持 enabled 布尔配置"
    );
    assert_eq!(
        normalize_chat_pii_redaction_config(Some(json!({ "enabled": "yes" }))).unwrap_err(),
        "chat_pii_redaction.enabled 必须是布尔值"
    );
}

#[test]
fn responses_websocket_setting_is_available_to_explicitly_enabled_providers() {
    let mut config = serde_json::Map::new();
    set_responses_websocket_enabled(&mut config, true)
        .expect("Responses setting should be accepted");
    assert_eq!(
        config.get("responses_websocket"),
        Some(&json!({"enabled": true}))
    );
    validate_responses_websocket_config(&config).expect("Responses setting should validate");

    remove_responses_websocket_enabled(&mut config);
    assert!(config.get("responses_websocket").is_none());
}

#[test]
fn normalize_auth_type_supports_bearer() {
    assert_eq!(
        normalize_auth_type(Some("bearer")).expect("bearer should normalize"),
        "bearer"
    );
}

#[test]
fn normalize_provider_type_supports_chatgpt_web() {
    assert_eq!(
        normalize_provider_type_input(" ChatGPT_Web ").expect("type should normalize"),
        "chatgpt_web"
    );
}

#[test]
fn normalize_provider_type_supports_grok() {
    assert_eq!(
        normalize_provider_type_input(" Grok ").expect("type should normalize"),
        "grok"
    );
}

#[test]
fn normalize_provider_type_supports_xai() {
    assert_eq!(
        normalize_provider_type_input(" xAI ").expect("type should normalize"),
        "xai"
    );
}

#[test]
fn normalize_api_format_list_dedupes_canonical_formats() {
    assert_eq!(
        normalize_api_format_list(vec![
            "claude:messages".to_string(),
            "claude:messages".to_string(),
            "gemini:generate_content".to_string(),
            "openai:image".to_string(),
        ]),
        vec![
            "claude:messages".to_string(),
            "gemini:generate_content".to_string(),
            "openai:image".to_string(),
        ]
    );
}

#[test]
fn normalize_api_format_json_object_keys_keeps_canonical_keys() {
    assert_eq!(
        normalize_api_format_json_object_keys(
            Some(json!({
                "claude:messages": 2,
                "gemini:generate_content": 3,
                "openai:video": 4
            })),
            "rate_multipliers",
        )
        .expect("object should normalize"),
        Some(json!({
            "claude:messages": 2,
            "gemini:generate_content": 3,
            "openai:video": 4
        }))
    );
}

#[test]
fn normalize_auth_type_by_format_accepts_per_format_bearer_override() {
    assert_eq!(
        normalize_auth_type_by_format(
            Some(json!({
                "claude:messages": "bearer",
                "gemini:generate_content": "api-key"
            })),
            "auth_type_by_format",
            &[
                "claude:messages".to_string(),
                "gemini:generate_content".to_string(),
            ],
        )
        .expect("auth map should normalize"),
        Some(json!({
            "claude:messages": "bearer",
            "gemini:generate_content": "api_key"
        }))
    );
}

#[test]
fn normalize_allow_auth_channel_mismatch_formats_preserves_explicit_empty_array() {
    assert_eq!(
        normalize_allow_auth_channel_mismatch_formats(
            Some(Vec::new()),
            "allow_auth_channel_mismatch_formats",
            &["claude:messages".to_string()],
        )
        .expect("empty array should normalize"),
        Some(json!([]))
    );
}

#[test]
fn normalize_allow_auth_channel_mismatch_formats_normalizes_and_dedupes_values() {
    assert_eq!(
        normalize_allow_auth_channel_mismatch_formats(
            Some(vec![
                "claude:messages".to_string(),
                "CLAUDE:MESSAGES".to_string(),
                " claude:messages ".to_string(),
            ]),
            "allow_auth_channel_mismatch_formats",
            &["claude:messages".to_string()],
        )
        .expect("format list should normalize"),
        Some(json!(["claude:messages"]))
    );
}

#[test]
fn reconcile_allow_auth_channel_mismatch_formats_keeps_only_selected_formats() {
    assert_eq!(
        reconcile_allow_auth_channel_mismatch_formats(
            Some(vec![
                "OPENAI:EMBEDDING".to_string(),
                "gemini:generate_content".to_string(),
                " GEMINI:GENERATE_CONTENT ".to_string(),
            ]),
            &["gemini:generate_content".to_string()],
        ),
        Some(json!(["gemini:generate_content"]))
    );
    assert_eq!(
        reconcile_allow_auth_channel_mismatch_formats(
            Some(vec!["openai:embedding".to_string()]),
            &["gemini:generate_content".to_string()],
        ),
        Some(json!([]))
    );
}

#[test]
fn validate_vertex_api_formats_rejects_unimplemented_anthropic_transport() {
    assert!(validate_vertex_api_formats(
        "vertex_ai",
        "service_account",
        &["claude:messages".to_string()],
    )
    .is_err());
}

#[test]
fn validate_vertex_api_formats_allows_gemini_embedding() {
    assert!(validate_vertex_api_formats(
        "vertex_ai",
        "api_key",
        &[
            "gemini:generate_content".to_string(),
            "gemini:embedding".to_string()
        ],
    )
    .is_ok());
    assert!(validate_vertex_api_formats(
        "vertex_ai",
        "service_account",
        &[
            "gemini:generate_content".to_string(),
            "gemini:embedding".to_string()
        ],
    )
    .is_ok());
}
