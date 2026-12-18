use aether_runtime_base::bounded_queue;

use super::{
    protocol, safe_peer_stream_error, ControlPlaneClient, HubRouter, ProxyConn,
    MAX_REQUEST_BODY_FRAME_SIZE,
};
use axum::extract::ws::Message;
use bytes::Bytes;
use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use tokio::sync::watch;

#[test]
fn peer_stream_errors_are_projected_to_finite_categories() {
    let sensitive = safe_peer_stream_error(
        "request failed for https://alice:secret@10.0.0.8/private?token=query-secret\r\nx: y",
    );
    assert_eq!(sensitive, "tunnel stream relay error");
    for secret in ["alice", "secret", "10.0.0.8", "private", "query", "x: y"] {
        assert!(!sensitive.contains(secret), "leaked {secret}: {sensitive}");
    }
    assert_eq!(
        safe_peer_stream_error("upstream connect timeout: Bearer secret"),
        "tunnel stream timeout error"
    );
    assert_eq!(
        safe_peer_stream_error("outbound backpressure timeout"),
        "tunnel stream timeout error"
    );
}

fn build_meta() -> protocol::RequestMeta {
    protocol::RequestMeta {
        provider_id: None,
        endpoint_id: None,
        key_id: None,
        method: "GET".to_string(),
        url: "https://example.com".to_string(),
        headers: HashMap::new(),
        stream: false,
        request_timeout_ms: None,
        stream_first_byte_timeout_ms: None,
        timeout: 30,
        follow_redirects: None,
        http1_only: false,
        transport_profile: None,
    }
}

#[tokio::test]
async fn cancel_local_stream_notifies_proxy() {
    let hub = HubRouter::new(ControlPlaneClient::disabled());

    let (proxy_tx, mut proxy_rx) = bounded_queue(8);
    let (proxy_close_tx, _) = watch::channel(false);
    let proxy = Arc::new(ProxyConn::new(
        100,
        "node-1".to_string(),
        "Node 1".to_string(),
        proxy_tx,
        proxy_close_tx,
        16,
        2,
    ));
    hub.register_proxy(proxy);

    let stream = hub
        .open_local_stream("node-1", &build_meta())
        .await
        .expect("open local stream");
    let _ = proxy_rx.try_recv().expect("headers frame");
    hub.push_local_request_body(stream.id, Bytes::new(), true)
        .await
        .expect("finish empty body");
    let _ = proxy_rx.try_recv().expect("body frame");

    hub.cancel_local_stream(stream.id, "client dropped");

    let cancelled = proxy_rx.try_recv().expect("cancel frame");
    let cancelled_data = match cancelled {
        Message::Binary(data) => data.to_vec(),
        other => panic!("unexpected message: {other:?}"),
    };
    let header = protocol::FrameHeader::parse(&cancelled_data).expect("cancel frame header");
    assert_eq!(header.msg_type, protocol::STREAM_ERROR);
}

#[tokio::test]
async fn cancel_local_stream_uses_reset_stream_for_v3_proxy() {
    let hub = HubRouter::new(ControlPlaneClient::disabled());

    let (proxy_tx, mut proxy_rx) = bounded_queue(8);
    let (proxy_close_tx, _) = watch::channel(false);
    let proxy = Arc::new(ProxyConn::new(
        101,
        "node-v3-reset".to_string(),
        "Node V3 Reset".to_string(),
        proxy_tx,
        proxy_close_tx,
        16,
        3,
    ));
    hub.register_proxy(proxy);

    let stream = hub
        .open_local_stream("node-v3-reset", &build_meta())
        .await
        .expect("open local stream");
    let _ = proxy_rx.try_recv().expect("headers frame");

    hub.cancel_local_stream(stream.id, "client dropped");

    let cancelled = proxy_rx.try_recv().expect("cancel frame");
    let cancelled_data = match cancelled {
        Message::Binary(data) => data.to_vec(),
        other => panic!("unexpected message: {other:?}"),
    };
    let header = protocol::FrameHeader::parse(&cancelled_data).expect("cancel frame header");
    assert_eq!(header.msg_type, protocol::RESET_STREAM);
    let payload = protocol::decode_payload(&cancelled_data, &header).expect("payload");
    let payload: protocol::ResetStreamPayload =
        serde_json::from_slice(&payload).expect("reset payload");
    assert_eq!(payload.reason, "client dropped");
}

