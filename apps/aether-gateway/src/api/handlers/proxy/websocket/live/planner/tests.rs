use std::collections::BTreeMap;

use aether_provider_transport::snapshot::{
    GatewayProviderTransportEndpoint, GatewayProviderTransportKey,
    GatewayProviderTransportProvider, GatewayProviderTransportSnapshot,
};

use super::*;

#[test]
fn live_runtime_miss_guard_returns_and_removes_the_diagnostic() {
    let state = AppState::new().expect("gateway state should build");
    let trace_id = "trace-live-planner-diagnostic";
    let expected = LocalExecutionRuntimeMissDiagnostic {
        reason: "no_eligible_candidate".to_string(),
        candidate_count: Some(2),
        ..Default::default()
    };
    state.set_local_execution_runtime_miss_diagnostic(trace_id, expected.clone());

    let diagnostic = LiveRuntimeMissDiagnosticGuard::new(&state, trace_id).take();

    assert_eq!(diagnostic, Some(expected));
    assert!(state
        .take_local_execution_runtime_miss_diagnostic(trace_id)
        .is_none());
}

#[tokio::test]
async fn cancelling_live_planning_clears_the_runtime_miss_diagnostic() {
    let state = AppState::new().expect("gateway state should build");
    let trace_id = "trace-live-planner-cancelled";
    state.set_local_execution_runtime_miss_diagnostic(
        trace_id,
        LocalExecutionRuntimeMissDiagnostic {
            reason: "planning_started".to_string(),
            ..Default::default()
        },
    );

    let task_state = state.clone();
    let (ready_tx, ready_rx) = tokio::sync::oneshot::channel();
    let task = tokio::spawn(async move {
        let _guard = LiveRuntimeMissDiagnosticGuard::new(&task_state, trace_id);
        let _ = ready_tx.send(());
        std::future::pending::<()>().await;
    });
    ready_rx
        .await
        .expect("planning task should install its diagnostic guard");
    task.abort();
    let _ = task.await;

    assert!(state
        .take_local_execution_runtime_miss_diagnostic(trace_id)
        .is_none());
}

fn candidate(url: &str, auth_mode: LiveAuthMode) -> PlannedLiveCandidate {
    let execution: AiExecutionDecision = serde_json::from_value(json!({
        "action": "stream",
        "provider_id": "provider-1",
        "endpoint_id": "endpoint-1",
        "key_id": "key-1",
        "upstream_url": url,
        "provider_type": "codex",
        "provider_request_headers": {"authorization": "Bearer secret"}
    }))
    .expect("decision should deserialize");
    PlannedLiveCandidate {
        execution,
        pinned_candidate: ResponsesWebSocketPinnedCandidate::new(
            "provider-1",
            "endpoint-1",
            "key-1",
        )
        .unwrap(),
        provider_outbound_context: ProviderOutboundRequestContext::new("test-live-turn", 1),
        client_model: "global-model".to_string(),
        provider_model: "provider-model".to_string(),
        auth_mode,
        routing_fingerprint: "0".repeat(64),
    }
}

fn transport_with_auth_override(
    default_auth_type: &str,
    auth_type_by_format: Option<serde_json::Value>,
) -> GatewayProviderTransportSnapshot {
    GatewayProviderTransportSnapshot {
        provider: GatewayProviderTransportProvider {
            id: "provider-1".to_string(),
            name: "codex".to_string(),
            provider_type: "codex".to_string(),
            website: None,
            is_active: true,
            keep_priority_on_conversion: false,
            enable_format_conversion: false,
            concurrent_limit: None,
            max_retries: None,
            proxy: None,
            request_timeout_secs: None,
            stream_first_byte_timeout_secs: None,
            config: None,
        },
        endpoint: GatewayProviderTransportEndpoint {
            id: "endpoint-1".to_string(),
            provider_id: "provider-1".to_string(),
            api_format: "codex:live".to_string(),
            api_family: Some("codex".to_string()),
            endpoint_kind: Some("live".to_string()),
            is_active: true,
            base_url: "https://chatgpt.com/backend-api/codex".to_string(),
            header_rules: None,
            body_rules: None,
            max_retries: None,
            custom_path: None,
            config: None,
            format_acceptance_config: None,
            proxy: None,
        },
        key: GatewayProviderTransportKey {
            id: "key-1".to_string(),
            provider_id: "provider-1".to_string(),
            name: "key".to_string(),
            auth_type: default_auth_type.to_string(),
            is_active: true,
            api_formats: Some(vec!["codex:live".to_string()]),
            auth_type_by_format,
            allow_auth_channel_mismatch_formats: None,
            allowed_models: None,
            capabilities: None,
            rate_multipliers: None,
            global_priority_by_format: None,
            expires_at_unix_secs: None,
            proxy: None,
            fingerprint: None,
            upstream_metadata: None,
            decrypted_api_key: "rotating-secret".to_string(),
            decrypted_auth_config: None,
        },
    }
}

