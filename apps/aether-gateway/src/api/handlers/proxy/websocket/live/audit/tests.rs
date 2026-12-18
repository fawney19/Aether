use std::collections::BTreeMap;
use std::sync::Arc;

use aether_contracts::{ExecutionTimeouts, RequestBody};
use aether_data_contracts::repository::usage::{UsageAuditListQuery, UsageReadRepository};
use aether_data_runtime::repository::usage::InMemoryUsageReadRepository;
use aether_usage_runtime::build_upsert_usage_record_from_event;

use crate::api::control::GatewayControlDecision;
use crate::identity::GatewayControlAuthContext;
use crate::state::LocalExecutionRuntimeMissDiagnostic;

use super::*;

fn sample_attempt() -> AiStreamAttempt {
    AiStreamAttempt {
        plan: ExecutionPlan {
            target: Default::default(),
            request_id: "live-request".to_string(),
            candidate_id: Some("candidate-live".to_string()),
            provider_name: Some("Codex".to_string()),
            provider_id: "provider-live".to_string(),
            endpoint_id: "endpoint-live".to_string(),
            key_id: "key-live".to_string(),
            method: "GET".to_string(),
            url: "wss://example.test/v1/live".to_string(),
            headers: BTreeMap::new(),
            content_type: None,
            content_encoding: None,
            body: RequestBody {
                json_body: None,
                body_bytes_b64: None,
                body_ref: None,
            },
            stream: true,
            client_api_format: "codex:live".to_string(),
            provider_api_format: "codex:live".to_string(),
            model_name: Some("gpt-live".to_string()),
            proxy: None,
            transport_profile: None,
            timeouts: Some(ExecutionTimeouts::default()),
        },
        report_kind: Some("openai_responses_stream".to_string()),
        report_context: Some(json!({
            "user_id": "user-live",
            "api_key_id": "gateway-key-live",
            "trace_id": "trace-live"
        })),
    }
}

#[test]
fn direct_terminal_audit_is_opaque_unmetered_and_void_eligible() {
    let audit =
        LiveSessionAudit::from_attempt(&sample_attempt(), LiveAuditTransport::DirectWebSocket);
    let event = audit.build_terminal_event(LiveSessionTerminal {
        disposition: LiveSessionDisposition::Completed,
        status_code: 200,
        termination: "client_close_frame",
        elapsed_ms: 1234,
        first_upstream_frame_ms: Some(42),
        client_frames: 3,
        client_bytes: 128,
        upstream_frames: 5,
        upstream_bytes: 512,
    });

    assert_eq!(event.event_type, UsageEventType::Completed);
    assert_eq!(event.data.input_tokens, None);
    assert_eq!(event.data.total_cost_usd, None);
    let metadata = event.data.request_metadata.expect("metadata");
    assert_eq!(metadata[USAGE_AVAILABLE_METADATA_KEY], false);
    assert_eq!(metadata[USAGE_PRICING_AVAILABLE_METADATA_KEY], false);
    assert_eq!(metadata[WEBSOCKET_MODE_METADATA_KEY], true);
    assert_eq!(
        metadata[WEBSOCKET_TRANSPORT_METADATA_KEY],
        "codex_live_direct"
    );
    assert_eq!(metadata[LIVE_SESSION_METADATA_KEY]["client_frames"], 3);
    assert_eq!(
        metadata[LIVE_SESSION_METADATA_KEY]["usage_state"],
        "unavailable"
    );
}

