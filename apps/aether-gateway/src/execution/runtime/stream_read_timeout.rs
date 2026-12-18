use std::future::Future;
use std::time::Duration;

use aether_contracts::ExecutionPlan;
use axum::body::Bytes;
use futures_util::{Stream, StreamExt};

const STREAM_IDLE_TIMEOUT_MS_ENV: &str = "AETHER_GATEWAY_UPSTREAM_STREAM_IDLE_TIMEOUT_MS";
const DEFAULT_STREAM_IDLE_TIMEOUT_MS: u64 = 300_000;

pub(crate) fn resolve_stream_idle_timeout(plan: &ExecutionPlan) -> Option<Duration> {
    if !plan.stream {
        return None;
    }
    let configured = std::env::var(STREAM_IDLE_TIMEOUT_MS_ENV).ok();
    stream_idle_timeout_from_config(
        plan.timeouts.as_ref().and_then(|timeouts| timeouts.read_ms),
        configured.as_deref(),
    )
}

fn stream_idle_timeout_from_config(
    read_ms: Option<u64>,
    configured: Option<&str>,
) -> Option<Duration> {
    let timeout_ms = read_ms
        .or_else(|| configured.and_then(|value| value.trim().parse::<u64>().ok()))
        .unwrap_or(DEFAULT_STREAM_IDLE_TIMEOUT_MS);
    // Zero explicitly disables the idle limit for providers with long silent reasoning phases.
    (timeout_ms > 0).then(|| Duration::from_millis(timeout_ms))
}

pub(crate) fn stream_idle_timeout_message(timeout: Duration) -> String {
    format!(
        "provider stream idle read timeout after {} ms",
        timeout.as_millis()
    )
}

pub(crate) async fn await_stream_idle_read<T>(
    future: impl Future<Output = T>,
    timeout: Option<Duration>,
) -> Result<T, Duration> {
    match timeout {
        Some(timeout) => tokio::time::timeout(timeout, future)
            .await
            .map_err(|_| timeout),
        None => Ok(future.await),
    }
}

pub(crate) fn skip_empty_upstream_chunks<E: Send + 'static>(
    upstream: impl Stream<Item = Result<Bytes, E>> + Send + 'static,
) -> impl Stream<Item = Result<Bytes, E>> + Send {
    async_stream::stream! {
        tokio::pin!(upstream);
        while let Some(item) = upstream.next().await {
            match item {
                Ok(chunk) if chunk.is_empty() => {
                    // Empty frames are not progress; yield so an always-ready source cannot
                    // monopolize the executor or prevent its enclosing timeout from firing.
                    tokio::task::yield_now().await;
                }
                item => yield item,
            }
        }
    }
}

#[cfg(test)]
mod tests;