fn oauth_fingerprint_decision(
    token: &str,
    account_id: &str,
    fedramp: &str,
    session_id: &str,
) -> AiExecutionDecision {
    let mut decision = candidate(
        "https://chatgpt.com/backend-api/codex/live",
        LiveAuthMode::ChatGptOauth,
    )
    .execution;
    decision.provider_request_headers = BTreeMap::from([
        ("authorization".to_string(), format!("Bearer {token}")),
        ("chatgpt-account-id".to_string(), account_id.to_string()),
        ("x-openai-fedramp".to_string(), fedramp.to_string()),
        ("x-session-id".to_string(), session_id.to_string()),
    ]);
    decision
}

#[test]
fn format_auth_override_selects_the_effective_live_auth_mode() {
    let overridden = transport_with_auth_override("oauth", Some(json!({"codex:live": "bearer"})));
    let effective =
        aether_provider_transport::auth::resolve_local_auth_type_for_transport_format(&overridden);
    assert_eq!(effective, "bearer");
    assert_eq!(
        live_auth_mode(
            overridden.provider.provider_type.as_str(),
            effective.as_str()
        ),
        Some(LiveAuthMode::ApiKey)
    );

    let oauth = transport_with_auth_override("oauth", None);
    let effective =
        aether_provider_transport::auth::resolve_local_auth_type_for_transport_format(&oauth);
    assert_eq!(effective, "oauth");
    assert_eq!(
        live_auth_mode(oauth.provider.provider_type.as_str(), effective.as_str()),
        Some(LiveAuthMode::ChatGptOauth)
    );
}

#[test]
fn derives_api_key_live_urls_preserves_query_and_replaces_the_mapped_model() {
    let mut candidate = candidate(
        "https://api.example.test/v1/live?api-version=2026-08-01&model=stale&MODEL=duplicate",
        LiveAuthMode::ApiKey,
    );
    candidate.provider_model = "upstream/model + future".to_string();
    let direct = Url::parse(direct_live_websocket_url(&candidate).unwrap().as_str()).unwrap();
    assert_eq!(direct.path(), "/v1/live");
    assert_eq!(
        direct.query_pairs().collect::<Vec<_>>(),
        vec![
            ("api-version".into(), "2026-08-01".into()),
            ("model".into(), "upstream/model + future".into()),
        ]
    );
    assert_eq!(
        direct
            .query_pairs()
            .filter(|(name, _)| name.eq_ignore_ascii_case("model"))
            .count(),
        1
    );
    assert!(!direct.as_str().contains("global-model"));
    assert_eq!(
        live_call_url(&candidate, LiveRouteDialect::LegacyLive).unwrap(),
        "https://api.example.test/v1/live?api-version=2026-08-01&model=stale&MODEL=duplicate"
    );
    assert_eq!(
            live_sideband_url(&candidate, "rtc_abc-123", LiveRouteDialect::LegacyLive).unwrap(),
            "https://api.example.test/v1/live/rtc_abc-123?api-version=2026-08-01&model=stale&MODEL=duplicate"
        );
    assert_eq!(
            live_call_url(&candidate, LiveRouteDialect::Realtime).unwrap(),
            "https://api.example.test/v1/realtime/calls?api-version=2026-08-01&model=stale&MODEL=duplicate&intent=quicksilver&architecture=avas"
        );
    assert_eq!(
            live_sideband_url(&candidate, "rtc_abc-123", LiveRouteDialect::Realtime).unwrap(),
            "https://api.example.test/v1/realtime?api-version=2026-08-01&model=stale&MODEL=duplicate&intent=quicksilver&call_id=rtc_abc-123"
        );
}

