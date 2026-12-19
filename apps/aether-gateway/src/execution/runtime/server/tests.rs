use super::{
    build_execution_runtime_router_with_request_concurrency_limit,
    build_execution_runtime_router_with_request_gates, execution_runtime_request_body_limit_bytes,
    validate_execution_runtime_tcp_bind, ExecutionRuntimeAppError, ExecutionRuntimeServerError,
    DISTRIBUTED_REQUEST_GATE_NAME,
};
use aether_contracts::{
    ExecutionPlan, ExecutionTimeouts, RequestBody, StreamFrame, StreamFrameType,
};
use aether_runtime_state::{
    MemoryRuntimeStateConfig, RuntimeSemaphore, RuntimeSemaphoreConfig, RuntimeState,
};
use axum::body::{Body, Bytes};
use axum::response::{IntoResponse, Response};
use axum::routing::any;
use axum::{extract::Request, Router};
use http::StatusCode;
use http_body_util::{BodyExt, Full};
use hyper::body::Incoming as HyperIncoming;
use hyper::{Request as HyperRequest, Response as HyperResponse};
use hyper_util::rt::{TokioExecutor, TokioIo};
use std::convert::Infallible;
use std::fs;
#[cfg(unix)]
use std::os::unix::fs::{FileTypeExt, MetadataExt};
#[cfg(unix)]
use std::os::unix::net::UnixListener as StdUnixListener;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tower::service_fn;

use crate::execution::runtime::ExecutionRuntimeTransportError;

fn distributed_gate(gate: &'static str, limit: usize) -> RuntimeSemaphore {
    RuntimeState::memory(MemoryRuntimeStateConfig::default())
        .semaphore(gate, limit, RuntimeSemaphoreConfig::default())
        .expect("distributed semaphore")
}

async fn start_server(app: Router) -> (String, tokio::task::JoinHandle<()>) {
    let listener = crate::tests::support::bind_loopback_listener()
        .await
        .expect("listener should bind");
    let addr = listener.local_addr().expect("local addr should resolve");
    let handle = tokio::spawn(async move {
        axum::serve(listener, app).await.expect("server should run");
    });
    (format!("http://{addr}"), handle)
}

#[test]
fn execution_runtime_tcp_bind_accepts_only_literal_loopback_addresses() {
    for bind in ["127.0.0.1:0", "127.42.17.9:5219", "[::1]:0"] {
        let address = validate_execution_runtime_tcp_bind(bind)
            .unwrap_or_else(|error| panic!("{bind} should be accepted: {error}"));
        assert!(address.ip().is_loopback());
    }
}

#[test]
fn execution_runtime_tcp_bind_rejects_wildcard_non_loopback_and_unparseable_addresses() {
    for bind in [
        "0.0.0.0:5219",
        "[::]:5219",
        "10.0.0.1:5219",
        "192.168.1.10:5219",
        "localhost:5219",
        "not-a-socket-address",
        "127.0.0.1",
    ] {
        assert!(
            validate_execution_runtime_tcp_bind(bind).is_err(),
            "{bind} must be rejected"
        );
    }
}

#[test]
fn execution_runtime_parser_defaults_preserve_high_http2_concurrency() {
    assert_eq!(
        super::EXECUTION_RUNTIME_HTTP2_MAX_CONCURRENT_STREAMS,
        16_384
    );
    assert_eq!(
        super::EXECUTION_RUNTIME_HTTP_HEADER_READ_TIMEOUT,
        std::time::Duration::from_secs(30)
    );
    assert_eq!(super::EXECUTION_RUNTIME_HTTP_HEADER_MAX_BYTES, 64 * 1024);
    assert_eq!(super::EXECUTION_RUNTIME_HTTP_MAX_HEADERS, 256);
}

