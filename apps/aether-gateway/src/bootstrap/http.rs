use aether_gateway_frontdoor::HttpConnectionBudget;
use axum::body::Body;
use axum::extract::Request;
use hyper::body::Incoming;
use hyper_util::rt::{TokioExecutor, TokioIo, TokioTimer};
use hyper_util::server::conn::auto::Builder as HyperServerBuilder;
use hyper_util::service::TowerToHyperService;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use tokio_util::sync::CancellationToken;
use tower::{Service as _, ServiceExt as _};

/// Coordinates the connection-level deadline that covers protocol detection and
/// the first request header block. Hyper's HTTP/1 timer starts only after the
/// auto protocol detector has finished, while HTTP/2 has no equivalent header
/// timer. Keeping this gate outside the parser closes that initial gap without
/// imposing a deadline on request or response bodies.
#[derive(Clone)]
pub(super) struct GatewayFirstRequestGate {
    seen: Arc<AtomicBool>,
    notify: Arc<tokio::sync::Notify>,
}

impl GatewayFirstRequestGate {
    pub(super) fn new() -> Self {
        Self {
            seen: Arc::new(AtomicBool::new(false)),
            notify: Arc::new(tokio::sync::Notify::new()),
        }
    }

    pub(super) fn mark_seen(&self) {
        if !self.seen.swap(true, Ordering::Release) {
            self.notify.notify_one();
        }
    }

    fn is_seen(&self) -> bool {
        self.seen.load(Ordering::Acquire)
    }
}

#[derive(Clone)]
pub(super) struct GatewayFirstRequestService<S> {
    pub(super) inner: S,
    pub(super) gate: GatewayFirstRequestGate,
}

impl<S, Request> tower::Service<Request> for GatewayFirstRequestService<S>
where
    S: tower::Service<Request>,
{
    type Response = S::Response;
    type Error = S::Error;
    type Future = S::Future;

    fn poll_ready(
        &mut self,
        cx: &mut std::task::Context<'_>,
    ) -> std::task::Poll<Result<(), Self::Error>> {
        self.inner.poll_ready(cx)
    }

    fn call(&mut self, request: Request) -> Self::Future {
        self.gate.mark_seen();
        self.inner.call(request)
    }
}

/// Drive one Hyper connection while enforcing the deadline for its first
/// request. This is kept generic so the timeout behavior can be regression
/// tested independently from the listener and application state.
pub(super) async fn drive_gateway_connection<F, E>(
    connection: F,
    first_request_gate: GatewayFirstRequestGate,
    first_request_timeout: std::time::Duration,
) -> Result<(), E>
where
    F: std::future::Future<Output = Result<(), E>>,
{
    if first_request_gate.is_seen() {
        return connection.await;
    }

    let mut connection = Box::pin(connection);
    let first_request_timeout = tokio::time::sleep(first_request_timeout);
    tokio::pin!(first_request_timeout);
    let first_request_notified = first_request_gate.notify.notified();
    tokio::pin!(first_request_notified);

    tokio::select! {
        result = &mut connection => result,
        _ = &mut first_request_timeout => {
            if first_request_gate.is_seen() {
                (&mut connection).await
            } else {
                tracing::debug!(
                    "gateway connection closed before the first request header completed"
                );
                Ok(())
            }
        }
        _ = &mut first_request_notified => (&mut connection).await,
    }
}

