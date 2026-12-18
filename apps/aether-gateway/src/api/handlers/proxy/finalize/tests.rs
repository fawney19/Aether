use super::{apply_sensitive_route_cache_policy, finalize_gateway_response, request_wants_stream};
use crate::api::control::{GatewayControlDecision, GatewayPublicRequestContext};
use crate::AppState;
use axum::body::{Body, Bytes};
use axum::http::{HeaderMap, HeaderValue, Method, Response, StatusCode};
use std::sync::{Arc, Mutex};
use std::time::Instant;
use tracing_subscriber::filter::LevelFilter;
use tracing_subscriber::prelude::*;

#[derive(Clone, Default)]
struct SharedBuffer(Arc<Mutex<Vec<u8>>>);

struct SharedBufferWriter(Arc<Mutex<Vec<u8>>>);

#[test]
fn admin_responses_are_never_cacheable() {
    let mut headers = HeaderMap::new();
    headers.insert(
        http::header::CACHE_CONTROL,
        HeaderValue::from_static("public, max-age=3600"),
    );

    apply_sensitive_route_cache_policy(
        &mut headers,
        "/api/admin/endpoints/keys/key-1/reveal?include_key=true",
        None,
    );

    assert_eq!(
        headers.get(http::header::CACHE_CONTROL),
        Some(&HeaderValue::from_static("no-store"))
    );
    assert_eq!(
        headers.get(http::header::PRAGMA),
        Some(&HeaderValue::from_static("no-cache"))
    );
}

#[test]
fn raw_body_no_transform_survives_sensitive_cache_policy() {
    let mut headers = HeaderMap::new();
    headers.append(
        http::header::CACHE_CONTROL,
        HeaderValue::from_static("public, max-age=3600"),
    );
    headers.append(
        http::header::CACHE_CONTROL,
        HeaderValue::from_static(" No-Transform "),
    );
    apply_sensitive_route_cache_policy(
        &mut headers,
        "/api/admin/usage/usage-1?body_format=raw",
        None,
    );
    assert_eq!(
        headers[http::header::CACHE_CONTROL],
        "no-store, no-transform"
    );
    assert_eq!(headers[http::header::PRAGMA], "no-cache");
}

#[test]
fn authenticated_user_data_responses_are_never_cacheable() {
    let mut headers = HeaderMap::new();
    headers.insert(
        http::header::CACHE_CONTROL,
        HeaderValue::from_static("public, max-age=3600"),
    );
    let decision = GatewayControlDecision::synthetic(
        "/api/wallet/transactions",
        Some("public_support".to_string()),
        Some("wallet".to_string()),
        Some("transactions".to_string()),
        None,
    );

    apply_sensitive_route_cache_policy(&mut headers, "/api/wallet/transactions", Some(&decision));

    assert_eq!(
        headers.get(http::header::CACHE_CONTROL),
        Some(&HeaderValue::from_static("no-store"))
    );
    assert_eq!(
        headers.get(http::header::PRAGMA),
        Some(&HeaderValue::from_static("no-cache"))
    );
}

#[test]
fn public_catalog_responses_keep_their_existing_cache_policy() {
    let mut headers = HeaderMap::new();
    headers.insert(
        http::header::CACHE_CONTROL,
        HeaderValue::from_static("public, max-age=3600"),
    );
    let decision = GatewayControlDecision::synthetic(
        "/api/public/models",
        Some("public_support".to_string()),
        Some("public_catalog".to_string()),
        Some("models".to_string()),
        None,
    );

    apply_sensitive_route_cache_policy(&mut headers, "/api/public/models", Some(&decision));

    assert_eq!(
        headers.get(http::header::CACHE_CONTROL),
        Some(&HeaderValue::from_static("public, max-age=3600"))
    );
    assert!(headers.get(http::header::PRAGMA).is_none());
}

#[test]
fn non_admin_responses_keep_their_existing_cache_policy() {
    let mut headers = HeaderMap::new();
    headers.insert(
        http::header::CACHE_CONTROL,
        HeaderValue::from_static("public, max-age=3600"),
    );

    apply_sensitive_route_cache_policy(&mut headers, "/api/models", None);

    assert_eq!(
        headers.get(http::header::CACHE_CONTROL),
        Some(&HeaderValue::from_static("public, max-age=3600"))
    );
    assert!(headers.get(http::header::PRAGMA).is_none());
}

impl SharedBuffer {
    fn lines(&self) -> Vec<serde_json::Value> {
        String::from_utf8(self.0.lock().expect("buffer should lock").clone())
            .expect("buffer should contain valid utf-8")
            .lines()
            .filter(|line| !line.trim().is_empty())
            .map(|line| serde_json::from_str(line).expect("json log line should parse"))
            .collect()
    }
}

impl std::io::Write for SharedBufferWriter {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0
            .lock()
            .expect("buffer should lock")
            .extend_from_slice(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl<'a> tracing_subscriber::fmt::writer::MakeWriter<'a> for SharedBuffer {
    type Writer = SharedBufferWriter;

    fn make_writer(&'a self) -> Self::Writer {
        SharedBufferWriter(Arc::clone(&self.0))
    }
}

#[test]
fn request_wants_stream_reads_zstd_encoded_json_body() {
    let request_context = GatewayPublicRequestContext {
        trace_id: "trace-zstd-stream".to_string(),
        request_method: Method::POST,
        request_path: "/v1/responses".to_string(),
        request_query_string: None,
        request_content_type: Some("application/json".to_string()),
        host_header: None,
        client_ip: None,
        control_decision: None,
    };
    let mut headers = HeaderMap::new();
    headers.insert(
        http::header::CONTENT_ENCODING,
        HeaderValue::from_static("zstd"),
    );
    let encoded = zstd::stream::encode_all(br#"{"stream":true}"#.as_slice(), 0)
        .expect("zstd body should encode");

    assert!(request_wants_stream(
        &request_context,
        &headers,
        &Bytes::from(encoded),
    ));
}

#[test]
fn finalize_gateway_response_logs_sanitized_path_and_query() {
    let state = AppState::new().expect("gateway state should build");
    let writer = SharedBuffer::default();
    let subscriber = tracing_subscriber::registry().with(
        tracing_subscriber::fmt::layer()
            .json()
            .flatten_event(true)
            .with_current_span(false)
            .with_span_list(false)
            .with_writer(writer.clone())
            .with_filter(LevelFilter::INFO),
    );
    let dispatch = tracing::Dispatch::new(subscriber);
    let _guard = tracing::dispatcher::set_default(&dispatch);
    let remote_addr = "127.0.0.1:8080"
        .parse()
        .expect("remote address should parse");
    let control_decision = GatewayControlDecision::synthetic(
        "/v1beta/models/gemini-3-flash-preview:generateContent",
        Some("ai_public".to_string()),
        Some("gemini".to_string()),
        Some("generate_content".to_string()),
        Some("gemini:generate_content".to_string()),
    );

    let response = Response::builder()
        .status(StatusCode::OK)
        .body(Body::empty())
        .expect("response should build");

    let _response = finalize_gateway_response(
        &state,
        response,
        "trace-finalize",
        &remote_addr,
        remote_addr.ip(),
        &Method::GET,
        "/v1beta/models/gemini-3-flash-preview:generateContent?key=secret&alt=sse",
        Some(&control_decision),
        "execution_runtime_sync",
        &Instant::now(),
        None,
    );

    let logs = writer.lines();
    assert_eq!(logs.len(), 1);
    assert_eq!(
        logs[0]["path"],
        "/v1beta/models/gemini-3-flash-preview:generateContent?alt=sse"
    );
}
