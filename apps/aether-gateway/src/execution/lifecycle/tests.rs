use std::io;
use std::time::Duration;

use futures_util::stream;
use http::HeaderMap;
use http_body_util::StreamBody;
use tokio::sync::{mpsc, oneshot};

use super::*;

#[tokio::test]
async fn disconnected_request_finishes_and_keeps_admission_and_diagnostics() {
    let gate = aether_runtime_base::ConcurrencyGate::new("disconnect_request", 1);
    let permit = gate.try_acquire().unwrap();
    let (started_tx, started_rx) = oneshot::channel();
    let (release_tx, release_rx) = oneshot::channel();
    let (finished_tx, finished_rx) = oneshot::channel();
    let request = tokio::spawn(run_request(async move {
        let _permit = permit;
        configure_client_disconnect(RoutingExecutionPolicy::default());
        started_tx.send(()).unwrap();
        release_rx.await.unwrap();
        assert!(crate::observability::request_diagnostics::current_request_diagnostics().is_some());
        finished_tx.send(()).unwrap();
        Ok(Response::new(Body::empty()))
    }));
    started_rx.await.unwrap();
    request.abort();
    assert!(request.await.unwrap_err().is_cancelled());
    assert_eq!(gate.snapshot().in_flight, 1);
    release_tx.send(()).unwrap();
    tokio::time::timeout(Duration::from_secs(1), finished_rx)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(gate.snapshot().in_flight, 0);
}

#[tokio::test]
async fn enabled_cancellation_and_unresolved_requests_drop_immediately() {
    for resolve_policy in [false, true] {
        let (started_tx, started_rx) = oneshot::channel();
        let (release_tx, release_rx) = oneshot::channel::<()>();
        let request = tokio::spawn(run_request(async move {
            if resolve_policy {
                configure_client_disconnect(RoutingExecutionPolicy {
                    cancel_on_client_disconnect: true,
                    ..Default::default()
                });
            }
            started_tx.send(()).unwrap();
            release_rx.await.unwrap();
            Ok(Response::new(Body::empty()))
        }));
        started_rx.await.unwrap();
        request.abort();
        assert!(request.await.unwrap_err().is_cancelled());
        assert!(release_tx.send(()).is_err());
    }
}

#[tokio::test]
async fn disconnected_body_drains_without_buffering_and_holds_admission() {
    for consume_first_chunk in [false, true] {
        let gate = aether_runtime_base::ConcurrencyGate::new("disconnect_body", 1);
        let permit = gate.try_acquire().unwrap();
        let (sender, receiver) = mpsc::channel(1);
        let (finished_tx, finished_rx) = oneshot::channel();
        let response = run_request(async move {
                configure_client_disconnect(RoutingExecutionPolicy::default());
                let body = Body::from_stream(stream::unfold(
                    (receiver, finished_tx, permit),
                    |(mut receiver, finished_tx, permit)| async move {
                        match receiver.recv().await {
                            Some(bytes) => {
                                Some((Ok::<_, io::Error>(bytes), (receiver, finished_tx, permit)))
                            }
                            None => {
                                assert!(crate::observability::request_diagnostics::current_request_diagnostics()
                                    .is_some());
                                finished_tx.send(()).unwrap();
                                None
                            }
                        }
                    },
                ));
                Ok(Response::new(body))
            })
            .await
            .unwrap();
        let mut body = response.into_body();
        if consume_first_chunk {
            sender.send(Bytes::from_static(b"first")).await.unwrap();
            assert_eq!(
                body.frame().await.unwrap().unwrap().into_data().unwrap(),
                "first"
            );
        }
        drop(body);
        assert_eq!(gate.snapshot().in_flight, 1);
        tokio::time::timeout(Duration::from_secs(1), async {
            for _ in 0..100 {
                sender.send(Bytes::from_static(b"remaining")).await.unwrap();
            }
            drop(sender);
            finished_rx.await.unwrap();
        })
        .await
        .unwrap();
        assert_eq!(gate.snapshot().in_flight, 0);
    }
}

#[tokio::test]
async fn enabled_cancellation_drops_stream_receiver() {
    let (sender, receiver) = mpsc::channel::<Result<Bytes, io::Error>>(1);
    let response = run_request(async move {
        configure_client_disconnect(RoutingExecutionPolicy {
            cancel_on_client_disconnect: true,
            ..Default::default()
        });
        Ok(Response::new(Body::from_stream(stream::unfold(
            receiver,
            |mut receiver| async { receiver.recv().await.map(|item| (item, receiver)) },
        ))))
    })
    .await
    .unwrap();
    drop(response);
    assert!(sender.is_closed());
}

#[tokio::test]
async fn usage_shutdown_waits_for_a_disconnected_request_before_headers() {
    let usage = Arc::new(UsageRuntime::disabled());
    let activity = Arc::new(crate::observability::request_activity::RequestActivity::default());
    let activity_permit = activity.begin().into_admission_permit();
    let (started_tx, started_rx) = oneshot::channel();
    let (release_tx, release_rx) = oneshot::channel::<()>();
    let request = tokio::spawn(run_request_with_usage(usage.clone(), async move {
        configure_client_disconnect(RoutingExecutionPolicy::default());
        track_request_activity(activity_permit);
        started_tx.send(()).unwrap();
        release_rx.await.unwrap();
        Ok(Response::new(Body::empty()))
    }));
    started_rx.await.unwrap();
    request.abort();
    assert!(request.await.unwrap_err().is_cancelled());
    assert!(usage.shutdown(Duration::from_millis(30)).await.is_err());
    assert_eq!(usage.metrics_snapshot().producers_in_flight, 1);
    assert_eq!(activity.active(), 1);
    release_tx.send(()).unwrap();
    usage.shutdown(Duration::from_secs(1)).await.unwrap();
    assert_eq!(usage.metrics_snapshot().producers_in_flight, 0);
    assert_eq!(activity.active(), 0);
}

