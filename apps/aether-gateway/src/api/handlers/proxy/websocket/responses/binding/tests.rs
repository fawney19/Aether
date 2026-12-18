use std::collections::BTreeMap;

use serde_json::json;

use super::{UpstreamBindingIdentity, UpstreamBindingIdentityError};
use crate::api::handlers::proxy::websocket::responses::adapter::resolve_responses_websocket_adapter;
use crate::execution::orchestration::ResponsesWebSocketAdapter;
use crate::execution::serving::AiExecutionDecision;

fn decision() -> AiExecutionDecision {
    AiExecutionDecision {
        target: Default::default(),
        action: "execute".to_string(),
        decision_kind: None,
        execution_strategy: None,
        conversion_mode: None,
        request_id: Some("request-1".to_string()),
        candidate_id: Some("candidate-1".to_string()),
        provider_name: Some("provider".to_string()),
        provider_type: Some("openai".to_string()),
        provider_id: Some("provider-1".to_string()),
        endpoint_id: Some("endpoint-1".to_string()),
        key_id: Some("key-1".to_string()),
        upstream_base_url: Some("https://api.example.test".to_string()),
        upstream_url: Some("https://api.example.test/v1/responses".to_string()),
        provider_request_method: Some("POST".to_string()),
        auth_header: Some("authorization".to_string()),
        auth_value: Some("Bearer secret".to_string()),
        provider_api_format: Some("openai:responses".to_string()),
        client_api_format: Some("openai:responses".to_string()),
        provider_contract: None,
        client_contract: None,
        model_name: Some("gpt-5.6-sol".to_string()),
        mapped_model: None,
        prompt_cache_key: None,
        extra_headers: BTreeMap::new(),
        provider_request_headers: BTreeMap::from([
            ("Authorization".to_string(), "Bearer secret".to_string()),
            ("X-Client".to_string(), "aether".to_string()),
            ("Connection".to_string(), "keep-alive".to_string()),
        ]),
        provider_request_body: Some(json!({"model": "gpt-5.6-sol"})),
        provider_request_body_base64: None,
        content_type: Some("application/json".to_string()),
        content_encoding: None,
        request_gzip: None,
        proxy: None,
        transport_profile: None,
        timeouts: None,
        upstream_is_stream: true,
        report_kind: None,
        report_context: None,
        auth_context: None,
    }
}

#[test]
fn identity_normalizes_url_and_hop_by_hop_headers() {
    let adapter = resolve_responses_websocket_adapter(ResponsesWebSocketAdapter::Standard);
    let identity = UpstreamBindingIdentity::from_decision(adapter, &decision()).unwrap();

    assert_eq!(identity.upstream_url, "wss://api.example.test/v1/responses");
    assert_eq!(
        identity.handshake_headers,
        BTreeMap::from([("x-client".to_string(), "aether".to_string())])
    );
}

#[test]
fn request_trace_id_does_not_change_standard_or_codex_binding_identity() {
    for adapter_kind in [
        ResponsesWebSocketAdapter::Standard,
        ResponsesWebSocketAdapter::Codex,
    ] {
        let adapter = resolve_responses_websocket_adapter(adapter_kind);
        let mut first = decision();
        if adapter_kind == ResponsesWebSocketAdapter::Codex {
            first.provider_type = Some("codex".to_string());
            first.report_context = Some(json!({
                "codex_credential_generation": "credential-generation-1"
            }));
        }
        first
            .provider_request_headers
            .insert("x-trace-id".to_string(), "request-1".to_string());
        let first_identity = UpstreamBindingIdentity::from_decision(adapter, &first).unwrap();
        assert!(!first_identity.handshake_headers.contains_key("x-trace-id"));

        let mut continuation = first;
        continuation
            .provider_request_headers
            .insert("x-trace-id".to_string(), "request-2".to_string());
        let continuation_identity =
            UpstreamBindingIdentity::from_decision(adapter, &continuation).unwrap();
        assert_eq!(first_identity, continuation_identity);
        assert_eq!(
            first_identity.continuation_fingerprint(),
            continuation_identity.continuation_fingerprint()
        );

        continuation
            .provider_request_headers
            .insert("x-correlation-id".to_string(), "changed".to_string());
        let changed_identity =
            UpstreamBindingIdentity::from_decision(adapter, &continuation).unwrap();
        assert_ne!(first_identity, changed_identity);
        assert_eq!(
            first_identity.changed_field_names(&changed_identity),
            vec!["handshake_header:x-correlation-id".to_string()]
        );
    }
}

