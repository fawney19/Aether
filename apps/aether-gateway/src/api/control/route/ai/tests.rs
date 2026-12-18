use axum::http::header::{CONNECTION, UPGRADE};
use axum::http::{HeaderMap, HeaderValue, Method};

use super::classify_ai_public_route;

#[test]
fn classifies_websocket_upgrade_on_responses_route() {
    let mut headers = HeaderMap::new();
    headers.insert(CONNECTION, HeaderValue::from_static("keep-alive, Upgrade"));
    headers.insert(UPGRADE, HeaderValue::from_static("websocket"));

    let route = classify_ai_public_route(&Method::GET, "/v1/responses", None, &headers)
        .expect("Responses WebSocket should be an AI public route");
    assert_eq!(route.route_class, "ai_public");
    assert_eq!(route.route_family, "openai");
    assert_eq!(route.route_kind, "responses");
    assert_eq!(route.auth_endpoint_signature, "openai:responses");
}

#[test]
fn does_not_classify_plain_get_as_responses_websocket() {
    assert!(
        classify_ai_public_route(&Method::GET, "/v1/responses", None, &HeaderMap::new()).is_none()
    );
}

#[test]
fn classifies_only_websocket_upgrade_on_realtime_route() {
    let mut headers = HeaderMap::new();
    headers.insert(CONNECTION, HeaderValue::from_static("keep-alive, Upgrade"));
    headers.insert(UPGRADE, HeaderValue::from_static("websocket"));

    let route = classify_ai_public_route(
        &Method::GET,
        "/v1/realtime",
        Some("model=gpt-realtime-2.1"),
        &headers,
    )
    .expect("Realtime WebSocket should be an AI public route");
    assert_eq!(route.route_class, "ai_public");
    assert_eq!(route.route_family, "openai");
    assert_eq!(route.route_kind, "realtime");
    assert_eq!(route.auth_endpoint_signature, "openai:realtime");
    assert!(route.execution_runtime_candidate);

    let mut codex_v2_headers = headers.clone();
    codex_v2_headers.insert("originator", HeaderValue::from_static("codex_work_desktop"));
    let codex_v2 = classify_ai_public_route(
        &Method::GET,
        "/v1/realtime",
        Some("model=gpt-live-1-codex"),
        &codex_v2_headers,
    )
    .expect("Codex realtime v2 should use the Live route");
    assert_eq!(codex_v2.route_family, "codex");
    assert_eq!(codex_v2.auth_endpoint_signature, "codex:live");

    let mut codex_cli_headers = headers.clone();
    codex_cli_headers.insert("originator", HeaderValue::from_static("codex_cli_rs"));
    let codex_cli_v2 = classify_ai_public_route(
        &Method::GET,
        "/v1/realtime",
        Some("model=gpt-live-1-codex"),
        &codex_cli_headers,
    )
    .expect("Codex CLI realtime v2 should use the Live route");
    assert_eq!(codex_cli_v2.auth_endpoint_signature, "codex:live");

    let mut ordinary_headers = headers.clone();
    ordinary_headers.insert("originator", HeaderValue::from_static("openai-python"));
    let ordinary = classify_ai_public_route(
        &Method::GET,
        "/v1/realtime",
        Some("model=gpt-realtime-2.1"),
        &ordinary_headers,
    )
    .expect("ordinary Realtime should remain available");
    assert_eq!(ordinary.auth_endpoint_signature, "openai:realtime");

    assert!(classify_ai_public_route(
        &Method::GET,
        "/v1/realtime",
        Some("model=gpt-realtime-2.1"),
        &HeaderMap::new(),
    )
    .is_none());
    assert!(classify_ai_public_route(&Method::POST, "/v1/realtime", None, &headers).is_none());
}