#[test]
fn execution_runtime_request_body_limit_never_accepts_unbounded_sentinel() {
    assert_eq!(
        execution_runtime_request_body_limit_bytes(u64::MAX),
        super::EXECUTION_RUNTIME_REQUEST_BODY_HARD_LIMIT_BYTES
    );
    assert_eq!(
        execution_runtime_request_body_limit_bytes(512 * 1024 * 1024),
        super::EXECUTION_RUNTIME_REQUEST_BODY_HARD_LIMIT_BYTES
    );
    assert_eq!(execution_runtime_request_body_limit_bytes(1024), 1024);
}

#[tokio::test]
async fn execution_runtime_first_request_deadline_covers_partial_protocol_input() {
    let prefixes: &[&[u8]] = &[
        b"G",
        b"GET /health HTTP/1.1\r\nHost: localhost\r\n",
        b"PRI * HTTP/2.0\r\n\r\nSM\r\n",
    ];

    for prefix in prefixes {
        let (mut client, server) = tokio::io::duplex(16 * 1024);
        client
            .write_all(prefix)
            .await
            .expect("fixture prefix should be writable");

        let gate = super::ExecutionRuntimeFirstRequestGate::new();
        let service = service_fn(|_request: HyperRequest<HyperIncoming>| async {
            Ok::<_, Infallible>(HyperResponse::new(Full::new(bytes::Bytes::from_static(
                b"ok",
            ))))
        });
        let builder = super::execution_runtime_http_builder();
        let result = tokio::time::timeout(
            std::time::Duration::from_secs(1),
            super::drive_execution_runtime_connection(
                builder.serve_connection_with_upgrades(
                    TokioIo::new(server),
                    super::TowerToHyperService::new(super::ExecutionRuntimeFirstRequestService {
                        inner: service,
                        gate: gate.clone(),
                    }),
                ),
                gate,
                std::time::Duration::from_millis(5),
            ),
        )
        .await
        .expect("partial protocol input should hit the first-request deadline");
        assert!(result.is_ok());

        let mut byte = [0u8; 1];
        let read = tokio::time::timeout(std::time::Duration::from_secs(1), client.read(&mut byte))
            .await
            .expect("timed-out connection should close its peer");
        assert!(matches!(read, Ok(0) | Err(_)));
    }
}

#[tokio::test]
async fn execution_runtime_first_request_deadline_does_not_cut_off_body_streaming() {
    let (mut client, server) = tokio::io::duplex(16 * 1024);
    let gate = super::ExecutionRuntimeFirstRequestGate::new();
    let (headers_seen_tx, mut headers_seen_rx) = tokio::sync::mpsc::unbounded_channel();
    let service = service_fn(move |request: HyperRequest<HyperIncoming>| {
        let _ = headers_seen_tx.send(());
        async move {
            let body = request
                .into_body()
                .collect()
                .await
                .expect("test body should decode")
                .to_bytes();
            Ok::<_, Infallible>(HyperResponse::new(Full::new(body)))
        }
    });
    let builder = super::execution_runtime_http_builder();
    let server_task = tokio::spawn(async move {
        super::drive_execution_runtime_connection(
            builder.serve_connection_with_upgrades(
                TokioIo::new(server),
                super::TowerToHyperService::new(super::ExecutionRuntimeFirstRequestService {
                    inner: service,
                    gate: gate.clone(),
                }),
            ),
            gate,
            std::time::Duration::from_millis(20),
        )
        .await
    });

    let large_body = vec![b'x'; 128 * 1024];
    let request_headers = format!(
            "POST /health HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\nContent-Length: {}\r\n\r\n",
            large_body.len()
        );
    client
        .write_all(request_headers.as_bytes())
        .await
        .expect("request headers should be writable");
    tokio::time::timeout(std::time::Duration::from_secs(1), headers_seen_rx.recv())
        .await
        .expect("request headers should reach the service")
        .expect("service notification should remain available");

    tokio::time::sleep(std::time::Duration::from_millis(40)).await;
    // The parser's 64 KiB metadata buffer must not become a body-size or
    // body-throughput limit. Send a body larger than that buffer after the
    // first-request gate has opened and verify it is echoed intact.
    client
        .write_all(&large_body)
        .await
        .expect("body should remain writable after the header deadline");
    let mut response = Vec::new();
    tokio::time::timeout(
        std::time::Duration::from_secs(1),
        client.read_to_end(&mut response),
    )
    .await
    .expect("streaming response should complete")
    .expect("response should be readable");
    let result = server_task
        .await
        .expect("server connection task should join");
    assert!(result.is_ok());
    assert!(response
        .windows(large_body.len())
        .any(|window| window == large_body.as_slice()));
}