#[test]
fn derives_direct_realtime_websocket_url_with_mapped_model_and_intent() {
    let mut candidate = candidate(
            "https://api.example.test/v1/live?api-version=2026-08-01&intent=stale&INTENT=duplicate&model=stale&MODEL=duplicate&deployment=primary",
            LiveAuthMode::ApiKey,
        );
    candidate.provider_model = "upstream/model + future".to_string();
    let direct = Url::parse(
        direct_live_websocket_url_for_dialect(&candidate, LiveRouteDialect::Realtime)
            .expect("direct Realtime URL should build")
            .as_str(),
    )
    .expect("direct Realtime URL should parse");
    assert_eq!(direct.path(), "/v1/realtime");
    assert_eq!(
        direct.query_pairs().collect::<Vec<_>>(),
        vec![
            ("api-version".into(), "2026-08-01".into()),
            ("deployment".into(), "primary".into()),
            ("intent".into(), "quicksilver".into()),
            ("model".into(), "upstream/model + future".into()),
        ]
    );
    assert_eq!(
        direct
            .query_pairs()
            .filter(|(name, _)| name.eq_ignore_ascii_case("intent"))
            .count(),
        1
    );
    assert_eq!(
        direct
            .query_pairs()
            .filter(|(name, _)| name.eq_ignore_ascii_case("model"))
            .count(),
        1
    );
}

#[test]
fn derives_direct_realtime_v2_websocket_url_without_intent() {
    let mut candidate = candidate(
            "https://api.example.test/v1/live?api-version=2026-08-01&intent=stale&INTENT=duplicate&model=stale&MODEL=duplicate&deployment=primary",
            LiveAuthMode::ApiKey,
        );
    candidate.provider_model = "upstream/model + future".to_string();
    let direct = Url::parse(
        direct_live_websocket_url_for_dialect(&candidate, LiveRouteDialect::RealtimeV2)
            .expect("direct Realtime v2 URL should build")
            .as_str(),
    )
    .expect("direct Realtime v2 URL should parse");
    assert_eq!(direct.path(), "/v1/realtime");
    assert_eq!(
        direct.query_pairs().collect::<Vec<_>>(),
        vec![
            ("api-version".into(), "2026-08-01".into()),
            ("deployment".into(), "primary".into()),
            ("model".into(), "upstream/model + future".into()),
        ]
    );
    assert_eq!(
        direct
            .query_pairs()
            .filter(|(name, _)| name.eq_ignore_ascii_case("intent"))
            .count(),
        0
    );
    assert_eq!(
        direct
            .query_pairs()
            .filter(|(name, _)| name.eq_ignore_ascii_case("model"))
            .count(),
        1
    );
}

#[test]
fn realtime_api_key_call_url_replaces_duplicate_transport_selectors() {
    let candidate = candidate(
            "https://api.example.test/v1/live?intent=stale&INTENT=duplicate&architecture=stale&ARCHITECTURE=duplicate&deployment=primary",
            LiveAuthMode::ApiKey,
        );
    let url = Url::parse(
        live_call_url(&candidate, LiveRouteDialect::Realtime)
            .expect("Realtime API-key call URL should build")
            .as_str(),
    )
    .expect("Realtime API-key call URL should parse");
    assert_eq!(
        url.query_pairs().collect::<Vec<_>>(),
        vec![
            ("deployment".into(), "primary".into()),
            ("intent".into(), "quicksilver".into()),
            ("architecture".into(), "avas".into()),
        ]
    );
    assert_eq!(
        url.query_pairs()
            .filter(|(name, _)| name.eq_ignore_ascii_case("intent"))
            .count(),
        1
    );
    assert_eq!(
        url.query_pairs()
            .filter(|(name, _)| name.eq_ignore_ascii_case("architecture"))
            .count(),
        1
    );
}

#[test]
fn realtime_sideband_url_replaces_duplicate_transport_selectors() {
    let candidate = candidate(
            "https://api.example.test/v1/live?trace=1&intent=stale&INTENT=duplicate&call_id=old&CALL_ID=duplicate",
            LiveAuthMode::ApiKey,
        );
    let url = Url::parse(
        live_sideband_url(&candidate, "rtc_current", LiveRouteDialect::Realtime)
            .expect("Realtime sideband URL should build")
            .as_str(),
    )
    .expect("Realtime sideband URL should parse");
    assert_eq!(
        url.query_pairs().collect::<Vec<_>>(),
        vec![
            ("trace".into(), "1".into()),
            ("intent".into(), "quicksilver".into()),
            ("call_id".into(), "rtc_current".into()),
        ]
    );
    assert_eq!(
        url.query_pairs()
            .filter(|(name, _)| name.eq_ignore_ascii_case("intent"))
            .count(),
        1
    );
    assert_eq!(
        url.query_pairs()
            .filter(|(name, _)| name.eq_ignore_ascii_case("call_id"))
            .count(),
        1
    );
}

