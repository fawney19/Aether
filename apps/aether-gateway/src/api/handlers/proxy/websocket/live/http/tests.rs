use std::sync::{Arc, Mutex};

use aether_contracts::{ExecutionPlan, ExecutionResult, ResponseBody};
use aether_data_contracts::repository::usage::UsageReadRepository;
use aether_data_runtime::repository::usage::InMemoryUsageReadRepository;
use axum::body::to_bytes;
use tracing_subscriber::filter::LevelFilter;
use tracing_subscriber::prelude::*;

use crate::api::control::GatewayControlDecision;
use crate::identity::GatewayControlAuthContext;

use super::*;

#[derive(Clone, Default)]
struct SharedLogBuffer(Arc<Mutex<Vec<u8>>>);

struct SharedLogWriter(Arc<Mutex<Vec<u8>>>);

impl SharedLogBuffer {
    fn lines(&self) -> Vec<serde_json::Value> {
        String::from_utf8(self.0.lock().expect("log buffer should lock").clone())
            .expect("logs should be valid UTF-8")
            .lines()
            .filter(|line| !line.trim().is_empty())
            .map(|line| serde_json::from_str(line).expect("log line should be valid JSON"))
            .collect()
    }
}

impl std::io::Write for SharedLogWriter {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0
            .lock()
            .expect("log buffer should lock")
            .extend_from_slice(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl<'a> tracing_subscriber::fmt::writer::MakeWriter<'a> for SharedLogBuffer {
    type Writer = SharedLogWriter;

    fn make_writer(&'a self) -> Self::Writer {
        SharedLogWriter(Arc::clone(&self.0))
    }
}

#[test]
fn preserved_wire_bytes_win_over_the_json_projection() {
    let result = ExecutionResult {
        request_id: "request".to_string(),
        candidate_id: None,
        status_code: 201,
        headers: Default::default(),
        response_observation: None,
        body: Some(ResponseBody {
            json_body: Some(json!({"projected": true})),
            body_bytes_b64: Some(
                base64::engine::general_purpose::STANDARD.encode(b"raw-sdp-answer"),
            ),
        }),
        telemetry: None,
        error: None,
    };
    let body = execution_result_body(&result).unwrap();
    assert_eq!(body.bytes, b"raw-sdp-answer");
    assert!(body.preserves_wire_encoding);
}

#[test]
fn live_call_bodies_are_bytes_only_and_do_not_enter_report_context() {
    let session = json!({
        "model": "provider-live-model",
        "instructions": "opaque private instructions",
        "future_capability": {"enabled": true}
    });
    let sdp = "v=0\r\no=private-live-offer";
    let provider_body_marker = json!({"model": "provider-live-model"});

    for auth_mode in [LiveAuthMode::ApiKey, LiveAuthMode::ChatGptOauth] {
        let (content_type, encoded) =
            build_live_call_provider_body(auth_mode, sdp, &session).unwrap();
        let report_context = aether_ai_serving::augment_sync_report_context(
            Some(json!({"trace_id": "trace-live"})),
            &BTreeMap::new(),
            &provider_body_marker,
        )
        .unwrap()
        .unwrap();
        assert!(report_context.get("provider_request_body").is_none());
        assert!(!report_context.to_string().contains("private-live-offer"));
        assert!(!report_context
            .to_string()
            .contains("opaque private instructions"));

        let plan_body = aether_ai_serving::resolve_ai_passthrough_sync_request_body(
            Some(provider_body_marker.clone()),
            Some(encoded.clone()),
        );
        assert!(plan_body.json_body.is_none());
        assert_eq!(plan_body.body_bytes_b64.as_deref(), Some(encoded.as_str()));
        let usage_plan = ExecutionPlan {
            target: Default::default(),
            request_id: "trace-live".to_string(),
            candidate_id: Some("candidate-live".to_string()),
            provider_name: Some("codex".to_string()),
            provider_id: "provider-live".to_string(),
            endpoint_id: "endpoint-live".to_string(),
            key_id: "key-live".to_string(),
            method: "POST".to_string(),
            url: "https://api.openai.com/v1/live".to_string(),
            headers: BTreeMap::new(),
            content_type: Some(content_type.clone()),
            content_encoding: None,
            body: plan_body,
            stream: false,
            client_api_format: "openai:responses".to_string(),
            provider_api_format: "openai:responses".to_string(),
            model_name: Some("provider-live-model".to_string()),
            proxy: None,
            transport_profile: None,
            timeouts: None,
        };
        let usage_seed = aether_usage_runtime::build_terminal_usage_context_seed(
            &usage_plan,
            Some(&report_context),
        );
        assert!(usage_seed.provider_request.is_none());
        assert!(!usage_seed
            .request_metadata
            .as_ref()
            .map(ToString::to_string)
            .unwrap_or_default()
            .contains("private-live-offer"));

        let wire = base64::engine::general_purpose::STANDARD
            .decode(encoded)
            .unwrap();
        match auth_mode {
            LiveAuthMode::ApiKey => {
                let parsed = parse_live_multipart(content_type.as_str(), wire.as_slice())
                    .expect("API-key multipart should round-trip");
                assert_eq!(parsed.sdp, sdp);
                assert_eq!(parsed.session, session);
            }
            LiveAuthMode::ChatGptOauth => {
                assert_eq!(content_type, "application/json");
                let decoded: serde_json::Value =
                    serde_json::from_slice(wire.as_slice()).expect("OAuth JSON should round-trip");
                assert_eq!(decoded["sdp"], sdp);
                assert_eq!(decoded["session"], session);
                assert_eq!(decoded["session"]["model"], "provider-live-model");
                assert_eq!(
                    decoded["session"]["future_capability"],
                    json!({"enabled": true})
                );
            }
        }
    }
}

#[test]
fn live_call_request_headers_replace_stale_body_and_encoding_metadata() {
    let mut headers = BTreeMap::from([
        ("Content-Type".to_string(), "stale".to_string()),
        ("CONTENT-LENGTH".to_string(), "42".to_string()),
        ("Content-Encoding".to_string(), "gzip".to_string()),
        ("Accept".to_string(), "application/json".to_string()),
        ("ACCEPT-ENCODING".to_string(), "br, gzip".to_string()),
        ("x-future".to_string(), "opaque".to_string()),
    ]);
    prepare_live_call_request_headers(&mut headers, "multipart/form-data; boundary=live-test");

    assert_eq!(
        header_value(&headers, "content-type"),
        Some("multipart/form-data; boundary=live-test")
    );
    assert_eq!(header_value(&headers, "accept"), Some("application/sdp"));
    assert_eq!(header_value(&headers, "accept-encoding"), Some("identity"));
    assert_eq!(header_value(&headers, "content-length"), None);
    assert_eq!(header_value(&headers, "content-encoding"), None);
    assert_eq!(headers.get("x-future").map(String::as_str), Some("opaque"));
}

#[test]
fn live_response_headers_never_expose_upstream_location_or_cookies() {
    let headers = BTreeMap::from([
        (
            "Location".to_string(),
            "https://upstream/v1/live/secret".to_string(),
        ),
        ("SET-COOKIE".to_string(), "session=secret".to_string()),
        ("Set-Cookie2".to_string(), "legacy=secret".to_string()),
        ("Content-Length".to_string(), "128".to_string()),
        ("Content-Encoding".to_string(), "gzip".to_string()),
        ("x-future".to_string(), "opaque".to_string()),
    ]);

    let sanitized = sanitized_live_response_headers(&headers, true);
    assert_eq!(header_value(&sanitized, "location"), None);
    assert_eq!(header_value(&sanitized, "set-cookie"), None);
    assert_eq!(header_value(&sanitized, "set-cookie2"), None);
    assert_eq!(header_value(&sanitized, "content-length"), Some("128"));
    assert_eq!(header_value(&sanitized, "content-encoding"), Some("gzip"));
    assert_eq!(header_value(&sanitized, "x-future"), Some("opaque"));
}

#[test]
fn rebuilt_live_response_body_drops_stale_length_and_encoding() {
    let headers = BTreeMap::from([
        ("content-length".to_string(), "128".to_string()),
        ("content-encoding".to_string(), "gzip".to_string()),
        ("content-type".to_string(), "application/json".to_string()),
    ]);

    let sanitized = sanitized_live_response_headers(&headers, false);
    assert_eq!(header_value(&sanitized, "content-length"), None);
    assert_eq!(header_value(&sanitized, "content-encoding"), None);
    assert_eq!(
        header_value(&sanitized, "content-type"),
        Some("application/json")
    );
}

#[test]
fn live_http_handler_future_stays_stack_bounded() {
    let state = AppState::new().expect("gateway state should build");
    let request_context = GatewayPublicRequestContext {
        trace_id: "trace-live-future-size".to_string(),
        request_method: http::Method::POST,
        request_path: "/v1/live".to_string(),
        request_query_string: None,
        request_content_type: None,
        host_header: None,
        client_ip: None,
        control_decision: None,
    };
    let (parts, _) = http::Request::builder()
        .method(http::Method::POST)
        .uri("/v1/live")
        .body(())
        .expect("request should build")
        .into_parts();
    let remote_addr = "127.0.0.1:65002"
        .parse()
        .expect("remote address should parse");
    let future = maybe_handle_live_http(&state, &request_context, &parts, None, &remote_addr);
    let future_size = std::mem::size_of_val(&future);
    assert!(
        future_size <= 4 * 1024,
        "Live HTTP handler future grew to {future_size} bytes"
    );
}

#[tokio::test]
async fn ordinary_openai_realtime_call_is_not_intercepted_by_codex_live() {
    let decision = GatewayControlDecision::synthetic(
        "/v1/realtime/calls",
        Some("ai_public".to_string()),
        Some("openai".to_string()),
        Some("realtime".to_string()),
        Some("openai:realtime".to_string()),
    );
    let request_context = GatewayPublicRequestContext {
        trace_id: "trace-ordinary-realtime-call".to_string(),
        request_method: http::Method::POST,
        request_path: "/v1/realtime/calls".to_string(),
        request_query_string: None,
        request_content_type: Some("application/sdp".to_string()),
        host_header: None,
        client_ip: None,
        control_decision: Some(decision),
    };
    let (parts, _) = http::Request::builder()
        .method(http::Method::POST)
        .uri("/v1/realtime/calls")
        .body(())
        .expect("request should build")
        .into_parts();

    let response = maybe_handle_live_http(
        &AppState::new().expect("gateway state should build"),
        &request_context,
        &parts,
        None,
        &"127.0.0.1:65003".parse().unwrap(),
    )
    .await
    .expect("ordinary Realtime hook check should succeed");

    assert!(response.is_none());
}

#[tokio::test]
async fn codex_realtime_call_remains_on_the_live_handler() {
    let mut decision = GatewayControlDecision::synthetic(
        "/v1/realtime/calls",
        Some("ai_public".to_string()),
        Some("codex".to_string()),
        Some("live".to_string()),
        Some("codex:live".to_string()),
    );
    decision.auth_context = Some(GatewayControlAuthContext {
        user_id: "user-codex-realtime".to_string(),
        api_key_id: "key-codex-realtime".to_string(),
        username: Some("codex-realtime".to_string()),
        api_key_name: Some("codex-realtime".to_string()),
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
    let request_context = GatewayPublicRequestContext {
        trace_id: "trace-codex-realtime-call".to_string(),
        request_method: http::Method::POST,
        request_path: "/v1/realtime/calls".to_string(),
        request_query_string: Some("intent=quicksilver&architecture=avas".to_string()),
        request_content_type: Some("multipart/form-data".to_string()),
        host_header: None,
        client_ip: None,
        control_decision: Some(decision),
    };
    let (parts, _) = http::Request::builder()
        .method(http::Method::POST)
        .uri("/v1/realtime/calls?intent=quicksilver&architecture=avas")
        .body(())
        .expect("request should build")
        .into_parts();

    let response = maybe_handle_live_http(
        &AppState::new().expect("gateway state should build"),
        &request_context,
        &parts,
        None,
        &"127.0.0.1:65004".parse().unwrap(),
    )
    .await
    .expect("Codex Realtime hook check should succeed")
    .expect("Codex Realtime call must stay on the Live handler");

    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn finite_balance_post_live_fails_before_parsing_or_upstream_execution() {
    let mut decision = GatewayControlDecision::synthetic(
        "/v1/live",
        Some("ai_public".to_string()),
        Some("openai".to_string()),
        Some("codex_live".to_string()),
        Some("openai:responses".to_string()),
    );
    decision.auth_context = Some(GatewayControlAuthContext {
        user_id: "user-finite".to_string(),
        api_key_id: "key-finite".to_string(),
        username: Some("finite".to_string()),
        api_key_name: Some("finite".to_string()),
        balance_remaining: Some(1.25),
        access_allowed: true,
        user_rate_limit: None,
        api_key_rate_limit: None,
        api_key_is_standalone: false,
        admin_bypass_limits: false,
        local_rejection: None,
        allowed_models: None,
        ip_rules: None,
        verified_api_key_hash: None,
    });
    let request_context = GatewayPublicRequestContext {
        trace_id: "trace-live-finite".to_string(),
        request_method: http::Method::POST,
        request_path: "/v1/live".to_string(),
        request_query_string: None,
        request_content_type: None,
        host_header: None,
        client_ip: None,
        control_decision: Some(decision),
    };
    let (parts, _) = http::Request::builder()
        .method(http::Method::POST)
        .uri("/v1/live")
        .body(())
        .unwrap()
        .into_parts();
    let response = maybe_handle_live_http(
        &AppState::new().expect("gateway state should build"),
        &request_context,
        &parts,
        None,
        &"127.0.0.1:65000".parse().unwrap(),
    )
    .await
    .unwrap()
    .expect("Live HTTP route must produce a local rejection");
    assert_eq!(response.status(), StatusCode::NOT_IMPLEMENTED);
    let body = to_bytes(response.into_body(), usize::MAX).await.unwrap();
    assert!(String::from_utf8_lossy(body.as_ref()).contains("finite-balance"));
}

#[tokio::test]
async fn post_live_without_a_candidate_returns_service_unavailable_and_clears_diagnostic() {
    let log_buffer = SharedLogBuffer::default();
    let subscriber = tracing_subscriber::registry().with(
        tracing_subscriber::fmt::layer()
            .json()
            .flatten_event(true)
            .with_current_span(false)
            .with_span_list(false)
            .with_writer(log_buffer.clone())
            .with_filter(LevelFilter::WARN),
    );
    let dispatch = tracing::Dispatch::new(subscriber);
    let _guard = tracing::dispatcher::set_default(&dispatch);
    let mut decision = GatewayControlDecision::synthetic(
        "/v1/live",
        Some("ai_public".to_string()),
        Some("codex".to_string()),
        Some("live".to_string()),
        Some("codex:live".to_string()),
    );
    decision.auth_context = Some(GatewayControlAuthContext {
        user_id: "user-live-unmapped".to_string(),
        api_key_id: "key-live-unmapped".to_string(),
        username: Some("unmapped".to_string()),
        api_key_name: Some("unmapped".to_string()),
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
    let request_context = GatewayPublicRequestContext {
        trace_id: "trace-live-unmapped".to_string(),
        request_method: http::Method::POST,
        request_path: "/v1/live".to_string(),
        request_query_string: None,
        request_content_type: Some("multipart/form-data".to_string()),
        host_header: None,
        client_ip: None,
        control_decision: Some(decision),
    };
    let (content_type, body) = build_live_multipart(
        "v=0\r\no=unmapped-live-offer",
        &json!({"model": "gpt-live-unmapped"}),
    );
    let (parts, _) = http::Request::builder()
        .method(http::Method::POST)
        .uri("/v1/live")
        .header(http::header::CONTENT_TYPE, content_type)
        .body(())
        .unwrap()
        .into_parts();
    let usage_repository = Arc::new(InMemoryUsageReadRepository::default());
    let state = AppState::new()
        .expect("gateway state should build")
        .with_usage_data_repository_for_tests(Arc::clone(&usage_repository))
        .with_usage_runtime_for_tests(crate::usage::UsageRuntimeConfig {
            enabled: true,
            ..crate::usage::UsageRuntimeConfig::default()
        });
    state.set_local_execution_runtime_miss_diagnostic(
        request_context.trace_id.as_str(),
        crate::LocalExecutionRuntimeMissDiagnostic {
            reason: "test_sentinel".to_string(),
            ..Default::default()
        },
    );

    let response = maybe_handle_live_http(
        &state,
        &request_context,
        &parts,
        Some(&Bytes::from(body)),
        &"127.0.0.1:65001".parse().unwrap(),
    )
    .await
    .unwrap()
    .expect("Live HTTP route must reject an unmapped model locally");

    assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(
        response
            .headers()
            .get(http::header::CONTENT_TYPE)
            .and_then(|value| value.to_str().ok()),
        Some("application/json")
    );
    assert_eq!(
        response
            .headers()
            .get(crate::api::constants::TRACE_ID_HEADER)
            .and_then(|value| value.to_str().ok()),
        Some(request_context.trace_id.as_str())
    );
    let body = to_bytes(response.into_body(), usize::MAX).await.unwrap();
    assert!(String::from_utf8_lossy(body.as_ref())
        .contains("No eligible Codex Live provider mapping is available"));
    assert!(state
        .take_local_execution_runtime_miss_diagnostic(request_context.trace_id.as_str())
        .is_none());

    let usage = tokio::time::timeout(std::time::Duration::from_secs(5), async {
        loop {
            if let Some(usage) = usage_repository
                .find_by_request_id(request_context.trace_id.as_str())
                .await
                .expect("Live preflight usage read should succeed")
            {
                break usage;
            }
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("Live preflight rejection should persist a usage row before timeout");
    assert_eq!(usage.status, "failed");
    assert_eq!(usage.billing_status, "void");
    assert_eq!(usage.status_code, Some(503));
    assert_eq!(usage.request_type.as_deref(), Some("live"));
    assert_eq!(usage.api_format.as_deref(), Some("codex:live"));
    assert_eq!(usage.model, "gpt-live-unmapped");
    assert!(!usage.is_stream);
    assert!(!usage.is_websocket());
    assert_eq!(usage.websocket_transport(), None);
    assert!(!usage.usage_available());
    assert!(!usage.usage_pricing_available());
    assert_eq!(usage.input_tokens, 0);
    assert_eq!(usage.output_tokens, 0);
    assert_eq!(usage.total_tokens, 0);
    assert_eq!(usage.total_cost_usd, 0.0);
    assert_eq!(usage.actual_total_cost_usd, 0.0);
    assert!(usage.request_headers.is_none());
    assert!(usage.request_body.is_none());
    assert!(usage.provider_request_headers.is_none());
    assert!(usage.provider_request_body.is_none());
    assert!(!serde_json::to_string(&usage)
        .expect("usage should serialize")
        .contains("unmapped-live-offer"));

    let logs = log_buffer.lines();
    let unavailable = logs
        .iter()
        .find(|entry| entry["event_name"] == "codex_live_call_candidate_unavailable")
        .expect("candidate miss should emit a dedicated structured log");
    assert_eq!(unavailable["status_code"], 503);
    assert_eq!(unavailable["client_model"], "gpt-live-unmapped");
    assert_eq!(unavailable["user_id"], "user-live-unmapped");
    assert_eq!(unavailable["api_key_id"], "key-live-unmapped");
    assert_eq!(unavailable["transport"], "webrtc");
    assert_eq!(unavailable["mode"], "call_create");
    assert!(!serde_json::to_string(&logs)
        .expect("logs should serialize")
        .contains("unmapped-live-offer"));
}