#[test]
fn identity_changes_when_physical_binding_changes() {
    let adapter = resolve_responses_websocket_adapter(ResponsesWebSocketAdapter::Standard);
    let base = decision();
    let identity = UpstreamBindingIdentity::from_decision(adapter, &base).unwrap();

    let codex_adapter = resolve_responses_websocket_adapter(ResponsesWebSocketAdapter::Codex);
    assert_ne!(
        identity,
        UpstreamBindingIdentity::from_decision(codex_adapter, &base).unwrap()
    );

    for mutate in [
        |decision: &mut AiExecutionDecision| {
            decision.key_id = Some("key-2".to_string());
        },
        |decision: &mut AiExecutionDecision| {
            decision.upstream_url = Some("https://other.example.test/v1/responses".to_string());
        },
        |decision: &mut AiExecutionDecision| {
            decision
                .provider_request_headers
                .insert("X-Client".to_string(), "other".to_string());
        },
        |decision: &mut AiExecutionDecision| {
            decision.proxy = Some(aether_contracts::ProxySnapshot {
                enabled: Some(true),
                url: Some("http://proxy.example.test:8080".to_string()),
                ..Default::default()
            });
        },
        |decision: &mut AiExecutionDecision| {
            decision.transport_profile = Some(aether_contracts::ResolvedTransportProfile {
                profile_id: "chrome136".to_string(),
                ..Default::default()
            });
        },
    ] {
        let mut changed = base.clone();
        mutate(&mut changed);
        let changed_identity = UpstreamBindingIdentity::from_decision(adapter, &changed).unwrap();
        assert_ne!(identity, changed_identity);
    }

    let mut static_secret_rotated = base.clone();
    static_secret_rotated
        .provider_request_headers
        .insert("Authorization".to_string(), "Bearer rotated".to_string());
    assert_ne!(
        identity,
        UpstreamBindingIdentity::from_decision(adapter, &static_secret_rotated).unwrap()
    );
}

#[test]
fn continuation_fingerprint_changes_with_binding_and_is_not_secret_text() {
    let adapter = resolve_responses_websocket_adapter(ResponsesWebSocketAdapter::Standard);
    let base = decision();
    let identity = UpstreamBindingIdentity::from_decision(adapter, &base).unwrap();
    let mut changed = base;
    changed
        .provider_request_headers
        .insert("X-Client".to_string(), "different-client".to_string());
    let changed_identity = UpstreamBindingIdentity::from_decision(adapter, &changed).unwrap();
    assert_ne!(
        identity.continuation_fingerprint(),
        changed_identity.continuation_fingerprint()
    );
    let digest = format!("{:?}", identity.continuation_fingerprint());
    assert!(!digest.contains("secret"));
    assert!(!digest.contains("api.example"));
}

#[test]
fn stable_key_identity_rejects_custom_static_auth_value_rotation() {
    let adapter = resolve_responses_websocket_adapter(ResponsesWebSocketAdapter::Standard);
    let mut base = decision();
    base.auth_header = Some("X-Provider-Token".to_string());
    base.provider_request_headers.remove("Authorization");
    base.provider_request_headers.insert(
        "X-Provider-Token".to_string(),
        "provider-token-1".to_string(),
    );
    let identity = UpstreamBindingIdentity::from_decision(adapter, &base).unwrap();
    assert!(!identity.handshake_headers.contains_key("x-provider-token"));

    let mut rotated = base;
    rotated.provider_request_headers.insert(
        "X-Provider-Token".to_string(),
        "provider-token-2".to_string(),
    );
    assert_ne!(
        identity,
        UpstreamBindingIdentity::from_decision(adapter, &rotated).unwrap()
    );
}