#[test]
fn derives_chatgpt_call_and_official_sideband_urls() {
    let candidate = candidate(
            "https://chatgpt.com/backend-api/codex/live?api-version=2026-08-01&intent=stale&INTENT=duplicate&architecture=stale&ARCHITECTURE=duplicate",
            LiveAuthMode::ChatGptOauth,
        );
    let call = Url::parse(
        live_call_url(&candidate, LiveRouteDialect::Realtime)
            .unwrap()
            .as_str(),
    )
    .unwrap();
    assert_eq!(call.path(), "/backend-api/codex/realtime/calls");
    assert_eq!(
        call.query_pairs().collect::<Vec<_>>(),
        vec![
            ("api-version".into(), "2026-08-01".into()),
            ("intent".into(), "quicksilver".into()),
            ("architecture".into(), "avas".into()),
        ]
    );
    assert_eq!(
        call.query_pairs()
            .filter(|(name, _)| name.eq_ignore_ascii_case("intent"))
            .count(),
        1
    );
    assert_eq!(
        call.query_pairs()
            .filter(|(name, _)| name.eq_ignore_ascii_case("architecture"))
            .count(),
        1
    );
    assert_eq!(
        live_sideband_url(&candidate, "rtc_call_1", LiveRouteDialect::LegacyLive).unwrap(),
        "https://api.openai.com/v1/live/rtc_call_1"
    );
    assert_eq!(
        live_sideband_url(&candidate, "rtc_call_1", LiveRouteDialect::Realtime).unwrap(),
        "https://api.openai.com/v1/realtime?intent=quicksilver&call_id=rtc_call_1"
    );
    let oauth_sideband = Url::parse(
        live_sideband_url(&candidate, "rtc_call_1", LiveRouteDialect::Realtime)
            .unwrap()
            .as_str(),
    )
    .unwrap();
    assert_eq!(
        oauth_sideband
            .query_pairs()
            .filter(|(name, _)| name.eq_ignore_ascii_case("intent"))
            .count(),
        1
    );
    assert_eq!(
        oauth_sideband
            .query_pairs()
            .filter(|(name, _)| name.eq_ignore_ascii_case("call_id"))
            .count(),
        1
    );
    assert_eq!(
        direct_live_websocket_url(&candidate),
        Err(LiveProtocolError::OauthDirectWebSocketUnsupported)
    );
}

#[test]
fn chatgpt_oauth_sideband_does_not_copy_cross_origin_query() {
    let candidate = candidate(
            "https://chatgpt.com/backend-api/codex/live?api-version=2026-08-01&deployment=backend-only&access_token=must-not-cross-origin&X-Api-Key=must-not-cross-origin",
            LiveAuthMode::ChatGptOauth,
        );
    assert_eq!(
        live_sideband_url(&candidate, "rtc_call_1", LiveRouteDialect::LegacyLive).unwrap(),
        "https://api.openai.com/v1/live/rtc_call_1"
    );
    assert_eq!(
        live_sideband_url(&candidate, "rtc_call_1", LiveRouteDialect::Realtime).unwrap(),
        "https://api.openai.com/v1/realtime?intent=quicksilver&call_id=rtc_call_1"
    );
}

#[test]
fn chatgpt_oauth_live_fails_closed_for_custom_backend_origins() {
    let candidate = candidate(
        "https://relay.example/backend-api/codex/live",
        LiveAuthMode::ChatGptOauth,
    );
    assert_eq!(
        live_call_url(&candidate, LiveRouteDialect::Realtime),
        Err(LiveProtocolError::OauthUpstreamUnsupported)
    );
    assert_eq!(
        live_sideband_url(&candidate, "rtc_custom_backend", LiveRouteDialect::Realtime),
        Err(LiveProtocolError::OauthUpstreamUnsupported)
    );
    assert_eq!(
        live_routing_fingerprint(&candidate.execution, "oauth", LiveAuthMode::ChatGptOauth),
        Err(LiveProtocolError::OauthUpstreamUnsupported)
    );
}

