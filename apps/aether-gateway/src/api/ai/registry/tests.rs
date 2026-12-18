use axum::http::{HeaderMap, HeaderValue};

use super::{
    admin_endpoint_signature_parts, public_api_format_local_path, realtime_query_is_codex_live,
    AI_POST_ROUTE_PATTERNS,
};

#[test]
fn registers_and_dispatches_realtime_live_aliases() {
    assert!(AI_POST_ROUTE_PATTERNS.contains(&"/v1/realtime/calls"));
    let no_headers = HeaderMap::new();
    assert!(realtime_query_is_codex_live(
        Some("intent=quicksilver&call_id=rtc_opaque"),
        &no_headers
    ));
    assert!(realtime_query_is_codex_live(
        Some("intent=quicksilver&c%61ll_id=rtc_encoded"),
        &no_headers
    ));
    assert!(!realtime_query_is_codex_live(
        Some("c%61ll_id=rtc_encoded"),
        &no_headers
    ));
    assert!(!realtime_query_is_codex_live(None, &no_headers));
    assert!(!realtime_query_is_codex_live(Some("call_id="), &no_headers));
    assert!(!realtime_query_is_codex_live(
        Some("call_id=%20"),
        &no_headers
    ));
    assert!(realtime_query_is_codex_live(
        Some("intent=quicksilver&model=gpt-realtime-1.5"),
        &no_headers
    ));
    assert!(!realtime_query_is_codex_live(
        Some("model=gpt-realtime-1.5"),
        &no_headers
    ));
    assert!(!realtime_query_is_codex_live(
        Some("intent=other&model=gpt-realtime-1.5"),
        &no_headers
    ));
    assert!(!realtime_query_is_codex_live(
        Some("intent=quicksilver&intent=other&model=gpt-realtime-1.5"),
        &no_headers
    ));
    let mut codex_v2_headers = HeaderMap::new();
    codex_v2_headers.insert("originator", HeaderValue::from_static("codex_work_desktop"));
    assert!(realtime_query_is_codex_live(
        Some("model=gpt-live-1-codex"),
        &codex_v2_headers
    ));
    assert!(!realtime_query_is_codex_live(
        Some("call_id=rtc_ordinary&model=gpt-live-1-codex"),
        &codex_v2_headers
    ));
    assert!(!realtime_query_is_codex_live(
        Some("call_id=rtc_one&call_id=rtc_two"),
        &codex_v2_headers
    ));
    let mut ordinary_headers = HeaderMap::new();
    ordinary_headers.insert("originator", HeaderValue::from_static("openai-python"));
    assert!(!realtime_query_is_codex_live(
        Some("model=gpt-realtime-1.5"),
        &ordinary_headers
    ));
}

#[test]
fn supports_data_api_endpoint_signatures_and_public_paths() {
    for (api_format, family, kind, path) in [
        ("openai:embedding", "openai", "embedding", "/v1/embeddings"),
        (
            "gemini:interactions",
            "gemini",
            "interactions",
            "/v1/interactions",
        ),
        (
            "gemini:embedding",
            "gemini",
            "embedding",
            "/v1beta/models/{model}:{action}",
        ),
        ("jina:embedding", "jina", "embedding", "/v1/embeddings"),
        ("doubao:embedding", "doubao", "embedding", "/v1/embeddings"),
        (
            "aliyun:multimodal_embedding",
            "aliyun",
            "multimodal_embedding",
            "/api/v1/services/embeddings/multimodal-embedding/multimodal-embedding",
        ),
        ("openai:rerank", "openai", "rerank", "/v1/rerank"),
        ("openai:search", "openai", "search", "/v1/alpha/search"),
        ("openai:realtime", "openai", "realtime", "/v1/realtime"),
        ("codex:live", "codex", "live", "/v1/live"),
        ("jina:rerank", "jina", "rerank", "/v1/rerank"),
    ] {
        assert_eq!(
            admin_endpoint_signature_parts(api_format),
            Some((api_format, family, kind))
        );
        assert_eq!(public_api_format_local_path(api_format), path);
    }
}