pub(super) const DEFAULT_GATEWAY_LISTEN_BACKLOG: i32 = 65_535;
pub(super) const MIN_GATEWAY_LISTEN_BACKLOG: i32 = 128;
pub(super) const MAX_GATEWAY_LISTEN_BACKLOG: i32 = 65_535;
pub(super) const DEFAULT_GATEWAY_LISTENER_SHARDS: usize = 0;
pub(super) const MAX_GATEWAY_LISTENER_SHARDS: usize = 64;
pub(super) const DEFAULT_GATEWAY_HTTP2_MAX_CONCURRENT_STREAMS: u32 = 16_384;
pub(super) const MIN_GATEWAY_HTTP2_MAX_CONCURRENT_STREAMS: u32 = 200;
pub(super) const MAX_GATEWAY_HTTP2_MAX_CONCURRENT_STREAMS: u32 = 1_000_000;
// These limits protect the connection parser from slow-header and header-bomb
// attacks. They apply to request metadata only and do not cap body size or
// HTTP/2 stream concurrency.
pub(super) const DEFAULT_GATEWAY_HTTP_HEADER_READ_TIMEOUT_MS: u64 = 30_000;
pub(super) const MIN_GATEWAY_HTTP_HEADER_READ_TIMEOUT_MS: u64 = 1_000;
pub(super) const MAX_GATEWAY_HTTP_HEADER_READ_TIMEOUT_MS: u64 = 300_000;
pub(super) const DEFAULT_GATEWAY_HTTP_HEADER_MAX_BYTES: usize = 64 * 1024;
pub(super) const MIN_GATEWAY_HTTP_HEADER_MAX_BYTES: usize = 8 * 1024;
pub(super) const MAX_GATEWAY_HTTP_HEADER_MAX_BYTES: usize = 16 * 1024 * 1024;
pub(super) const DEFAULT_GATEWAY_HTTP_MAX_HEADERS: usize = 256;
pub(super) const MIN_GATEWAY_HTTP_MAX_HEADERS: usize = 16;
pub(super) const MAX_GATEWAY_HTTP_MAX_HEADERS: usize = 4_096;

pub(super) fn validate_app_port(app_port: u16) -> Result<u16, std::io::Error> {
    if app_port == 0 {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "APP_PORT must be between 1 and 65535",
        ));
    }
    Ok(app_port)
}

pub(super) fn gateway_bind_addr(
    app_port: u16,
    loopback_only: bool,
) -> Result<std::net::SocketAddr, std::io::Error> {
    let addr = if loopback_only {
        std::net::Ipv4Addr::LOCALHOST
    } else {
        std::net::Ipv4Addr::UNSPECIFIED
    };
    Ok(std::net::SocketAddr::from((
        addr,
        validate_app_port(app_port)?,
    )))
}

pub(super) fn gateway_listen_backlog(backlog: i32) -> i32 {
    backlog.clamp(MIN_GATEWAY_LISTEN_BACKLOG, MAX_GATEWAY_LISTEN_BACKLOG)
}

fn gateway_auto_listener_shards() -> usize {
    #[cfg(unix)]
    {
        std::thread::available_parallelism()
            .map(|parallelism| parallelism.get().saturating_mul(2))
            .unwrap_or(16)
            .clamp(8, 16)
            .min(MAX_GATEWAY_LISTENER_SHARDS)
    }

    #[cfg(not(unix))]
    {
        1
    }
}

pub(super) fn gateway_listener_shards(shards: usize) -> usize {
    if shards == 0 {
        return gateway_auto_listener_shards();
    }
    shards.clamp(1, MAX_GATEWAY_LISTENER_SHARDS)
}

pub(super) fn gateway_http2_max_concurrent_streams(streams: u32) -> u32 {
    streams.clamp(
        MIN_GATEWAY_HTTP2_MAX_CONCURRENT_STREAMS,
        MAX_GATEWAY_HTTP2_MAX_CONCURRENT_STREAMS,
    )
}

pub(super) fn gateway_http_header_read_timeout_ms(timeout_ms: u64) -> u64 {
    timeout_ms.clamp(
        MIN_GATEWAY_HTTP_HEADER_READ_TIMEOUT_MS,
        MAX_GATEWAY_HTTP_HEADER_READ_TIMEOUT_MS,
    )
}

pub(super) fn gateway_http_header_max_bytes(bytes: usize) -> usize {
    bytes.clamp(
        MIN_GATEWAY_HTTP_HEADER_MAX_BYTES,
        MAX_GATEWAY_HTTP_HEADER_MAX_BYTES,
    )
}

pub(super) fn gateway_http_max_headers(headers: usize) -> usize {
    headers.clamp(MIN_GATEWAY_HTTP_MAX_HEADERS, MAX_GATEWAY_HTTP_MAX_HEADERS)
}