#[test]
fn routing_fingerprint_ignores_token_rotation_but_binds_oauth_identity() {
    let baseline = oauth_fingerprint_decision("access-token-1", "account-1", "true", "session-1");
    let refreshed = oauth_fingerprint_decision("access-token-2", "account-1", "true", "session-1");
    let fingerprint =
        live_routing_fingerprint(&baseline, "oauth", LiveAuthMode::ChatGptOauth).unwrap();
    assert_eq!(
        live_routing_fingerprint(&refreshed, "oauth", LiveAuthMode::ChatGptOauth).unwrap(),
        fingerprint,
        "access-token refresh must not invalidate an established sideband binding"
    );

    for changed in [
        oauth_fingerprint_decision("access-token-2", "account-2", "true", "session-1"),
        oauth_fingerprint_decision("access-token-2", "account-1", "false", "session-1"),
        oauth_fingerprint_decision("access-token-2", "account-1", "true", "session-2"),
    ] {
        assert_ne!(
            live_routing_fingerprint(&changed, "oauth", LiveAuthMode::ChatGptOauth).unwrap(),
            fingerprint
        );
    }
}

#[test]
fn routing_fingerprint_binds_api_key_origin_without_hashing_the_token() {
    let mut first = candidate("https://api-a.example/v1/live", LiveAuthMode::ApiKey).execution;
    first.provider_request_headers.extend([
        ("authorization".to_string(), "Bearer token-1".to_string()),
        ("x-session-id".to_string(), "session-1".to_string()),
    ]);
    let mut refreshed = first.clone();
    refreshed
        .provider_request_headers
        .insert("authorization".to_string(), "Bearer token-2".to_string());
    assert_eq!(
        live_routing_fingerprint(&first, "bearer", LiveAuthMode::ApiKey).unwrap(),
        live_routing_fingerprint(&refreshed, "bearer", LiveAuthMode::ApiKey).unwrap()
    );

    let mut changed_origin =
        candidate("https://api-b.example/v1/live", LiveAuthMode::ApiKey).execution;
    changed_origin
        .provider_request_headers
        .insert("x-session-id".to_string(), "session-1".to_string());
    assert_ne!(
        live_routing_fingerprint(&first, "bearer", LiveAuthMode::ApiKey).unwrap(),
        live_routing_fingerprint(&changed_origin, "bearer", LiveAuthMode::ApiKey).unwrap()
    );

    let mut changed_session = refreshed;
    changed_session
        .provider_request_headers
        .insert("x-session-id".to_string(), "session-2".to_string());
    assert_ne!(
        live_routing_fingerprint(&first, "bearer", LiveAuthMode::ApiKey).unwrap(),
        live_routing_fingerprint(&changed_session, "bearer", LiveAuthMode::ApiKey).unwrap()
    );

    let missing_session =
        candidate("https://api-a.example/v1/live", LiveAuthMode::ApiKey).execution;
    assert_eq!(
        live_routing_fingerprint(&missing_session, "bearer", LiveAuthMode::ApiKey),
        Err(LiveProtocolError::InvalidUpstreamUrl)
    );
}

#[test]
fn routing_fingerprint_canonicalizes_safe_query_and_ignores_query_credentials() {
    let mut baseline = candidate(
            "https://api-a.example/v1/live?api-version=2026-08-01&deployment=primary&alt=sse&token=secret-1&key=secret-1",
            LiveAuthMode::ApiKey,
        )
        .execution;
    baseline
        .provider_request_headers
        .insert("x-session-id".to_string(), "session-1".to_string());
    let fingerprint = live_routing_fingerprint(&baseline, "bearer", LiveAuthMode::ApiKey).unwrap();

    let mut reordered = candidate(
            "https://api-a.example/v1/live?key=secret-2&alt=sse&token=secret-2&deployment=primary&api-version=2026-08-01",
            LiveAuthMode::ApiKey,
        )
        .execution;
    reordered
        .provider_request_headers
        .insert("x-session-id".to_string(), "session-1".to_string());
    assert_eq!(
        live_routing_fingerprint(&reordered, "bearer", LiveAuthMode::ApiKey).unwrap(),
        fingerprint,
        "query order and query credentials must not change the stable route identity"
    );

    let mut changed_route = candidate(
            "https://api-a.example/v1/live?api-version=2026-08-01&deployment=secondary&alt=sse&token=secret-2&key=secret-2",
            LiveAuthMode::ApiKey,
        )
        .execution;
    changed_route
        .provider_request_headers
        .insert("x-session-id".to_string(), "session-1".to_string());
    assert_ne!(
        live_routing_fingerprint(&changed_route, "bearer", LiveAuthMode::ApiKey).unwrap(),
        fingerprint,
        "a non-sensitive endpoint route query change must invalidate the binding"
    );
}