#[tokio::test]
async fn request_activity_releases_when_the_handler_fails_before_headers() {
    let activity = Arc::new(crate::observability::request_activity::RequestActivity::default());
    let permit = activity.begin().into_admission_permit();
    let result = run_request(async move {
        track_request_activity(permit);
        Err(GatewayError::Internal("test failure".into()))
    })
    .await;
    assert!(result.is_err());
    assert_eq!(activity.active(), 0);
}

#[tokio::test]
async fn usage_shutdown_waits_for_disconnected_body_drain() {
    let usage = Arc::new(UsageRuntime::disabled());
    let activity = Arc::new(crate::observability::request_activity::RequestActivity::default());
    let activity_permit = activity.begin().into_admission_permit();
    let (sender, receiver) = mpsc::channel::<Result<Bytes, io::Error>>(1);
    let response = run_request_with_usage(usage.clone(), async move {
        configure_client_disconnect(RoutingExecutionPolicy::default());
        track_request_activity(activity_permit);
        let response = Response::new(Body::from_stream(stream::unfold(
            receiver,
            |mut receiver| async { receiver.recv().await.map(|item| (item, receiver)) },
        )));
        Ok(response)
    })
    .await
    .unwrap();
    drop(response);
    assert_eq!(
        activity.active(),
        1,
        "background drain still owns the request"
    );
    assert!(usage.shutdown(Duration::from_millis(30)).await.is_err());
    sender.send(Ok(Bytes::from_static(b"last"))).await.unwrap();
    drop(sender);
    usage.shutdown(Duration::from_secs(1)).await.unwrap();
    assert_eq!(usage.metrics_snapshot().producers_in_flight, 0);
    assert_eq!(activity.active(), 0);
}

#[tokio::test]
async fn tracked_bodies_release_shutdown_on_cancellation_or_eof() {
    for cancel_on_client_disconnect in [false, true] {
        let usage = Arc::new(UsageRuntime::disabled());
        let activity = Arc::new(crate::observability::request_activity::RequestActivity::default());
        let activity_permit = activity.begin().into_admission_permit();
        let (sender, receiver) = mpsc::channel::<Result<Bytes, io::Error>>(1);
        let response = run_request_with_usage(usage.clone(), async move {
            configure_client_disconnect(RoutingExecutionPolicy {
                cancel_on_client_disconnect,
                ..Default::default()
            });
            track_request_activity(activity_permit);
            let response = Response::new(Body::from_stream(stream::unfold(
                receiver,
                |mut receiver| async { receiver.recv().await.map(|item| (item, receiver)) },
            )));
            Ok(response)
        })
        .await
        .unwrap();
        assert_eq!(activity.active(), 1);
        let mut body = response.into_body();
        if cancel_on_client_disconnect {
            drop(body);
            assert!(sender.is_closed());
        } else {
            drop(sender);
            assert!(body.frame().await.is_none());
            assert_eq!(usage.metrics_snapshot().producers_in_flight, 0);
        }
        usage.shutdown(Duration::from_secs(1)).await.unwrap();
        assert_eq!(activity.active(), 0);
    }
}

#[tokio::test]
async fn connected_response_preserves_headers_size_hint_and_trailers() {
    let activity = Arc::new(crate::observability::request_activity::RequestActivity::default());
    let activity_permit = activity.begin().into_admission_permit();
    let response = run_request(async move {
        configure_client_disconnect(RoutingExecutionPolicy::default());
        track_request_activity(activity_permit);
        Ok(Response::builder()
            .status(201)
            .header("x-test", "unchanged")
            .body(Body::from("hello"))
            .unwrap())
    })
    .await
    .unwrap();
    assert_eq!(response.status(), 201);
    assert_eq!(response.headers()["x-test"], "unchanged");
    assert_eq!(response.body().size_hint().exact(), Some(5));
    assert_eq!(
        response.into_body().collect().await.unwrap().to_bytes(),
        "hello"
    );
    assert_eq!(activity.active(), 0);

    let mut trailers = HeaderMap::new();
    trailers.insert("x-finished", "yes".parse().unwrap());
    let activity_permit = activity.begin().into_admission_permit();
    let response = run_request(async move {
        configure_client_disconnect(RoutingExecutionPolicy::default());
        track_request_activity(activity_permit);
        let frames = stream::iter([
            Ok::<_, io::Error>(Frame::data(Bytes::from_static(b"hello"))),
            Ok(Frame::trailers(trailers)),
        ]);
        Ok(Response::new(Body::new(StreamBody::new(frames))))
    })
    .await
    .unwrap();
    let collected = response.into_body().collect().await.unwrap();
    assert_eq!(collected.trailers().unwrap()["x-finished"], "yes");
    assert_eq!(collected.to_bytes(), "hello");
}
