use super::*;
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};

#[test]
fn idle_timeout_configuration_preserves_provider_override_and_explicit_disable() {
    assert_eq!(
        stream_idle_timeout_from_config(None, None),
        Some(Duration::from_secs(300))
    );
    assert_eq!(
        stream_idle_timeout_from_config(None, Some(" invalid ")),
        Some(Duration::from_secs(300))
    );
    assert_eq!(
        stream_idle_timeout_from_config(None, Some(" 600000 ")),
        Some(Duration::from_secs(600))
    );
    assert_eq!(
        stream_idle_timeout_from_config(Some(120_000), Some("600000")),
        Some(Duration::from_secs(120))
    );
    assert_eq!(
        stream_idle_timeout_from_config(Some(0), Some("600000")),
        None
    );
    assert_eq!(stream_idle_timeout_from_config(None, Some("0")), None);
}

#[tokio::test]
async fn idle_timeout_cancels_the_pending_upstream_read() {
    struct DropMarker(Arc<AtomicBool>);
    impl Drop for DropMarker {
        fn drop(&mut self) {
            self.0.store(true, Ordering::SeqCst);
        }
    }
    let dropped = Arc::new(AtomicBool::new(false));
    let marker = DropMarker(Arc::clone(&dropped));
    let outcome = await_stream_idle_read(
        async move {
            let _marker = marker;
            std::future::pending::<()>().await;
        },
        Some(Duration::from_millis(5)),
    )
    .await;
    assert_eq!(outcome, Err(Duration::from_millis(5)));
    assert!(dropped.load(Ordering::SeqCst));
}

#[tokio::test]
async fn idle_timeout_allows_progressing_stream_to_outlive_one_timeout() {
    for _ in 0..3 {
        assert_eq!(
            await_stream_idle_read(
                async {
                    tokio::time::sleep(Duration::from_millis(10)).await;
                    1
                },
                Some(Duration::from_millis(25))
            )
            .await,
            Ok(1)
        );
    }
    assert_eq!(
        await_stream_idle_read(
            async {
                tokio::time::sleep(Duration::from_millis(30)).await;
                2
            },
            None
        )
        .await,
        Ok(2)
    );
}

#[tokio::test]
async fn empty_upstream_chunks_do_not_reset_idle_timeout() {
    let upstream = futures_util::stream::repeat(Ok::<_, ()>(Bytes::new()));
    let filtered = skip_empty_upstream_chunks(upstream);
    tokio::pin!(filtered);
    let outcome = tokio::time::timeout(
        Duration::from_secs(1),
        await_stream_idle_read(filtered.next(), Some(Duration::from_millis(5))),
    )
    .await
    .expect("empty ready chunks must yield to the idle timer");
    assert_eq!(outcome, Err(Duration::from_millis(5)));
}

#[tokio::test]
async fn downstream_keepalive_ticks_do_not_reset_pending_upstream_idle_timeout() {
    let read = await_stream_idle_read(
        std::future::pending::<()>(),
        Some(Duration::from_millis(30)),
    );
    tokio::pin!(read);
    let mut keepalive = tokio::time::interval(Duration::from_millis(2));
    let mut ticks = 0;
    loop {
        tokio::select! {
            result = &mut read => {
                assert_eq!(result, Err(Duration::from_millis(30)));
                assert!(ticks > 0);
                break;
            }
            _ = keepalive.tick() => { ticks += 1; }
        }
    }
}