#[test]
fn call_create_is_webrtc_not_websocket() {
    let mut context = Some(json!({"trace_id": "trace-live"}));
    mark_live_call_create_report_context(&mut context);
    let context = context.expect("context");

    assert_eq!(context[USAGE_AVAILABLE_METADATA_KEY], false);
    assert_eq!(context[USAGE_PRICING_AVAILABLE_METADATA_KEY], false);
    assert_eq!(context[WEBSOCKET_MODE_METADATA_KEY], false);
    assert!(context.get(WEBSOCKET_TRANSPORT_METADATA_KEY).is_none());
    assert_eq!(context[LIVE_SESSION_METADATA_KEY]["transport"], "webrtc");

    let mut sensitive_attempt = sample_attempt();
    sensitive_attempt.plan.headers.insert(
        "authorization".to_string(),
        "Bearer upstream-token-sentinel".to_string(),
    );
    sensitive_attempt.plan.body.json_body = Some(json!({
        "sdp": "sdp-secret-sentinel",
        "session": {"instructions": "instruction-secret-sentinel"}
    }));
    sensitive_attempt.report_context = Some(json!({
        "trace_id": "trace-live",
        "user_id": "user-live",
        "api_key_id": "gateway-key-live",
        "original_headers": {
            "authorization": "Bearer downstream-token-sentinel"
        },
        "original_request_body": {
            "sdp": "sdp-secret-sentinel",
            "session": {"instructions": "instruction-secret-sentinel"}
        },
        "provider_request_headers": {
            "authorization": "Bearer upstream-token-sentinel"
        },
        "provider_request_body": {
            "sdp": "sdp-secret-sentinel",
            "session": {"instructions": "instruction-secret-sentinel"}
        }
    }));
    let event = LiveSessionAudit::from_attempt(&sensitive_attempt, LiveAuditTransport::WebRtc)
        .build_terminal_event(LiveSessionTerminal::completed(201, "call_created", 18));
    let serialized_event = serde_json::to_string(&event).expect("event should serialize");
    for sentinel in [
        "sdp-secret-sentinel",
        "instruction-secret-sentinel",
        "downstream-token-sentinel",
        "upstream-token-sentinel",
    ] {
        assert!(!serialized_event.contains(sentinel));
    }
    let record = build_upsert_usage_record_from_event(&event)
        .expect("Live call-create usage record should build");
    let serialized_record = serde_json::to_string(&record).expect("usage record should serialize");
    for sentinel in [
        "sdp-secret-sentinel",
        "instruction-secret-sentinel",
        "downstream-token-sentinel",
        "upstream-token-sentinel",
    ] {
        assert!(!serialized_record.contains(sentinel));
    }
    assert_eq!(record.status, "completed");
    assert_eq!(record.billing_status, "void");
    assert_eq!(record.status_code, Some(201));
    assert_eq!(record.request_type.as_deref(), Some("live"));
    assert_eq!(record.api_format.as_deref(), Some("codex:live"));
    assert_eq!(record.is_stream, Some(false));
    assert_eq!(record.total_tokens, None);
    assert_eq!(record.total_cost_usd, None);
    assert!(record.request_headers.is_none());
    assert!(record.request_body.is_none());
    assert!(record.provider_request_headers.is_none());
    assert!(record.provider_request_body.is_none());
    let metadata = record.request_metadata.expect("call-create metadata");
    assert_eq!(metadata[WEBSOCKET_MODE_METADATA_KEY], false);
    assert!(metadata.get(WEBSOCKET_TRANSPORT_METADATA_KEY).is_none());
    assert_eq!(metadata[USAGE_AVAILABLE_METADATA_KEY], false);
    assert_eq!(metadata[USAGE_PRICING_AVAILABLE_METADATA_KEY], false);
    assert_eq!(metadata[LIVE_SESSION_METADATA_KEY]["mode"], "call_create");
    assert_eq!(
        metadata[LIVE_SESSION_METADATA_KEY]["termination"],
        "call_created"
    );
}