fn stream_plan(url: String) -> ExecutionPlan {
    ExecutionPlan {
        target: Default::default(),
        request_id: "req-1".into(),
        candidate_id: Some("cand-1".into()),
        provider_name: Some("openai".into()),
        provider_id: "prov-1".into(),
        endpoint_id: "ep-1".into(),
        key_id: "key-1".into(),
        method: "GET".into(),
        url,
        headers: std::collections::BTreeMap::new(),
        content_type: None,
        content_encoding: None,
        body: RequestBody {
            json_body: None,
            body_bytes_b64: None,
            body_ref: None,
        },
        stream: true,
        client_api_format: "openai:chat".into(),
        provider_api_format: "openai:chat".into(),
        model_name: Some("gpt-4.1".into()),
        proxy: None,
        transport_profile: None,
        timeouts: Some(ExecutionTimeouts {
            connect_ms: Some(5_000),
            total_ms: Some(30_000),
            ..ExecutionTimeouts::default()
        }),
    }
}

#[cfg(unix)]
fn test_socket_path() -> PathBuf {
    std::env::temp_dir()
        .join(format!("ar{}", uuid::Uuid::new_v4().simple()))
        .join("n")
        .join("s.sock")
}

#[cfg(unix)]
fn create_socket_fixture_dir(path: &std::path::Path) {
    // Other tests bind concurrently with a temporary process-wide umask.
    // Mirror the runtime's directory creation lock so owner traversal survives.
    let _lock = super::execution_socket_creation_lock().expect("socket creation lock");
    fs::create_dir_all(path).expect("fixture directory should be created");
}

#[cfg(unix)]
fn remove_test_socket_path(socket_path: &std::path::Path) {
    if let Some(parent) = socket_path.parent() {
        if let Some(root) = parent.parent() {
            let _ = fs::remove_dir_all(root);
        }
    }
}

#[cfg(unix)]
#[tokio::test]
async fn execution_runtime_unix_socket_and_new_parent_are_private() {
    let socket_path = test_socket_path();
    let listener = super::bind_secure_execution_runtime_socket(&socket_path)
        .await
        .expect("socket should bind");

    let socket_metadata = fs::symlink_metadata(&socket_path).expect("socket should exist");
    assert!(socket_metadata.file_type().is_socket());
    assert_eq!(socket_metadata.uid(), unsafe { libc::geteuid() });
    assert_eq!(socket_metadata.mode() & 0o777, 0o600);

    let parent = socket_path.parent().expect("socket should have a parent");
    let parent_mode = fs::symlink_metadata(parent)
        .expect("parent should exist")
        .mode()
        & 0o777;
    assert_eq!(parent_mode, 0o700);

    drop(listener);
    remove_test_socket_path(&socket_path);
}

#[cfg(unix)]
#[tokio::test]
async fn execution_runtime_unix_socket_rejects_regular_file_path() {
    let socket_path = test_socket_path();
    let parent = socket_path.parent().expect("socket should have a parent");
    create_socket_fixture_dir(parent);
    fs::write(&socket_path, b"do not replace this file").expect("file should be created");

    let error = super::bind_secure_execution_runtime_socket(&socket_path)
        .await
        .expect_err("regular file must not be replaced");
    assert_eq!(error.kind(), std::io::ErrorKind::PermissionDenied);
    assert_eq!(
        fs::read(&socket_path).expect("file should remain"),
        b"do not replace this file"
    );

    remove_test_socket_path(&socket_path);
}

