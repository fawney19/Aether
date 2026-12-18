use super::{
    endpoint_config_forces_body_stream_field, enforce_provider_body_stream_policy,
    extract_requested_model_from_request, extract_standard_requested_model,
    force_upstream_streaming_for_provider, resolve_upstream_is_stream_for_provider,
    RequestedModelFamily,
};
use axum::http::Request;
use serde_json::json;

#[test]
fn forces_streaming_for_codex_openai_responses() {
    assert!(force_upstream_streaming_for_provider(
        "codex",
        "openai:responses"
    ));
    assert!(!force_upstream_streaming_for_provider(
        "codex",
        "openai:responses:compact"
    ));
}

#[test]
fn does_not_force_streaming_for_compact_or_other_provider_types() {
    assert!(!force_upstream_streaming_for_provider(
        "codex",
        "openai:responses:compact"
    ));
    assert!(!force_upstream_streaming_for_provider(
        "codex",
        "openai:responses:compact"
    ));
    assert!(!force_upstream_streaming_for_provider(
        "openai",
        "openai:responses"
    ));
}

#[test]
fn resolves_endpoint_upstream_stream_policy_with_provider_hard_constraints() {
    assert!(resolve_upstream_is_stream_for_provider(
        Some(&json!({"upstream_stream_policy": "force_stream"})),
        "openai",
        "openai:chat",
        false,
        false,
    ));
    assert!(!resolve_upstream_is_stream_for_provider(
        Some(&json!({"upstream_stream_policy": "force_non_stream"})),
        "openai",
        "openai:chat",
        true,
        false,
    ));
    assert!(resolve_upstream_is_stream_for_provider(
        Some(&json!({"upstream_stream_policy": "auto"})),
        "openai",
        "openai:chat",
        true,
        false,
    ));
    assert!(resolve_upstream_is_stream_for_provider(
        Some(&json!({"upstream_stream_policy": "force_non_stream"})),
        "codex",
        "openai:responses",
        true,
        false,
    ));
    assert!(!resolve_upstream_is_stream_for_provider(
        Some(&json!({"upstream_stream_policy": "force_stream"})),
        "codex",
        "openai:image",
        true,
        true,
    ));
    assert!(!resolve_upstream_is_stream_for_provider(
        Some(&json!({"upstream_stream_policy": "force_stream"})),
        "codex",
        "openai:responses:compact",
        true,
        true,
    ));
    assert!(!resolve_upstream_is_stream_for_provider(
        Some(&json!({"upstream_stream_policy": "force_stream"})),
        "custom",
        "openai:responses:compact",
        true,
        true,
    ));
}

#[test]
fn enforces_provider_body_stream_policy_for_body_and_streamless_formats() {
    let mut openai_chat = json!({"stream": true});
    enforce_provider_body_stream_policy(&mut openai_chat, "openai:chat", false, false);
    assert_eq!(openai_chat.get("stream"), Some(&json!(false)));

    let mut ordinary_sync = json!({"messages": []});
    enforce_provider_body_stream_policy(&mut ordinary_sync, "openai:chat", false, false);
    assert!(ordinary_sync.get("stream").is_none());

    let mut compact = json!({"stream": true});
    enforce_provider_body_stream_policy(&mut compact, "openai:responses:compact", true, true);
    assert!(compact.get("stream").is_none());
}

#[test]
fn detects_endpoint_configs_that_force_body_stream_field() {
    assert!(endpoint_config_forces_body_stream_field(Some(
        &json!({"upstream_stream_policy": "force_stream"})
    )));
    assert!(endpoint_config_forces_body_stream_field(Some(
        &json!({"upstream_stream_policy": "force_non_stream"})
    )));
    assert!(!endpoint_config_forces_body_stream_field(Some(
        &json!({"upstream_stream_policy": "auto"})
    )));
    assert!(!endpoint_config_forces_body_stream_field(None));
}

#[test]
fn extracts_standard_requested_model_from_request_body() {
    let requested_model =
        extract_standard_requested_model(&json!({ "model": " claude-sonnet-4 " }));

    assert_eq!(requested_model.as_deref(), Some("claude-sonnet-4"));
}

#[test]
fn request_family_helper_delegates_standard_model_extraction() {
    let request = Request::builder()
        .uri("https://example.test/v1/chat/completions")
        .body(())
        .expect("request should build");
    let (parts, _) = request.into_parts();

    let requested_model = extract_requested_model_from_request(
        &parts,
        &json!({ "model": " claude-sonnet-4 " }),
        RequestedModelFamily::Standard,
    );

    assert_eq!(requested_model.as_deref(), Some("claude-sonnet-4"));
}

#[test]
fn extracts_gemini_requested_model_from_request_path() {
    let request = Request::builder()
        .uri("https://example.test/v1beta/models/gemini-2.5-pro:streamGenerateContent?alt=sse")
        .body(())
        .expect("request should build");
    let (parts, _) = request.into_parts();

    let requested_model =
        extract_requested_model_from_request(&parts, &json!({}), RequestedModelFamily::Gemini);

    assert_eq!(requested_model.as_deref(), Some("gemini-2.5-pro"));
}