#[test]
fn call_create_capture_scrubber_removes_every_http_surface() {
    let secret = json!({"secret": "live-http-capture-sentinel"});
    let secret_ref = Some("usage://live-http-capture-sentinel".to_string());
    let mut data = UsageEventData {
        provider_name: "Codex".to_string(),
        model: "gpt-live".to_string(),
        request_type: Some("live".to_string()),
        api_format: Some("codex:live".to_string()),
        status_code: Some(201),
        request_headers: Some(secret.clone()),
        request_body: Some(secret.clone()),
        request_body_ref: secret_ref.clone(),
        request_body_state: Some(UsageBodyCaptureState::Inline),
        provider_request_headers: Some(secret.clone()),
        provider_request_body: Some(secret.clone()),
        provider_request_body_ref: secret_ref.clone(),
        provider_request_body_state: Some(UsageBodyCaptureState::Reference),
        response_headers: Some(secret.clone()),
        response_body: Some(secret.clone()),
        response_body_ref: secret_ref.clone(),
        response_body_state: Some(UsageBodyCaptureState::Truncated),
        client_response_headers: Some(secret.clone()),
        client_response_body: Some(secret),
        client_response_body_ref: secret_ref,
        client_response_body_state: Some(UsageBodyCaptureState::Unavailable),
        request_metadata: Some(json!({
            "request_body_ref": "usage://live-http-capture-sentinel/request",
            "provider_request_body_ref": "usage://live-http-capture-sentinel/provider-request",
            "response_body_ref": "usage://live-http-capture-sentinel/response",
            "client_response_body_ref": "usage://live-http-capture-sentinel/client-response",
            "provider_request_body_base64_bytes": 101,
            "provider_response_body_base64_bytes": 202,
            "client_response_body_base64_bytes": 303,
            "body_size": 404,
            "retained": true,
        })),
        ..UsageEventData::default()
    };

    clear_live_call_create_http_capture(&mut data);

    for value in [
        data.request_headers.as_ref(),
        data.request_body.as_ref(),
        data.provider_request_headers.as_ref(),
        data.provider_request_body.as_ref(),
        data.response_headers.as_ref(),
        data.response_body.as_ref(),
        data.client_response_headers.as_ref(),
        data.client_response_body.as_ref(),
    ] {
        assert!(value.is_none());
    }
    assert!(data.request_body_ref.is_none());
    assert!(data.provider_request_body_ref.is_none());
    assert!(data.response_body_ref.is_none());
    assert!(data.client_response_body_ref.is_none());
    assert_eq!(data.request_body_state, Some(UsageBodyCaptureState::None));
    assert_eq!(
        data.provider_request_body_state,
        Some(UsageBodyCaptureState::None)
    );
    assert_eq!(data.response_body_state, Some(UsageBodyCaptureState::None));
    assert_eq!(
        data.client_response_body_state,
        Some(UsageBodyCaptureState::None)
    );
    let metadata = data
        .request_metadata
        .as_ref()
        .and_then(Value::as_object)
        .expect("capture metadata should remain an object");
    for key in [
        "request_body_ref",
        "provider_request_body_ref",
        "response_body_ref",
        "client_response_body_ref",
        "provider_request_body_base64_bytes",
        "provider_response_body_base64_bytes",
        "client_response_body_base64_bytes",
        "body_size",
    ] {
        assert!(metadata.get(key).is_none());
    }
    assert_eq!(metadata.get("retained"), Some(&Value::Bool(true)));

    let event = UsageEvent::new(UsageEventType::Completed, "live-capture", data);
    let serialized_event = serde_json::to_string(&event).expect("event should serialize");
    assert!(!serialized_event.contains("live-http-capture-sentinel"));
    let record = build_upsert_usage_record_from_event(&event)
        .expect("scrubbed Live call-create record should build");
    let serialized_record = serde_json::to_string(&record).expect("record should serialize");
    assert!(!serialized_record.contains("live-http-capture-sentinel"));
    assert!(record.request_headers.is_none());
    assert!(record.request_body.is_none());
    assert!(record.request_body_ref.is_none());
    assert!(record.provider_request_headers.is_none());
    assert!(record.provider_request_body.is_none());
    assert!(record.provider_request_body_ref.is_none());
    assert!(record.response_headers.is_none());
    assert!(record.response_body.is_none());
    assert!(record.response_body_ref.is_none());
    assert!(record.client_response_headers.is_none());
    assert!(record.client_response_body.is_none());
    assert!(record.client_response_body_ref.is_none());
}

