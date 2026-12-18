use super::*;

#[test]
fn gateway_bind_scope_supports_local_only_deployments() {
    assert_eq!(
        crate::bootstrap::http::gateway_bind_addr(8084, true)
            .unwrap()
            .to_string(),
        "127.0.0.1:8084"
    );
    assert_eq!(
        crate::bootstrap::http::gateway_bind_addr(8084, false)
            .unwrap()
            .to_string(),
        "0.0.0.0:8084"
    );
    assert!(crate::bootstrap::http::gateway_bind_addr(0, true).is_err());
}

#[test]
fn resolves_healthcheck_url_from_app_port() {
    assert_eq!(
        resolve_healthcheck_url(8084).unwrap(),
        "http://127.0.0.1:8084/health"
    );
}

#[test]
fn rejects_zero_app_port() {
    let error = resolve_healthcheck_url(0).unwrap_err();
    assert_eq!(error.kind(), std::io::ErrorKind::InvalidInput);
}

#[test]
fn clamps_gateway_listen_backlog() {
    assert_eq!(
        crate::bootstrap::http::gateway_listen_backlog(MIN_GATEWAY_LISTEN_BACKLOG - 1),
        MIN_GATEWAY_LISTEN_BACKLOG
    );
    assert_eq!(
        crate::bootstrap::http::gateway_listen_backlog(DEFAULT_GATEWAY_LISTEN_BACKLOG),
        DEFAULT_GATEWAY_LISTEN_BACKLOG
    );
    assert_eq!(
        crate::bootstrap::http::gateway_listen_backlog(MAX_GATEWAY_LISTEN_BACKLOG + 1),
        MAX_GATEWAY_LISTEN_BACKLOG
    );
}

#[test]
fn clamps_gateway_listener_shards() {
    let auto_shards = crate::bootstrap::http::gateway_listener_shards(0);
    assert!((1..=MAX_GATEWAY_LISTENER_SHARDS).contains(&auto_shards));
    assert_eq!(crate::bootstrap::http::gateway_listener_shards(1), 1);
    assert_eq!(
        crate::bootstrap::http::gateway_listener_shards(DEFAULT_GATEWAY_LISTENER_SHARDS),
        auto_shards
    );
    assert_eq!(
        crate::bootstrap::http::gateway_listener_shards(MAX_GATEWAY_LISTENER_SHARDS + 1),
        MAX_GATEWAY_LISTENER_SHARDS
    );
}

#[test]
fn clamps_gateway_http2_max_concurrent_streams() {
    assert_eq!(
        crate::bootstrap::http::gateway_http2_max_concurrent_streams(
            MIN_GATEWAY_HTTP2_MAX_CONCURRENT_STREAMS - 1
        ),
        MIN_GATEWAY_HTTP2_MAX_CONCURRENT_STREAMS
    );
    assert_eq!(
        crate::bootstrap::http::gateway_http2_max_concurrent_streams(
            DEFAULT_GATEWAY_HTTP2_MAX_CONCURRENT_STREAMS
        ),
        DEFAULT_GATEWAY_HTTP2_MAX_CONCURRENT_STREAMS
    );
    assert_eq!(
        crate::bootstrap::http::gateway_http2_max_concurrent_streams(
            MAX_GATEWAY_HTTP2_MAX_CONCURRENT_STREAMS + 1
        ),
        MAX_GATEWAY_HTTP2_MAX_CONCURRENT_STREAMS
    );
}

#[test]
fn clamps_http_header_security_settings_without_touching_stream_concurrency() {
    assert_eq!(
        crate::bootstrap::http::gateway_http_header_read_timeout_ms(0),
        crate::bootstrap::http::MIN_GATEWAY_HTTP_HEADER_READ_TIMEOUT_MS
    );
    assert_eq!(
        crate::bootstrap::http::gateway_http_header_read_timeout_ms(u64::MAX),
        crate::bootstrap::http::MAX_GATEWAY_HTTP_HEADER_READ_TIMEOUT_MS
    );
    assert_eq!(
        crate::bootstrap::http::gateway_http_header_max_bytes(1),
        crate::bootstrap::http::MIN_GATEWAY_HTTP_HEADER_MAX_BYTES
    );
    assert_eq!(
        crate::bootstrap::http::gateway_http_header_max_bytes(usize::MAX),
        crate::bootstrap::http::MAX_GATEWAY_HTTP_HEADER_MAX_BYTES
    );
    assert_eq!(
        crate::bootstrap::http::gateway_http_max_headers(0),
        crate::bootstrap::http::MIN_GATEWAY_HTTP_MAX_HEADERS
    );
    assert_eq!(
        crate::bootstrap::http::gateway_http_max_headers(usize::MAX),
        crate::bootstrap::http::MAX_GATEWAY_HTTP_MAX_HEADERS
    );
    assert_eq!(
        crate::bootstrap::http::gateway_http2_max_concurrent_streams(
            crate::bootstrap::http::DEFAULT_GATEWAY_HTTP2_MAX_CONCURRENT_STREAMS
        ),
        16_384
    );
}

#[tokio::test]
async fn first_request_gate_closes_a_connection_that_never_reaches_service() {
    let gate = crate::bootstrap::http::GatewayFirstRequestGate::new();
    let result = tokio::time::timeout(
        std::time::Duration::from_secs(1),
        crate::bootstrap::http::drive_gateway_connection(
            std::future::pending::<Result<(), ()>>(),
            gate,
            std::time::Duration::from_millis(5),
        ),
    )
    .await
    .expect("first-request deadline should fire promptly");
    assert!(result.is_ok());
}