#[test]
fn classifies_live_http_and_websocket_routes_as_codex_live() {
    let legacy_post = classify_ai_public_route(&Method::POST, "/v1/live", None, &HeaderMap::new())
        .expect("legacy Live call creation should be an AI public route");
    assert_eq!(legacy_post.route_family, "codex");
    assert_eq!(legacy_post.route_kind, "live");
    assert_eq!(legacy_post.auth_endpoint_signature, "codex:live");

    let avas_post = classify_ai_public_route(
        &Method::POST,
        "/v1/realtime/calls",
        Some("intent=quicksilver&architecture=avas"),
        &HeaderMap::new(),
    )
    .expect("Codex AVAS call creation should be an AI public route");
    assert_eq!(avas_post.route_family, "codex");
    assert_eq!(avas_post.route_kind, "live");
    assert_eq!(avas_post.auth_endpoint_signature, "codex:live");

    // The same endpoint is part of the ordinary OpenAI Realtime API, but
    // Aether's OpenAI Realtime implementation currently supports direct
    // WebSockets only. A request without Codex's explicit AVAS intent must
    // neither be captured by the Codex Live planner nor be advertised as a
    // supported ordinary call-create request.
    for query in [None, Some("model=gpt-realtime"), Some("architecture=avas")] {
        assert!(classify_ai_public_route(
            &Method::POST,
            "/v1/realtime/calls",
            query,
            &HeaderMap::new(),
        )
        .is_none());
    }

    for query in [
        Some("intent=other&architecture=avas"),
        Some("intent=quicksilver&intent=other&architecture=avas"),
    ] {
        assert!(classify_ai_public_route(
            &Method::POST,
            "/v1/realtime/calls",
            query,
            &HeaderMap::new(),
        )
        .is_none());
    }

    let mut headers = HeaderMap::new();
    headers.insert(CONNECTION, HeaderValue::from_static("Upgrade"));
    headers.insert(UPGRADE, HeaderValue::from_static("websocket"));
    for path in ["/v1/live", "/v1/live/rtc_opaque"] {
        let route = classify_ai_public_route(&Method::GET, path, None, &headers)
            .expect("Live WebSocket should be an AI public route");
        assert_eq!(route.route_family, "codex");
        assert_eq!(route.route_kind, "live");
        assert_eq!(route.auth_endpoint_signature, "codex:live");
    }

    assert!(
        classify_ai_public_route(&Method::GET, "/v1/live/rtc_opaque", None, &HeaderMap::new(),)
            .is_none()
    );

    let sideband = classify_ai_public_route(
        &Method::GET,
        "/v1/realtime",
        Some("intent=quicksilver&call_id=rtc_opaque"),
        &headers,
    )
    .expect("Realtime sideband WebSocket should be a Codex Live route");
    assert_eq!(sideband.route_family, "codex");
    assert_eq!(sideband.route_kind, "live");
    assert_eq!(sideband.auth_endpoint_signature, "codex:live");

    for query in [None, Some("model=gpt-realtime")] {
        let route = classify_ai_public_route(&Method::GET, "/v1/realtime", query, &headers)
            .expect("Realtime WebSocket without a call_id key should remain OpenAI Realtime");
        assert_eq!(route.auth_endpoint_signature, "openai:realtime");
    }
    let codex_direct = classify_ai_public_route(
        &Method::GET,
        "/v1/realtime",
        Some("intent=quicksilver&model=gpt-realtime-1.5"),
        &headers,
    )
    .expect("Codex direct realtime WebSocket should use the Live route");
    assert_eq!(codex_direct.route_family, "codex");
    assert_eq!(codex_direct.route_kind, "live");
    assert_eq!(codex_direct.auth_endpoint_signature, "codex:live");
    for query in [
        Some("intent=other&model=gpt-realtime-1.5"),
        Some("intent=quicksilver&intent=other&model=gpt-realtime-1.5"),
    ] {
        let route = classify_ai_public_route(&Method::GET, "/v1/realtime", query, &headers)
            .expect("non-Codex realtime intent should remain OpenAI Realtime");
        assert_eq!(route.auth_endpoint_signature, "openai:realtime");
    }
    // `call_id` is shared by ordinary OpenAI Realtime WebRTC sideband
    // sockets. It must not select Codex Live without Codex's explicit
    // `intent=quicksilver` signal.
    for query in [
        Some("call_id=rtc_ordinary"),
        Some("c%61ll_id=rtc_encoded"),
        Some("call_id="),
        Some("call_id=%20"),
        Some("call_id=rtc_one&call_id=rtc_two"),
        Some("call_id=rtc_ordinary&model=gpt-realtime-1.5"),
    ] {
        let route = classify_ai_public_route(&Method::GET, "/v1/realtime", query, &headers)
            .expect("ordinary Realtime sideband should remain routable");
        assert_eq!(route.route_family, "openai");
        assert_eq!(route.route_kind, "realtime");
        assert_eq!(route.auth_endpoint_signature, "openai:realtime");
    }

    let codex_sideband_with_encoded_call_id = classify_ai_public_route(
        &Method::GET,
        "/v1/realtime",
        Some("intent=quicksilver&c%61ll_id=rtc_encoded"),
        &headers,
    )
    .expect("encoded call_id must not hide Codex's explicit Live intent");
    assert_eq!(
        codex_sideband_with_encoded_call_id.auth_endpoint_signature,
        "codex:live"
    );
}