#[test]
fn candidate_unavailable_call_create_is_failed_void_unmetered_live_http() {
    let mut decision = GatewayControlDecision::synthetic(
        "/v1/live",
        Some("ai_public".to_string()),
        Some("codex".to_string()),
        Some("live".to_string()),
        Some("codex:live".to_string()),
    );
    decision.auth_context = Some(GatewayControlAuthContext {
        user_id: "user-live-preflight".to_string(),
        api_key_id: "key-live-preflight".to_string(),
        username: Some("live-user".to_string()),
        api_key_name: Some("live-key".to_string()),
        balance_remaining: None,
        access_allowed: true,
        user_rate_limit: None,
        api_key_rate_limit: None,
        api_key_is_standalone: true,
        admin_bypass_limits: false,
        local_rejection: None,
        allowed_models: None,
        ip_rules: None,
        verified_api_key_hash: None,
    });
    let diagnostic = LocalExecutionRuntimeMissDiagnostic {
        reason: "candidate_list_empty".to_string(),
        route_family: Some("codex".to_string()),
        route_kind: Some("live".to_string()),
        requested_model: Some("gpt-live-unmapped".to_string()),
        ..LocalExecutionRuntimeMissDiagnostic::default()
    };

    let event = build_live_preflight_event(
        Some(&decision),
        "trace-live-preflight",
        "/v1/realtime/calls",
        Some("gpt-live-unmapped"),
        LiveAuditTransport::WebRtc,
        LiveSessionTerminal::failure(503, "candidate_unavailable", 37),
        Some(&diagnostic),
    );
    assert_eq!(event.event_type, UsageEventType::Failed);
    assert_eq!(event.data.request_type.as_deref(), Some("live"));
    assert_eq!(event.data.api_format.as_deref(), Some("codex:live"));
    assert_eq!(event.data.model, "gpt-live-unmapped");
    assert_eq!(event.data.status_code, Some(503));
    assert_eq!(event.data.is_stream, Some(false));
    assert!(event.data.provider_id.is_none());
    assert!(event.data.request_headers.is_none());
    assert!(event.data.request_body.is_none());
    assert!(event.data.provider_request_headers.is_none());
    assert!(event.data.provider_request_body.is_none());

    let record = build_upsert_usage_record_from_event(&event)
        .expect("Live preflight usage record should build");
    assert_eq!(record.status, "failed");
    assert_eq!(record.billing_status, "void");
    assert_eq!(record.status_code, Some(503));
    assert_eq!(record.request_type.as_deref(), Some("live"));
    assert_eq!(record.api_format.as_deref(), Some("codex:live"));
    assert_eq!(record.total_tokens, None);
    assert_eq!(record.total_cost_usd, None);
    let metadata = record.request_metadata.expect("Live metadata");
    assert_eq!(metadata[USAGE_AVAILABLE_METADATA_KEY], false);
    assert_eq!(metadata[USAGE_PRICING_AVAILABLE_METADATA_KEY], false);
    assert_eq!(metadata[WEBSOCKET_MODE_METADATA_KEY], false);
    assert!(metadata.get(WEBSOCKET_TRANSPORT_METADATA_KEY).is_none());
    assert_eq!(metadata["request_path"], "/v1/realtime/calls");
    assert_eq!(
        metadata[LIVE_SESSION_METADATA_KEY]["termination"],
        "candidate_unavailable"
    );
    assert_eq!(metadata[LIVE_SESSION_METADATA_KEY]["state"], "failed");
}

#[tokio::test]
async fn call_create_guard_records_cancellation_once_and_disarms_after_explicit_finish() {
    let usage_repository = Arc::new(InMemoryUsageReadRepository::default());
    let state = AppState::new()
        .expect("gateway state should build")
        .with_usage_data_repository_for_tests(Arc::clone(&usage_repository))
        .with_usage_runtime_for_tests(crate::usage::UsageRuntimeConfig {
            enabled: true,
            ..crate::usage::UsageRuntimeConfig::default()
        });
    let decision = GatewayControlDecision::synthetic(
        "/v1/live",
        Some("ai_public".to_string()),
        Some("codex".to_string()),
        Some("live".to_string()),
        Some("codex:live".to_string()),
    );

    {
        let mut guard = LiveCallCreateAuditGuard::new(
            &state,
            Some(&decision),
            "live-call-create-cancelled",
            "/v1/live",
        );
        guard.set_validated_client_model("gpt-live-cancelled");
    }
    {
        let mut guard = LiveCallCreateAuditGuard::new(
            &state,
            Some(&decision),
            "live-call-create-explicit",
            "/v1/live",
        );
        guard.set_validated_client_model("gpt-live-explicit");
        guard.fail(http::StatusCode::BAD_REQUEST, "explicit_failure");
    }

    let (cancelled, explicit) = tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            let cancelled = usage_repository
                .find_by_request_id("live-call-create-cancelled")
                .await
                .expect("cancelled Live usage read should succeed");
            let explicit = usage_repository
                .find_by_request_id("live-call-create-explicit")
                .await
                .expect("explicit Live usage read should succeed");
            if let (Some(cancelled), Some(explicit)) = (cancelled, explicit) {
                break (cancelled, explicit);
            }
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("both detached Live audits should persist before timeout");

    assert_eq!(cancelled.status, "cancelled");
    assert_eq!(cancelled.billing_status, "void");
    assert_eq!(cancelled.status_code, Some(499));
    assert_eq!(cancelled.request_type.as_deref(), Some("live"));
    assert_eq!(cancelled.api_format.as_deref(), Some("codex:live"));
    assert_eq!(cancelled.model, "gpt-live-cancelled");
    assert_eq!(
        cancelled
            .request_metadata
            .as_ref()
            .and_then(|metadata| { metadata[LIVE_SESSION_METADATA_KEY]["termination"].as_str() }),
        Some("request_future_cancelled")
    );

    // Dropping the explicitly-finished guard must not enqueue a second
    // cancellation that races with or overwrites its intended terminal.
    tokio::time::sleep(Duration::from_millis(25)).await;
    let explicit = usage_repository
        .find_by_request_id("live-call-create-explicit")
        .await
        .expect("explicit Live usage read should succeed")
        .expect("explicit Live usage should remain present");
    assert_eq!(explicit.status, "failed");
    assert_eq!(explicit.status_code, Some(400));
    assert_eq!(
        explicit
            .request_metadata
            .as_ref()
            .and_then(|metadata| { metadata[LIVE_SESSION_METADATA_KEY]["termination"].as_str() }),
        Some("explicit_failure")
    );

    let rows = usage_repository
        .list_usage_audits(&UsageAuditListQuery {
            limit: Some(10),
            ..UsageAuditListQuery::default()
        })
        .await
        .expect("Live usage list should succeed");
    assert_eq!(rows.len(), 2);
}