#[cfg(unix)]
#[tokio::test]
async fn execution_runtime_unix_socket_rejects_symlink_path() {
    use std::os::unix::fs::symlink;

    let socket_path = test_socket_path();
    let parent = socket_path.parent().expect("socket should have a parent");
    create_socket_fixture_dir(parent);
    let target = parent.join("target");
    fs::write(&target, b"target must not be followed").expect("target should be created");
    symlink(&target, &socket_path).expect("symlink should be created");

    let error = super::bind_secure_execution_runtime_socket(&socket_path)
        .await
        .expect_err("symlink must not be replaced or followed");
    assert_eq!(error.kind(), std::io::ErrorKind::PermissionDenied);
    assert_eq!(
        fs::read(&target).expect("target should remain"),
        b"target must not be followed"
    );

    remove_test_socket_path(&socket_path);
}

#[cfg(unix)]
#[tokio::test]
async fn execution_runtime_unix_socket_rejects_untrusted_parent_symlink() {
    use std::os::unix::fs::symlink;

    let socket_path = test_socket_path();
    let parent_root = socket_path
        .parent()
        .and_then(std::path::Path::parent)
        .expect("socket should have a test root");
    create_socket_fixture_dir(parent_root);
    let target = parent_root.join("target");
    create_socket_fixture_dir(&target);
    let link = parent_root.join("link");
    symlink(&target, &link).expect("parent symlink should be created");
    let linked_socket_path = link.join("runtime.sock");

    let error = super::bind_secure_execution_runtime_socket(&linked_socket_path)
        .await
        .expect_err("untrusted parent symlink must not be followed");
    assert_eq!(error.kind(), std::io::ErrorKind::PermissionDenied);
    assert!(!target.join("runtime.sock").exists());

    remove_test_socket_path(&socket_path);
}

#[cfg(unix)]
#[tokio::test]
async fn execution_runtime_unix_socket_does_not_replace_active_listener() {
    let socket_path = test_socket_path();
    let first_listener = super::bind_secure_execution_runtime_socket(&socket_path)
        .await
        .expect("first socket should bind");

    let error = super::bind_secure_execution_runtime_socket(&socket_path)
        .await
        .expect_err("active socket must not be replaced");
    assert_eq!(error.kind(), std::io::ErrorKind::AddrInUse);
    assert!(fs::symlink_metadata(&socket_path)
        .expect("active socket should remain")
        .file_type()
        .is_socket());

    drop(first_listener);
    remove_test_socket_path(&socket_path);
}

#[cfg(unix)]
#[tokio::test]
async fn execution_runtime_unix_socket_rebinds_stale_current_user_socket() {
    let socket_path = test_socket_path();
    let parent = socket_path.parent().expect("socket should have a parent");
    create_socket_fixture_dir(parent);
    let stale_listener = StdUnixListener::bind(&socket_path).expect("stale socket should bind");
    drop(stale_listener);

    let listener = super::bind_secure_execution_runtime_socket(&socket_path)
        .await
        .expect("stale socket should be replaced");
    let rebound_metadata = fs::symlink_metadata(&socket_path).expect("rebound socket should exist");
    assert!(rebound_metadata.file_type().is_socket());
    assert_eq!(rebound_metadata.mode() & 0o777, 0o600);

    drop(listener);
    remove_test_socket_path(&socket_path);
}