#[tokio::test]
async fn window_update_unblocks_v3_request_body_flow_control() {
    let hub = HubRouter::new(ControlPlaneClient::disabled());

    let (proxy_tx, mut proxy_rx) = bounded_queue(512);
    let (proxy_close_tx, _) = watch::channel(false);
    let proxy = Arc::new(ProxyConn::new(
        102,
        "node-v3-window".to_string(),
        "Node V3 Window".to_string(),
        proxy_tx,
        proxy_close_tx,
        16,
        3,
    ));
    hub.register_proxy(proxy);

    let stream = hub
        .open_local_stream("node-v3-window", &build_meta())
        .await
        .expect("open local stream");
    let _ = proxy_rx.try_recv().expect("headers frame");
    let stream_id = stream.id;
    let proxy_stream_id = stream.proxy_stream_id;
    let payload = Bytes::from(vec![
        b'x';
        (*super::STREAM_INITIAL_WINDOW_BYTES as usize) + 17
    ]);

    let push_task = tokio::spawn({
        let hub = Arc::clone(&hub);
        async move { hub.push_local_request_body(stream_id, payload, true).await }
    });

    tokio::time::sleep(std::time::Duration::from_millis(25)).await;
    assert!(
        !push_task.is_finished(),
        "request body should wait after exhausting the initial stream window"
    );

    let mut window_update = protocol::encode_window_update(proxy_stream_id, 17);
    hub.handle_proxy_frame(102, &mut window_update).await;

    push_task
        .await
        .expect("push task should join")
        .expect("window update should let body send complete");
}

#[tokio::test]
async fn push_local_request_body_splits_large_payload_and_marks_end() {
    let hub = HubRouter::new(ControlPlaneClient::disabled());

    let (proxy_tx, mut proxy_rx) = bounded_queue(8);
    let (proxy_close_tx, _) = watch::channel(false);
    let proxy = Arc::new(ProxyConn::new(
        200,
        "node-2".to_string(),
        "Node 2".to_string(),
        proxy_tx,
        proxy_close_tx,
        16,
        2,
    ));
    hub.register_proxy(proxy);

    let stream = hub
        .open_local_stream("node-2", &build_meta())
        .await
        .expect("open local stream");
    let _ = proxy_rx.try_recv().expect("headers frame");

    let payload = Bytes::from(vec![b'x'; MAX_REQUEST_BODY_FRAME_SIZE + 17]);
    hub.push_local_request_body(stream.id, payload, true)
        .await
        .expect("push request body");

    let first = match proxy_rx.try_recv().expect("first body frame") {
        Message::Binary(data) => data.to_vec(),
        other => panic!("unexpected message: {other:?}"),
    };
    let first_header = protocol::FrameHeader::parse(&first).expect("first body header");
    assert_eq!(first_header.msg_type, protocol::REQUEST_BODY);
    assert_eq!(first_header.flags & protocol::FLAG_GZIP_COMPRESSED, 0);
    assert_eq!(first_header.flags & protocol::FLAG_END_STREAM, 0);

    let second = match proxy_rx.try_recv().expect("second body frame") {
        Message::Binary(data) => data.to_vec(),
        other => panic!("unexpected message: {other:?}"),
    };
    let second_header = protocol::FrameHeader::parse(&second).expect("second body header");
    assert_eq!(second_header.msg_type, protocol::REQUEST_BODY);
    assert_eq!(second_header.flags & protocol::FLAG_GZIP_COMPRESSED, 0);
    assert_ne!(second_header.flags & protocol::FLAG_END_STREAM, 0);
}

