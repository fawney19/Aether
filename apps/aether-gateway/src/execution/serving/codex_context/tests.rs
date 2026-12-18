use http::HeaderValue;
use serde_json::json;

use super::*;

#[test]
fn request_signals_are_captured_once_for_the_logical_turn() {
    let request = http::Request::builder()
        .header("thread-id", "header-thread")
        .body(())
        .expect("request should build");
    let (mut parts, _) = request.into_parts();
    let body = json!({
        "prompt_cache_key": "client-cache",
        "client_metadata": {
            "turn_id": "client-turn",
            "thread_id": "body-thread"
        }
    });

    let context = attach_codex_logical_turn_context(&mut parts, &body, "logical-turn");

    assert_eq!(context.logical_turn_id(), "logical-turn");
    assert_eq!(context.original_turn_id(), Some("client-turn"));
    assert_eq!(context.original_client_session_id(), Some("header-thread"));
    assert_eq!(context.original_prompt_cache_key(), Some("client-cache"));
    assert_eq!(
        parts.extensions.get::<ProviderOutboundRequestContext>(),
        Some(&context)
    );
}

#[test]
fn restored_context_wins_over_retry_request_signals() {
    let original = ProviderOutboundRequestContext::new("logical-turn", 1234)
        .with_original_turn_id("original-turn")
        .with_original_client_session_id("original-thread")
        .with_original_prompt_cache_key("original-cache");
    let request = http::Request::builder()
        .body(())
        .expect("request should build");
    let (mut parts, _) = request.into_parts();
    parts
        .headers
        .insert("thread-id", HeaderValue::from_static("retry-thread"));
    restore_codex_logical_turn_context(&mut parts, &original);

    let resolved = resolve_codex_fingerprint_context(
        &parts,
        &json!({
            "prompt_cache_key": "retry-cache",
            "client_metadata": {"turn_id": "retry-turn"}
        }),
    );

    assert_eq!(resolved, original);
    assert_eq!(resolved.turn_started_at_unix_ms(), 1234);
}

#[test]
fn generated_context_is_persisted_for_http_replanning() {
    let request = http::Request::builder()
        .header("session-id", "client-session")
        .body(())
        .expect("request should build");
    let (mut parts, _) = request.into_parts();
    let body = json!({
        "prompt_cache_key": "client-cache",
        "client_metadata": {"turn_id": "client-turn"}
    });

    let first = ensure_codex_fingerprint_context(&mut parts, &body);
    let second = resolve_codex_fingerprint_context(
        &parts,
        &json!({
            "prompt_cache_key": "retry-cache",
            "client_metadata": {"turn_id": "retry-turn"}
        }),
    );

    assert_eq!(second, first);
    assert_eq!(second.original_turn_id(), Some("client-turn"));
    assert_eq!(second.original_prompt_cache_key(), Some("client-cache"));
}

#[test]
fn installed_slot_reuses_context_across_cloned_parts() {
    let request = http::Request::builder()
        .body(())
        .expect("request should build");
    let (mut parts, _) = request.into_parts();
    install_codex_fingerprint_context_slot(&mut parts);
    let cloned_parts = parts.clone();

    let first = resolve_codex_fingerprint_context(
        &parts,
        &json!({
            "prompt_cache_key": "first-cache",
            "client_metadata": {"turn_id": "first-turn"}
        }),
    );
    let second = resolve_codex_fingerprint_context(
        &cloned_parts,
        &json!({
            "prompt_cache_key": "second-cache",
            "client_metadata": {"turn_id": "second-turn"}
        }),
    );

    assert_eq!(second, first);
    assert_eq!(second.original_turn_id(), Some("first-turn"));
    assert_eq!(second.original_prompt_cache_key(), Some("first-cache"));
}