#[tokio::test]
async fn execution_runtime_stream_endpoint_carries_non_stream_upstream_plan() {
    let upstream = Router::new().route(
        "/sync-json",
        any(|| async { axum::Json(serde_json::json!({"ok": true})) }),
    );
    let (upstream_url, upstream_handle) = start_server(upstream).await;
    let runtime = build_execution_runtime_router_with_request_concurrency_limit(None);
    let (runtime_url, runtime_handle) = start_server(runtime).await;
    let mut plan = stream_plan(format!("{upstream_url}/sync-json"));
    plan.stream = false;

    let response = reqwest::Client::new()
        .post(format!("{runtime_url}/v1/execute/stream"))
        .json(&plan)
        .send()
        .await
        .expect("execution request should succeed");

    assert_eq!(response.status(), StatusCode::OK);
    let body = response.text().await.expect("frame body should read");
    let frame_types = body
        .lines()
        .map(|line| {
            serde_json::from_str::<StreamFrame>(line)
                .expect("execution runtime frame should decode")
                .frame_type
        })
        .collect::<Vec<_>>();
    assert!(frame_types.contains(&StreamFrameType::Headers));
    assert!(frame_types.contains(&StreamFrameType::Data));
    assert!(frame_types.contains(&StreamFrameType::Eof));

    runtime_handle.abort();
    upstream_handle.abort();
}