#[test]
fn live_headers_force_the_route_dialect_and_preserve_a_stable_session_identity() {
    let mut headers = BTreeMap::from([
        ("OpenAI-Alpha".to_string(), "wrong".to_string()),
        ("thread-id".to_string(), "thread-stable".to_string()),
    ]);
    apply_live_headers(&mut headers, "trace-fallback", LiveRouteDialect::Realtime);
    assert_eq!(
        headers.get("openai-alpha").map(String::as_str),
        Some(REALTIME_LIVE_ALPHA_HEADER_VALUE)
    );
    assert_eq!(
        headers.get("x-session-id").map(String::as_str),
        Some("thread-stable")
    );
    assert_eq!(
        headers
            .keys()
            .filter(|name| name.eq_ignore_ascii_case("openai-alpha"))
            .count(),
        1
    );

    let mut legacy_session_header = BTreeMap::from([
        ("Session-Id".to_string(), "legacy-stable".to_string()),
        ("chatgpt-account-id".to_string(), "account-1".to_string()),
    ]);
    apply_live_headers(
        &mut legacy_session_header,
        "trace-fallback",
        LiveRouteDialect::LegacyLive,
    );
    assert_eq!(
        legacy_session_header
            .get("openai-alpha")
            .map(String::as_str),
        Some(LEGACY_LIVE_ALPHA_HEADER_VALUE)
    );
    assert_eq!(
        legacy_session_header
            .get("x-session-id")
            .map(String::as_str),
        Some("legacy-stable")
    );
    assert_eq!(
        legacy_session_header
            .get("chatgpt-account-id")
            .map(String::as_str),
        Some("account-1")
    );

    let mut v2_headers = BTreeMap::from([
        ("OpenAI-Alpha".to_string(), "stale".to_string()),
        ("thread-id".to_string(), "v2-thread".to_string()),
    ]);
    apply_live_headers(
        &mut v2_headers,
        "trace-fallback",
        LiveRouteDialect::RealtimeV2,
    );
    assert!(v2_headers
        .keys()
        .all(|name| !name.eq_ignore_ascii_case("openai-alpha")));
    assert_eq!(
        v2_headers.get("x-session-id").map(String::as_str),
        Some("v2-thread")
    );
}

#[test]
fn live_urls_reject_credentials_invalid_suffixes_and_call_ids() {
    let credentials = candidate("https://token@example.test/v1/live", LiveAuthMode::ApiKey);
    assert_eq!(
        direct_live_websocket_url(&credentials),
        Err(LiveProtocolError::InvalidUpstreamUrl)
    );

    let wrong_suffix = candidate(
        "https://api.example.test/v1/chat/completions",
        LiveAuthMode::ApiKey,
    );
    assert_eq!(
        live_call_url(&wrong_suffix, LiveRouteDialect::LegacyLive),
        Err(LiveProtocolError::InvalidUpstreamUrl)
    );
    assert_eq!(
        live_sideband_url(&wrong_suffix, "rtc/escape", LiveRouteDialect::LegacyLive),
        Err(LiveProtocolError::InvalidCallId)
    );

    let fragment = candidate(
        "https://api.example.test/v1/live#not-sent-upstream",
        LiveAuthMode::ApiKey,
    );
    assert_eq!(
        direct_live_websocket_url(&fragment),
        Err(LiveProtocolError::InvalidUpstreamUrl)
    );
    assert_eq!(
        live_call_url(&fragment, LiveRouteDialect::LegacyLive),
        Err(LiveProtocolError::InvalidUpstreamUrl)
    );

    let mut fragment_fingerprint = fragment.execution;
    fragment_fingerprint
        .provider_request_headers
        .insert("x-session-id".to_string(), "session-1".to_string());
    assert_eq!(
        live_routing_fingerprint(&fragment_fingerprint, "bearer", LiveAuthMode::ApiKey),
        Err(LiveProtocolError::InvalidUpstreamUrl)
    );
}