#[tokio::test]
async fn goaway_marks_connection_draining_and_reroutes_new_streams() {
    let hub = HubRouter::new(ControlPlaneClient::disabled());

    let (proxy_one_tx, mut proxy_one_rx) = bounded_queue(8);
    let (proxy_one_close_tx, _) = watch::channel(false);
    let proxy_one = Arc::new(ProxyConn::new(
        201,
        "node-drain".to_string(),
        "Node Drain".to_string(),
        proxy_one_tx,
        proxy_one_close_tx,
        16,
        2,
    ));
    hub.register_proxy(Arc::clone(&proxy_one));

    let (proxy_two_tx, mut proxy_two_rx) = bounded_queue(8);
    let (proxy_two_close_tx, _) = watch::channel(false);
    let proxy_two = Arc::new(ProxyConn::new(
        202,
        "node-drain".to_string(),
        "Node Drain".to_string(),
        proxy_two_tx,
        proxy_two_close_tx,
        16,
        2,
    ));
    hub.register_proxy(Arc::clone(&proxy_two));

    let mut goaway = protocol::encode_goaway();
    hub.handle_proxy_frame(201, &mut goaway).await;
    assert!(
        proxy_one.is_draining(),
        "first connection should be draining"
    );
    assert!(
        !proxy_two.is_draining(),
        "second connection should remain schedulable"
    );

    let _stream = hub
        .open_local_stream("node-drain", &build_meta())
        .await
        .expect("open local stream");
    assert!(
        proxy_one_rx.try_recv().is_err(),
        "draining connection should not receive new streams"
    );
    let routed = proxy_two_rx
        .try_recv()
        .expect("headers should route to second connection");
    let routed_data = match routed {
        Message::Binary(data) => data.to_vec(),
        other => panic!("unexpected message: {other:?}"),
    };
    let header = protocol::FrameHeader::parse(&routed_data).expect("frame header");
    assert_eq!(header.msg_type, protocol::REQUEST_HEADERS);
}

#[tokio::test]
async fn heartbeat_callback_failure_does_not_send_fake_ack() {
    let hub = HubRouter::new(ControlPlaneClient::local(
        |_connection, _payload| Box::pin(async { Err("db unavailable".to_string()) }),
        |_connection, _connected, _conn_count, _observed_at_unix_secs| Box::pin(async { Ok(()) }),
    ));

    let (proxy_tx, mut proxy_rx) = bounded_queue(8);
    let (proxy_close_tx, _) = watch::channel(false);
    let proxy = Arc::new(ProxyConn::new(
        300,
        "node-3".to_string(),
        "Node 3".to_string(),
        proxy_tx,
        proxy_close_tx,
        16,
        2,
    ));
    hub.register_proxy(proxy);

    let payload = serde_json::to_vec(&serde_json::json!({
        "node_id": "node-3",
        "heartbeat_id": 99u64,
    }))
    .expect("payload should serialize");
    let mut frame = protocol::encode_frame(1, protocol::HEARTBEAT_DATA, 0, &payload);
    hub.handle_proxy_frame(300, &mut frame).await;

    assert!(proxy_rx.try_recv().is_err());
}