#[tokio::test]
async fn execution_runtime_rejects_second_in_flight_stream_request_with_overload() {
    let upstream_hits = Arc::new(AtomicUsize::new(0));
    let upstream_hits_clone = Arc::clone(&upstream_hits);
    let upstream = Router::new().route(
        "/slow",
        any(move |_request: Request| {
            let upstream_hits = Arc::clone(&upstream_hits_clone);
            async move {
                upstream_hits.fetch_add(1, Ordering::SeqCst);
                let stream = async_stream::stream! {
                    yield Ok::<_, Infallible>(Bytes::from_static(b"chunk-1"));
                    futures_util::future::pending::<()>().await;
                };
                Response::builder()
                    .status(StatusCode::OK)
                    .body(Body::from_stream(stream))
                    .expect("response should build")
            }
        }),
    );
    let (upstream_url, upstream_handle) = start_server(upstream).await;
    let runtime = build_execution_runtime_router_with_request_concurrency_limit(Some(1));
    let (runtime_url, runtime_handle) = start_server(runtime).await;

    let client = reqwest::Client::new();
    let first_response = client
        .post(format!("{runtime_url}/v1/execute/stream"))
        .json(&stream_plan(format!("{upstream_url}/slow")))
        .send()
        .await
        .expect("first request should succeed");

    for _ in 0..50 {
        if upstream_hits.load(Ordering::SeqCst) == 1 {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    assert_eq!(upstream_hits.load(Ordering::SeqCst), 1);

    let second_response = client
        .post(format!("{runtime_url}/v1/execute/stream"))
        .json(&stream_plan(format!("{upstream_url}/slow")))
        .send()
        .await
        .expect("second request should complete");

    assert_eq!(second_response.status(), StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(
        second_response
            .json::<serde_json::Value>()
            .await
            .expect("json body should decode")["error"]["type"],
        "overloaded"
    );
    assert_eq!(upstream_hits.load(Ordering::SeqCst), 1);

    drop(first_response);
    runtime_handle.abort();
    upstream_handle.abort();
}

#[tokio::test]
async fn execution_runtime_rejects_second_in_flight_stream_request_with_distributed_overload() {
    let upstream_hits = Arc::new(AtomicUsize::new(0));
    let upstream_hits_clone = Arc::clone(&upstream_hits);
    let upstream = Router::new().route(
        "/slow",
        any(move |_request: Request| {
            let upstream_hits = Arc::clone(&upstream_hits_clone);
            async move {
                upstream_hits.fetch_add(1, Ordering::SeqCst);
                let stream = async_stream::stream! {
                    yield Ok::<_, Infallible>(Bytes::from_static(b"chunk-1"));
                    futures_util::future::pending::<()>().await;
                };
                Response::builder()
                    .status(StatusCode::OK)
                    .body(Body::from_stream(stream))
                    .expect("response should build")
            }
        }),
    );
    let (upstream_url, upstream_handle) = start_server(upstream).await;
    let distributed_gate = distributed_gate(DISTRIBUTED_REQUEST_GATE_NAME, 1);
    let runtime_a =
        build_execution_runtime_router_with_request_gates(None, Some(distributed_gate.clone()));
    let runtime_b = build_execution_runtime_router_with_request_gates(None, Some(distributed_gate));
    let (runtime_a_url, runtime_a_handle) = start_server(runtime_a).await;
    let (runtime_b_url, runtime_b_handle) = start_server(runtime_b).await;

    let client = reqwest::Client::new();
    let first_response = client
        .post(format!("{runtime_a_url}/v1/execute/stream"))
        .json(&stream_plan(format!("{upstream_url}/slow")))
        .send()
        .await
        .expect("first request should succeed");

    for _ in 0..50 {
        if upstream_hits.load(Ordering::SeqCst) == 1 {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    assert_eq!(upstream_hits.load(Ordering::SeqCst), 1);

    let second_response = client
        .post(format!("{runtime_b_url}/v1/execute/stream"))
        .json(&stream_plan(format!("{upstream_url}/slow")))
        .send()
        .await
        .expect("second request should complete");

    assert_eq!(second_response.status(), StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(
        second_response
            .json::<serde_json::Value>()
            .await
            .expect("json body should decode")["error"]["type"],
        "overloaded"
    );
    assert_eq!(upstream_hits.load(Ordering::SeqCst), 1);

    drop(first_response);
    runtime_a_handle.abort();
    runtime_b_handle.abort();
    upstream_handle.abort();
}

#[tokio::test]
async fn execution_runtime_exposes_request_concurrency_metrics() {
    let runtime = build_execution_runtime_router_with_request_gates(
        Some(4),
        Some(distributed_gate(DISTRIBUTED_REQUEST_GATE_NAME, 6)),
    );
    let (runtime_url, runtime_handle) = start_server(runtime).await;

    let response = reqwest::Client::new()
        .get(format!("{runtime_url}/metrics"))
        .send()
        .await
        .expect("request should succeed");

    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(
        response
            .headers()
            .get(http::header::CONTENT_TYPE)
            .and_then(|value| value.to_str().ok()),
        Some("text/plain; version=0.0.4; charset=utf-8")
    );
    let body = response.text().await.expect("body should read");
    assert!(body.contains("service_up{service=\"aether-gateway-execution-runtime\"} 1"));
    assert!(body.contains("concurrency_available_permits{gate=\"execution_runtime_requests\"} 4"));
    assert!(body.contains(
        "concurrency_available_permits{gate=\"execution_runtime_requests_distributed\"} 6"
    ));

    runtime_handle.abort();
}

#[tokio::test]
async fn execution_runtime_transport_errors_do_not_expose_internal_details() {
    let secret = "Bearer upstream-secret https://user:password@example.test?q=token";
    let response = ExecutionRuntimeAppError(ExecutionRuntimeServerError::Transport(
        ExecutionRuntimeTransportError::UpstreamRequest(secret.to_string()),
    ))
    .into_response();

    assert_eq!(response.status(), StatusCode::BAD_GATEWAY);
    let body = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .expect("error body should read");
    let body = String::from_utf8(body.to_vec()).expect("error body should be utf8");
    assert_eq!(body, r#"{"error":"Upstream request failed"}"#);
    assert!(!body.contains(secret));
    assert!(!body.contains("upstream-secret"));
}

#[tokio::test]
async fn execution_runtime_upstream_status_keeps_only_status_diagnostics() {
    let response = ExecutionRuntimeAppError(ExecutionRuntimeServerError::Transport(
        ExecutionRuntimeTransportError::UpstreamHttpStatus {
            status_code: 429,
            message: "authorization=Bearer upstream-secret".to_string(),
        },
    ))
    .into_response();

    assert_eq!(response.status(), StatusCode::TOO_MANY_REQUESTS);
    let body = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .expect("error body should read");
    let body = String::from_utf8(body.to_vec()).expect("error body should be utf8");
    assert_eq!(body, r#"{"error":"Upstream request returned HTTP 429"}"#);
    assert!(!body.contains("upstream-secret"));
}