#[tokio::test]
async fn first_request_gate_does_not_deadline_a_streaming_connection() {
    let gate = crate::bootstrap::http::GatewayFirstRequestGate::new();
    gate.mark_seen();
    // Model a body that remains active after request headers arrive.
    let connection = async {
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        Ok::<(), ()>(())
    };
    let result = tokio::time::timeout(std::time::Duration::from_secs(1), async move {
        crate::bootstrap::http::drive_gateway_connection(
            connection,
            gate,
            std::time::Duration::from_millis(5),
        )
        .await
    })
    .await
    .expect("streaming connection should finish");
    assert!(result.is_ok());
}

#[tokio::test]
async fn first_request_deadline_covers_partial_http1_and_h2_preface() {
    let prefixes: &[&[u8]] = &[
        b"G",
        b"GET / HTTP/1.1\r\nHost: localhost\r\n",
        b"PRI * HTTP/2.0\r\n\r\nSM\r\n",
    ];
    for prefix in prefixes {
        let (mut client, server) = tokio::io::duplex(16 * 1024);
        client
            .write_all(prefix)
            .await
            .expect("fixture prefix should be writable");
        let gate = crate::bootstrap::http::GatewayFirstRequestGate::new();
        let service = tower::service_fn(|_request: HyperRequest<HyperIncoming>| async {
            Ok::<_, Infallible>(HyperResponse::new(Full::new(Bytes::from_static(b"ok"))))
        });
        let mut builder = HyperServerBuilder::new(TokioExecutor::new());
        builder
            .http1()
            .timer(TokioTimer::new())
            // Keep hyper's own header timeout far from the 5ms first-request
            // deadline: when a slow runner lets both expire before the next
            // poll, `select!` may pick the connection branch and surface
            // hyper's header-timeout error instead of the clean deadline close.
            .header_read_timeout(std::time::Duration::from_secs(30))
            .max_buf_size(crate::bootstrap::http::MIN_GATEWAY_HTTP_HEADER_MAX_BYTES)
            .max_headers(crate::bootstrap::http::MIN_GATEWAY_HTTP_MAX_HEADERS);
        builder
            .http2()
            .timer(TokioTimer::new())
            .max_concurrent_streams(
                crate::bootstrap::http::DEFAULT_GATEWAY_HTTP2_MAX_CONCURRENT_STREAMS,
            )
            .max_header_list_size(crate::bootstrap::http::MIN_GATEWAY_HTTP_HEADER_MAX_BYTES as u32);

        let result = tokio::time::timeout(
            std::time::Duration::from_secs(1),
            crate::bootstrap::http::drive_gateway_connection(
                builder.serve_connection_with_upgrades(
                    TokioIo::new(server),
                    hyper_util::service::TowerToHyperService::new(
                        crate::bootstrap::http::GatewayFirstRequestService {
                            inner: service,
                            gate: gate.clone(),
                        },
                    ),
                ),
                gate,
                std::time::Duration::from_millis(5),
            ),
        )
        .await
        .expect("partial protocol input should hit the first-request deadline");
        assert!(
            result.is_ok(),
            "deadline should close without a parser error"
        );

        let mut byte = [0u8; 1];
        let read = tokio::time::timeout(std::time::Duration::from_secs(1), client.read(&mut byte))
            .await
            .expect("timed-out connection should close its peer");
        assert!(matches!(read, Ok(0) | Err(_)));
    }
}

#[tokio::test]
async fn first_request_deadline_does_not_cut_off_a_delayed_http1_body() {
    let (mut client, server) = tokio::io::duplex(16 * 1024);
    let gate = crate::bootstrap::http::GatewayFirstRequestGate::new();
    let (headers_seen_tx, mut headers_seen_rx) = tokio::sync::mpsc::unbounded_channel();
    let service = tower::service_fn(move |request: HyperRequest<HyperIncoming>| {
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
    let mut builder = HyperServerBuilder::new(TokioExecutor::new());
    builder
        .http1()
        .timer(TokioTimer::new())
        .header_read_timeout(std::time::Duration::from_millis(20))
        .max_buf_size(crate::bootstrap::http::MIN_GATEWAY_HTTP_HEADER_MAX_BYTES)
        .max_headers(crate::bootstrap::http::MIN_GATEWAY_HTTP_MAX_HEADERS);
    builder
        .http2()
        .timer(TokioTimer::new())
        .max_concurrent_streams(
            crate::bootstrap::http::DEFAULT_GATEWAY_HTTP2_MAX_CONCURRENT_STREAMS,
        )
        .max_header_list_size(crate::bootstrap::http::MIN_GATEWAY_HTTP_HEADER_MAX_BYTES as u32);

    let server_task = tokio::spawn(async move {
        crate::bootstrap::http::drive_gateway_connection(
            builder.serve_connection_with_upgrades(
                TokioIo::new(server),
                hyper_util::service::TowerToHyperService::new(
                    crate::bootstrap::http::GatewayFirstRequestService {
                        inner: service,
                        gate: gate.clone(),
                    },
                ),
            ),
            gate,
            std::time::Duration::from_millis(20),
        )
        .await
    });
    client
        .write_all(
            b"POST / HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\nContent-Length: 5\r\n\r\n",
        )
        .await
        .expect("request headers should be writable");
    tokio::time::timeout(std::time::Duration::from_secs(1), headers_seen_rx.recv())
        .await
        .expect("request headers should reach the service")
        .expect("service notification should remain available");
    tokio::time::sleep(std::time::Duration::from_millis(40)).await;
    client
        .write_all(b"hello")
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
        .windows(b"hello".len())
        .any(|window| window == b"hello"));
}