fn gateway_listener(
    bind_addr: std::net::SocketAddr,
    backlog: i32,
    reuse_port: bool,
) -> Result<tokio::net::TcpListener, std::io::Error> {
    let domain = match bind_addr {
        std::net::SocketAddr::V4(_) => socket2::Domain::IPV4,
        std::net::SocketAddr::V6(_) => socket2::Domain::IPV6,
    };
    let socket = socket2::Socket::new(domain, socket2::Type::STREAM, Some(socket2::Protocol::TCP))?;
    socket.set_reuse_address(true)?;
    if reuse_port {
        set_gateway_listener_reuse_port(&socket)?;
    }
    socket.set_nonblocking(true)?;
    socket.set_tcp_nodelay(true)?;
    socket.bind(&bind_addr.into())?;
    socket.listen(gateway_listen_backlog(backlog))?;
    tokio::net::TcpListener::from_std(socket.into())
}

#[cfg(unix)]
fn set_gateway_listener_reuse_port(socket: &socket2::Socket) -> Result<(), std::io::Error> {
    socket.set_reuse_port(true)
}

#[cfg(not(unix))]
fn set_gateway_listener_reuse_port(_socket: &socket2::Socket) -> Result<(), std::io::Error> {
    Err(std::io::Error::new(
        std::io::ErrorKind::Unsupported,
        "AETHER_GATEWAY_LISTENER_SHARDS > 1 requires SO_REUSEPORT support",
    ))
}

pub(super) fn gateway_listeners(
    bind_addr: std::net::SocketAddr,
    backlog: i32,
    shards: usize,
) -> Result<Vec<tokio::net::TcpListener>, std::io::Error> {
    let shards = gateway_listener_shards(shards);
    let mut listeners = Vec::with_capacity(shards);
    for _ in 0..shards {
        listeners.push(gateway_listener(bind_addr, backlog, shards > 1)?);
    }
    Ok(listeners)
}

#[derive(Clone, Copy)]
pub(super) struct GatewayHttpLimits {
    pub(super) http2_max_concurrent_streams: u32,
    pub(super) http_header_read_timeout_ms: u64,
    pub(super) http_header_max_bytes: usize,
    pub(super) http_max_headers: usize,
}