#[tokio::test]
async fn websocket_preflight_failure_is_persisted_as_one_void_websocket_row() {
    let usage_repository = Arc::new(InMemoryUsageReadRepository::default());
    let state = AppState::new()
        .expect("gateway state should build")
        .with_usage_data_repository_for_tests(Arc::clone(&usage_repository))
        .with_usage_runtime_for_tests(crate::usage::UsageRuntimeConfig {
            enabled: true,
            ..crate::usage::UsageRuntimeConfig::default()
        });
    let mut decision = GatewayControlDecision::synthetic(
        "/v1/realtime",
        Some("ai_public".to_string()),
        Some("codex".to_string()),
        Some("live".to_string()),
        Some("codex:live".to_string()),
    );
    decision.auth_context = Some(GatewayControlAuthContext {
        user_id: "user-live-ws-preflight".to_string(),
        api_key_id: "key-live-ws-preflight".to_string(),
        username: Some("live-ws-user".to_string()),
        api_key_name: Some("live-ws-key".to_string()),
        balance_remaining: None,
        access_allowed: true,
        user_rate_limit: None,
        api_key_rate_limit: None,
        api_key_is_standalone: true,
        admin_bypass_limits: false,
        local_rejection: None,
        allowed_models: None,
        ip_rules: None,
        verified_api_key_hash: None,
    });

    record_live_websocket_preflight_failure(
        &state,
        &decision,
        "live-ws-preflight-failed",
        "/v1/realtime",
        Some("model=gpt-realtime-1.5"),
        http::StatusCode::SERVICE_UNAVAILABLE,
        "candidate_unavailable",
    );

    let record = tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            if let Some(record) = usage_repository
                .find_by_request_id("live-ws-preflight-failed")
                .await
                .expect("Live WebSocket preflight usage read should succeed")
            {
                break record;
            }
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("Live WebSocket preflight audit should persist before timeout");

    assert_eq!(record.status, "failed");
    assert_eq!(record.billing_status, "void");
    assert_eq!(record.status_code, Some(503));
    assert_eq!(record.request_type.as_deref(), Some("live"));
    assert_eq!(record.api_format.as_deref(), Some("codex:live"));
    assert_eq!(record.model, "gpt-realtime-1.5");
    assert!(record.is_stream);
    assert!(record.is_websocket());
    assert_eq!(record.websocket_transport(), Some("codex_live_direct"));
    assert!(!record.usage_available());
    assert!(!record.usage_pricing_available());
    assert_eq!(record.input_tokens, 0);
    assert_eq!(record.output_tokens, 0);
    assert_eq!(record.total_tokens, 0);
    assert_eq!(record.total_cost_usd, 0.0);
    assert_eq!(record.actual_total_cost_usd, 0.0);
    assert_eq!(
        record.execution_path.as_deref(),
        Some("codex_live_websocket_preflight")
    );

    let rows = usage_repository
        .list_usage_audits(&UsageAuditListQuery {
            limit: Some(10),
            ..UsageAuditListQuery::default()
        })
        .await
        .expect("Live WebSocket usage list should succeed");
    assert_eq!(rows.len(), 1);
}

#[test]
fn call_create_guard_drop_without_tokio_runtime_does_not_panic() {
    let state = AppState::new()
        .expect("gateway state should build")
        .with_usage_runtime_for_tests(crate::usage::UsageRuntimeConfig {
            enabled: true,
            ..crate::usage::UsageRuntimeConfig::default()
        });
    let guard =
        LiveCallCreateAuditGuard::new(&state, None, "live-call-create-without-runtime", "/v1/live");
    drop(guard);
}