#[test]
fn codex_access_token_refresh_reuses_the_same_credential_generation() {
    let adapter = resolve_responses_websocket_adapter(ResponsesWebSocketAdapter::Codex);
    let mut first = decision();
    first.provider_type = Some("codex".to_string());
    first.report_context = Some(json!({
        "codex_credential_generation": "credential-generation-1"
    }));
    let first_identity = UpstreamBindingIdentity::from_decision(adapter, &first).unwrap();

    let mut access_token_refreshed = first;
    access_token_refreshed.auth_value = Some("Bearer refreshed-access-token".to_string());
    access_token_refreshed.provider_request_headers.insert(
        "Authorization".to_string(),
        "Bearer refreshed-access-token".to_string(),
    );
    assert_eq!(
        first_identity,
        UpstreamBindingIdentity::from_decision(adapter, &access_token_refreshed).unwrap()
    );
}

#[test]
fn codex_turn_metadata_changes_do_not_change_the_physical_binding() {
    let adapter = resolve_responses_websocket_adapter(ResponsesWebSocketAdapter::Codex);
    let mut first = decision();
    first.provider_type = Some("codex".to_string());
    first.report_context = Some(json!({
        "codex_credential_generation": "credential-generation-1"
    }));
    first.provider_request_headers.insert(
        "x-codex-turn-metadata".to_string(),
        json!({
            "session_id": "session-1",
            "thread_id": "thread-1",
            "turn_id": "turn-1",
            "turn_started_at_unix_ms": 1
        })
        .to_string(),
    );
    let first_identity = UpstreamBindingIdentity::from_decision(adapter, &first).unwrap();
    assert!(!first_identity
        .handshake_headers
        .contains_key("x-codex-turn-metadata"));

    let mut continuation = first;
    continuation.provider_request_headers.insert(
        "x-codex-turn-metadata".to_string(),
        json!({
            "session_id": "session-1",
            "thread_id": "thread-1",
            "turn_id": "turn-2",
            "turn_started_at_unix_ms": 2
        })
        .to_string(),
    );
    assert_eq!(
        first_identity,
        UpstreamBindingIdentity::from_decision(adapter, &continuation).unwrap()
    );
}

#[test]
fn unknown_codex_headers_remain_part_of_the_binding_identity() {
    let codex_adapter = resolve_responses_websocket_adapter(ResponsesWebSocketAdapter::Codex);
    let mut first = decision();
    first.provider_type = Some("codex".to_string());
    first.report_context = Some(json!({
        "codex_credential_generation": "credential-generation-1"
    }));
    first.provider_request_headers.insert(
        "x-codex-turn-metadata".to_string(),
        r#"{"turn_id":"turn-1"}"#.to_string(),
    );
    let first_identity = UpstreamBindingIdentity::from_decision(codex_adapter, &first).unwrap();

    let mut changed = first;
    changed
        .provider_request_headers
        .insert("x-codex-window-id".to_string(), "window-2".to_string());
    let changed_identity = UpstreamBindingIdentity::from_decision(codex_adapter, &changed).unwrap();
    assert_ne!(first_identity, changed_identity);
    assert_eq!(
        first_identity.changed_field_names(&changed_identity),
        vec!["handshake_header:x-codex-window-id".to_string()]
    );

    let standard_adapter = resolve_responses_websocket_adapter(ResponsesWebSocketAdapter::Standard);
    let standard_identity =
        UpstreamBindingIdentity::from_decision(standard_adapter, &changed).unwrap();
    assert!(standard_identity
        .handshake_headers
        .contains_key("x-codex-turn-metadata"));
}

#[test]
fn codex_authorization_override_changes_binding_with_the_same_generation() {
    let adapter = resolve_responses_websocket_adapter(ResponsesWebSocketAdapter::Codex);
    let mut first = decision();
    first.provider_type = Some("codex".to_string());
    first.report_context = Some(json!({
        "codex_credential_generation": "credential-generation-1"
    }));
    let first_identity = UpstreamBindingIdentity::from_decision(adapter, &first).unwrap();

    // The planner-owned auth value remains unchanged while an effective
    // auth-config/header override replaces the actual handshake value.
    first.provider_request_headers.insert(
        "Authorization".to_string(),
        "Bearer endpoint-override".to_string(),
    );
    assert_ne!(
        first_identity,
        UpstreamBindingIdentity::from_decision(adapter, &first).unwrap()
    );
}