pub(super) async fn serve_gateway_router(
    listeners: Vec<tokio::net::TcpListener>,
    router: axum::Router,
    connection_budget: Arc<HttpConnectionBudget>,
    limits: GatewayHttpLimits,
    shutdown: CancellationToken,
) -> Result<(), Box<dyn std::error::Error>> {
    let limits = GatewayHttpLimits {
        http2_max_concurrent_streams: gateway_http2_max_concurrent_streams(
            limits.http2_max_concurrent_streams,
        ),
        http_header_read_timeout_ms: gateway_http_header_read_timeout_ms(
            limits.http_header_read_timeout_ms,
        ),
        http_header_max_bytes: gateway_http_header_max_bytes(limits.http_header_max_bytes),
        http_max_headers: gateway_http_max_headers(limits.http_max_headers),
    };
    let mut servers = tokio::task::JoinSet::new();
    for listener in listeners {
        let router = router.clone();
        let connection_budget = Arc::clone(&connection_budget);
        let shutdown = shutdown.clone();
        servers.spawn(async move {
            serve_gateway_listener(listener, router, connection_budget, limits, shutdown).await
        });
    }
    let mut failure = None;
    while let Some(result) = servers.join_next().await {
        let result = result.unwrap_or_else(|err| {
            Err(std::io::Error::other(format!(
                "gateway listener task failed: {err}"
            )))
        });
        if let Err(error) = result {
            failure.get_or_insert(error);
            shutdown.cancel();
            connection_budget.force_close();
        }
    }
    if let Some(error) = failure {
        return Err(error.into());
    }
    // Hyper hands upgrades to application tasks; their IO still owns this budget.
    while connection_budget.snapshot().in_flight != 0 {
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    Ok(())
}

async fn serve_gateway_listener(
    listener: tokio::net::TcpListener,
    router: axum::Router,
    connection_budget: Arc<HttpConnectionBudget>,
    limits: GatewayHttpLimits,
    shutdown: CancellationToken,
) -> Result<(), std::io::Error> {
    let GatewayHttpLimits {
        http2_max_concurrent_streams,
        http_header_read_timeout_ms,
        http_header_max_bytes,
        http_max_headers,
    } = limits;
    let mut make_service = router.into_make_service_with_connect_info::<std::net::SocketAddr>();
    let mut connections = tokio::task::JoinSet::new();
    loop {
        let (io, remote_addr) = tokio::select! {
            biased;
            _ = shutdown.cancelled() => break,
            _ = connections.join_next(), if !connections.is_empty() => continue,
            accepted = connection_budget.accept(&listener) => accepted,
        };
        let Ok(io) = connection_budget.try_admit(io) else {
            tokio::task::yield_now().await;
            continue;
        };
        let tower_service = make_service
            .call(remote_addr)
            .await
            .unwrap_or_else(|err| match err {})
            .map_request(|req: Request<Incoming>| req.map(Body::new));
        let first_request_gate = GatewayFirstRequestGate::new();
        let hyper_service = TowerToHyperService::new(GatewayFirstRequestService {
            inner: tower_service,
            gate: first_request_gate.clone(),
        });
        let io = TokioIo::new(io);

        let shutdown = shutdown.clone();
        let connection_budget = Arc::clone(&connection_budget);
        connections.spawn(async move {
            let mut builder = HyperServerBuilder::new(TokioExecutor::new());
            // Hyper's HTTP/1 header timer is opt-in when using the custom
            // connection builder. Configure both protocol parsers explicitly:
            // HTTP/1 gets a slow-header deadline and bounded parser buffer;
            // HTTP/2 gets a decompressed header-list limit. The timer is
            // connection metadata protection and does not affect request body
            // streaming or the configured stream concurrency.
            builder
                .http1()
                .timer(TokioTimer::new())
                .header_read_timeout(std::time::Duration::from_millis(
                    http_header_read_timeout_ms,
                ))
                .max_buf_size(http_header_max_bytes)
                .max_headers(http_max_headers);
            builder.http2().enable_connect_protocol();
            builder
                .http2()
                .timer(TokioTimer::new())
                .max_concurrent_streams(http2_max_concurrent_streams)
                .max_header_list_size(u32::try_from(http_header_max_bytes).unwrap_or(u32::MAX));

            // The auto builder reads the HTTP/2 preface before Hyper's H1
            // header timer starts, and H2 has no header-read timer of its own.
            // Race the whole connection until the first valid request reaches
            // the service so a peer cannot hold a socket open while dribbling
            // protocol bytes or an initial header block. Once the gate opens,
            // request and response bodies remain fully streaming.
            let connection = builder.serve_connection_with_upgrades(io, hyper_service);
            tokio::pin!(connection);
            let draining_connection = async {
                tokio::select! {
                    result = &mut connection => result,
                    _ = shutdown.cancelled() => {
                        connection.as_mut().graceful_shutdown();
                        connection.await
                    }
                }
            };
            let connection_result = tokio::select! {
                biased;
                _ = connection_budget.wait_for_forced_close() => Ok(()),
                result = drive_gateway_connection(
                    draining_connection,
                    first_request_gate,
                    std::time::Duration::from_millis(http_header_read_timeout_ms),
                ) => result,
            };
            if let Err(err) = connection_result {
                tracing::trace!(error = ?err, "gateway connection closed with error");
            }
        });
    }
    drop(listener);
    while connections.join_next().await.is_some() {}
    Ok(())
}

pub(super) fn resolve_local_http_base_url(app_port: u16) -> Result<String, std::io::Error> {
    Ok(format!("http://127.0.0.1:{}", validate_app_port(app_port)?))
}

pub(super) fn resolve_healthcheck_url(app_port: u16) -> Result<String, std::io::Error> {
    Ok(format!("{}/health", resolve_local_http_base_url(app_port)?))
}

pub(super) async fn run_healthcheck(
    app_port: u16,
    healthcheck_timeout_ms: u64,
) -> Result<(), Box<dyn std::error::Error>> {
    let url = resolve_healthcheck_url(app_port)?;
    reqwest::Client::builder()
        .no_proxy()
        .timeout(std::time::Duration::from_millis(
            healthcheck_timeout_ms.max(1),
        ))
        .build()?
        .get(url)
        .send()
        .await?
        .error_for_status()?;
    Ok(())
}