#[tokio::test]
async fn heartbeat_for_another_node_is_rejected_before_callback_and_ack() {
    let callback_calls = Arc::new(AtomicUsize::new(0));
    let callback_calls_for_heartbeat = Arc::clone(&callback_calls);
    let hub = HubRouter::new(ControlPlaneClient::local(
        move |_connection, _payload| {
            callback_calls_for_heartbeat.fetch_add(1, Ordering::Relaxed);
            Box::pin(async { Ok(br#"{"heartbeat_id":99}"#.to_vec()) })
        },
        |_connection, _connected, _conn_count, _observed_at_unix_secs| Box::pin(async { Ok(()) }),
    ));

    let (proxy_tx, mut proxy_rx) = bounded_queue(8);
    let (proxy_close_tx, _) = watch::channel(false);
    let proxy = Arc::new(ProxyConn::new(
        301,
        "authenticated-node".to_string(),
        "Authenticated Node".to_string(),
        proxy_tx,
        proxy_close_tx,
        16,
        2,
    ));
    hub.register_proxy(proxy);

    let payload = serde_json::to_vec(&serde_json::json!({
        "node_id": "victim-node",
        "heartbeat_id": 99u64,
    }))
    .expect("payload should serialize");
    let mut frame = protocol::encode_frame(1, protocol::HEARTBEAT_DATA, 0, &payload);
    hub.handle_proxy_frame(301, &mut frame).await;

    assert_eq!(callback_calls.load(Ordering::Relaxed), 0);
    assert!(proxy_rx.try_recv().is_err());
}

#[tokio::test]
async fn second_stream_works_after_first_completes_via_stream_end() {
    let hub = HubRouter::new(ControlPlaneClient::disabled());

    let (proxy_tx, mut proxy_rx) = bounded_queue(8);
    let (proxy_close_tx, _) = watch::channel(false);
    let proxy = Arc::new(ProxyConn::new(
        400,
        "node-reuse".to_string(),
        "Node Reuse".to_string(),
        proxy_tx,
        proxy_close_tx,
        16,
        2,
    ));
    hub.register_proxy(Arc::clone(&proxy));

    // First request: open stream, send body, simulate proxy response + STREAM_END
    let stream1 = hub
        .open_local_stream("node-reuse", &build_meta())
        .await
        .expect("open first stream");
    let _ = proxy_rx.try_recv().expect("first headers frame");
    hub.push_local_request_body(stream1.id, Bytes::new(), true)
        .await
        .expect("first body");
    let _ = proxy_rx.try_recv().expect("first body frame");

    // Simulate proxy sending RESPONSE_HEADERS
    let resp_meta = serde_json::to_vec(&serde_json::json!({
        "status": 200,
        "headers": []
    }))
    .unwrap();
    let mut resp_headers_frame = protocol::encode_frame(
        // Extract the proxy_stream_id from the request headers frame
        2, // first stream_id allocated
        protocol::RESPONSE_HEADERS,
        0,
        &resp_meta,
    );
    hub.handle_proxy_frame(400, &mut resp_headers_frame).await;

    // Simulate proxy sending STREAM_END
    let mut end_frame = protocol::encode_frame(2, protocol::STREAM_END, 0, &[]);
    hub.handle_proxy_frame(400, &mut end_frame).await;

    // Verify stream_count went back to 0
    assert_eq!(
        proxy
            .stream_count
            .load(std::sync::atomic::Ordering::Relaxed),
        0,
        "stream_count should be 0 after STREAM_END"
    );

    // Second request: should work
    let stream2 = hub
        .open_local_stream("node-reuse", &build_meta())
        .await
        .expect("open second stream should succeed");
    let second_headers = proxy_rx.try_recv().expect("second headers frame");
    let second_data = match second_headers {
        Message::Binary(data) => data.to_vec(),
        other => panic!("unexpected message: {other:?}"),
    };
    let header = protocol::FrameHeader::parse(&second_data).expect("second request header frame");
    assert_eq!(header.msg_type, protocol::REQUEST_HEADERS);
    assert_ne!(
        header.stream_id, 2,
        "second stream should have different stream_id"
    );

    // Simulate proxy response for second stream
    let mut resp2_headers =
        protocol::encode_frame(header.stream_id, protocol::RESPONSE_HEADERS, 0, &resp_meta);
    hub.handle_proxy_frame(400, &mut resp2_headers).await;

    let response = stream2
        .wait_headers(std::time::Duration::from_secs(1))
        .await
        .expect("second stream should receive headers");
    assert_eq!(response.status, 200);
}