#[test]
fn codex_credential_replacement_changes_binding_for_the_same_key_id() {
    let adapter = resolve_responses_websocket_adapter(ResponsesWebSocketAdapter::Codex);
    let mut first = decision();
    first.provider_type = Some("codex".to_string());
    first.report_context = Some(json!({
        "codex_credential_generation": "credential-generation-1"
    }));
    let first_identity = UpstreamBindingIdentity::from_decision(adapter, &first).unwrap();

    let mut replaced = first;
    replaced.provider_request_headers.insert(
        "Authorization".to_string(),
        "Bearer replacement-access-token".to_string(),
    );
    replaced.report_context = Some(json!({
        "codex_credential_generation": "credential-generation-2"
    }));
    assert_ne!(
        first_identity,
        UpstreamBindingIdentity::from_decision(adapter, &replaced).unwrap()
    );
}

#[test]
fn codex_custom_auth_rotation_changes_binding_with_the_same_generation() {
    let adapter = resolve_responses_websocket_adapter(ResponsesWebSocketAdapter::Codex);
    let mut first = decision();
    first.provider_type = Some("codex".to_string());
    first.auth_header = Some("X-Provider-Token".to_string());
    first.provider_request_headers.insert(
        "X-Provider-Token".to_string(),
        "provider-token-1".to_string(),
    );
    first.report_context = Some(json!({
        "codex_credential_generation": "credential-generation-1"
    }));
    let first_identity = UpstreamBindingIdentity::from_decision(adapter, &first).unwrap();

    first.provider_request_headers.insert(
        "X-Provider-Token".to_string(),
        "provider-token-2".to_string(),
    );
    assert_ne!(
        first_identity,
        UpstreamBindingIdentity::from_decision(adapter, &first).unwrap()
    );
}

#[test]
fn missing_codex_credential_generation_fails_closed_on_auth_rotation() {
    let adapter = resolve_responses_websocket_adapter(ResponsesWebSocketAdapter::Codex);
    let mut first = decision();
    first.provider_type = Some("codex".to_string());
    let first_identity = UpstreamBindingIdentity::from_decision(adapter, &first).unwrap();

    first.provider_request_headers.insert(
        "Authorization".to_string(),
        "Bearer possibly-replaced-credential".to_string(),
    );
    assert_ne!(
        first_identity,
        UpstreamBindingIdentity::from_decision(adapter, &first).unwrap()
    );
}

#[test]
fn disabled_proxy_is_equivalent_to_direct_transport() {
    let adapter = resolve_responses_websocket_adapter(ResponsesWebSocketAdapter::Standard);
    let direct = decision();
    let direct_identity = UpstreamBindingIdentity::from_decision(adapter, &direct).unwrap();
    let mut explicitly_disabled = direct;
    explicitly_disabled.proxy = Some(aether_contracts::ProxySnapshot {
        enabled: Some(false),
        url: Some("http://ignored.example.test:8080".to_string()),
        ..Default::default()
    });

    assert_eq!(
        direct_identity,
        UpstreamBindingIdentity::from_decision(adapter, &explicitly_disabled).unwrap()
    );
}

#[test]
fn identity_rejects_missing_or_invalid_connection_fields() {
    let adapter = resolve_responses_websocket_adapter(ResponsesWebSocketAdapter::Standard);
    let mut missing = decision();
    missing.upstream_url = None;
    assert_eq!(
        UpstreamBindingIdentity::from_decision(adapter, &missing),
        Err(UpstreamBindingIdentityError::MissingUpstreamUrl)
    );

    let mut invalid = decision();
    invalid.upstream_url = Some("file:///tmp/responses".to_string());
    assert_eq!(
        UpstreamBindingIdentity::from_decision(adapter, &invalid),
        Err(UpstreamBindingIdentityError::InvalidUpstreamUrl)
    );
}
