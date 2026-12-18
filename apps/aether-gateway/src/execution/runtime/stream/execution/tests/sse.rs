use super::*;

#[test]
fn openai_client_formats_disallow_proxy_generated_sse_control_blocks() {
    let mut plan = ExecutionPlan {
        target: Default::default(),
        request_id: "req-openai-keepalive".into(),
        candidate_id: Some("cand-openai-keepalive".into()),
        provider_name: Some("openai".into()),
        provider_id: "prov-1".into(),
        endpoint_id: "ep-1".into(),
        key_id: "key-1".into(),
        method: "POST".into(),
        url: "https://example.com/v1/chat/completions".into(),
        headers: BTreeMap::new(),
        content_type: Some("application/json".into()),
        content_encoding: None,
        body: RequestBody::from_json(json!({"stream": true})),
        stream: true,
        client_api_format: "openai:chat".into(),
        provider_api_format: "openai:chat".into(),
        model_name: Some("gpt-5.4".into()),
        proxy: None,
        transport_profile: None,
        timeouts: None,
    };

    assert!(!client_format_allows_proxy_generated_sse_control_blocks(
        &plan
    ));
    plan.client_api_format = "openai:responses".into();
    assert!(!client_format_allows_proxy_generated_sse_control_blocks(
        &plan
    ));
    plan.client_api_format = "claude:messages".into();
    assert!(client_format_allows_proxy_generated_sse_control_blocks(
        &plan
    ));
}

#[tokio::test]
async fn native_anthropic_sse_body_ends_at_message_stop_while_sender_is_alive() {
    let (tx, rx) = mpsc::channel::<Result<Bytes, std::io::Error>>(1);
    let message_stop =
        Bytes::from_static(b"event: message_stop\ndata: {\"type\":\"message_stop\"}\n\n");
    tx.send(Ok(message_stop.clone()))
        .await
        .expect("message_stop should send");
    let mut body_stream = Box::pin(build_sse_body_stream(
        Vec::new(),
        rx,
        true,
        false,
        true,
        Duration::from_secs(60),
    ));

    let chunk = tokio::time::timeout(Duration::from_millis(50), body_stream.next())
        .await
        .expect("message_stop should arrive immediately")
        .expect("stream should yield message_stop")
        .expect("message_stop should be successful");
    assert_eq!(chunk, message_stop);
    assert!(
        tokio::time::timeout(Duration::from_millis(50), body_stream.next())
            .await
            .expect("body EOF must not wait for the producer")
            .is_none()
    );
    assert!(tx.is_closed(), "body EOF should drop the receiver");
}

#[tokio::test]
async fn sse_body_stream_emits_initial_and_periodic_keepalive_without_business_chunks() {
    let (_tx, rx) = mpsc::channel::<Result<Bytes, std::io::Error>>(1);
    let mut body_stream = Box::pin(build_sse_body_stream(
        Vec::new(),
        rx,
        true,
        true,
        false,
        Duration::from_millis(10),
    ));

    let first = tokio::time::timeout(Duration::from_millis(50), body_stream.next())
        .await
        .expect("initial keepalive should be immediate")
        .expect("stream should yield initial keepalive")
        .expect("initial keepalive should be ok");
    assert_eq!(first.as_ref(), b": aether-keepalive\n\n");

    let second = tokio::time::timeout(Duration::from_millis(100), body_stream.next())
        .await
        .expect("periodic keepalive should arrive")
        .expect("stream should yield periodic keepalive")
        .expect("periodic keepalive should be ok");
    assert_eq!(second.as_ref(), b": aether-keepalive\n\n");
}

#[tokio::test]
async fn sse_body_stream_filters_control_blocks_without_synthetic_keepalive() {
    let (tx, rx) = mpsc::channel::<Result<Bytes, std::io::Error>>(1);
    let mut body_stream = Box::pin(build_sse_body_stream(
        vec![Bytes::from_static(b": upstream-keepalive\n\n")],
        rx,
        true,
        false,
        false,
        Duration::from_millis(10),
    ));

    assert!(
        tokio::time::timeout(Duration::from_millis(30), body_stream.next())
            .await
            .is_err(),
        "control-only prefetched blocks should not produce client-visible chunks"
    );

    tx.send(Ok(Bytes::from_static(
        b"data: {\"id\":\"chatcmpl-no-keepalive\"}\n\n",
    )))
    .await
    .expect("business chunk should send");
    let chunk = tokio::time::timeout(Duration::from_millis(50), body_stream.next())
        .await
        .expect("business chunk should arrive")
        .expect("stream should yield business chunk")
        .expect("business chunk should be ok");
    assert_eq!(
        chunk.as_ref(),
        b"data: {\"id\":\"chatcmpl-no-keepalive\"}\n\n"
    );
}

#[tokio::test]
async fn sse_body_stream_drops_upstream_control_only_blocks() {
    let (_tx, rx) = mpsc::channel::<Result<Bytes, std::io::Error>>(1);
    let mut body_stream = Box::pin(build_sse_body_stream(
            vec![
                Bytes::from_static(b": upstream-keepalive\n\n"),
                Bytes::from_static(b"event: ping\nid: 1\nretry: 1000\n\n"),
                Bytes::from_static(
                    b"event: response.output_text.delta\ndata: {\"type\":\"response.output_text.delta\",\"delta\":\"hi\"}\n\n",
                ),
            ],
            rx,
            true,
            true,
            false,
            Duration::from_secs(60),
        ));

    let chunk = tokio::time::timeout(Duration::from_millis(50), body_stream.next())
        .await
        .expect("business chunk should arrive")
        .expect("stream should yield business chunk")
        .expect("business chunk should be ok");
    let text = std::str::from_utf8(chunk.as_ref()).expect("chunk should be utf8");
    assert!(text.contains("event: response.output_text.delta"));
    assert!(text.contains("data: {\"type\":\"response.output_text.delta\""));
    assert!(!text.contains("upstream-keepalive"));
    assert!(!text.contains("event: ping"));
    assert!(!text.contains("retry: 1000"));
}

#[tokio::test]
async fn sse_body_stream_filters_control_blocks_across_chunk_boundaries() {
    let (_tx, rx) = mpsc::channel::<Result<Bytes, std::io::Error>>(1);
    let mut body_stream = Box::pin(build_sse_body_stream(
        vec![
            Bytes::from_static(b": upstream-keepalive\n"),
            Bytes::from_static(b"\n"),
            Bytes::from_static(b"event: response.created\n"),
            Bytes::from_static(b"data: {\"type\":\"response.created\"}\n\n"),
        ],
        rx,
        true,
        true,
        false,
        Duration::from_secs(60),
    ));

    let chunk = tokio::time::timeout(Duration::from_millis(50), body_stream.next())
        .await
        .expect("business chunk should arrive")
        .expect("stream should yield business chunk")
        .expect("business chunk should be ok");
    let text = std::str::from_utf8(chunk.as_ref()).expect("chunk should be utf8");
    assert_eq!(
        text,
        "event: response.created\ndata: {\"type\":\"response.created\"}\n\n"
    );
}

#[tokio::test]
async fn sse_body_stream_forwards_data_line_before_block_boundary() {
    let (tx, rx) = mpsc::channel::<Result<Bytes, std::io::Error>>(4);
    let mut body_stream = Box::pin(build_sse_body_stream(
        Vec::new(),
        rx,
        true,
        true,
        false,
        Duration::from_secs(60),
    ));

    let keepalive = tokio::time::timeout(Duration::from_millis(50), body_stream.next())
        .await
        .expect("initial keepalive should be immediate")
        .expect("stream should yield initial keepalive")
        .expect("initial keepalive should be ok");
    assert_eq!(keepalive.as_ref(), b": aether-keepalive\n\n");

    tx.send(Ok(Bytes::from_static(
        b"event: response.output_text.delta\n",
    )))
    .await
    .expect("event line should send");
    assert!(
        tokio::time::timeout(Duration::from_millis(20), body_stream.next())
            .await
            .is_err(),
        "event-only partial block should remain buffered"
    );

    tx.send(Ok(Bytes::from_static(
        b"data: {\"type\":\"response.output_text.delta\",\"delta\":\"hi\"}\n",
    )))
    .await
    .expect("data line should send");
    let data_chunk = tokio::time::timeout(Duration::from_millis(50), body_stream.next())
        .await
        .expect("data-bearing block should stream before terminator")
        .expect("stream should yield data-bearing block")
        .expect("data-bearing block should be ok");
    assert_eq!(
            data_chunk.as_ref(),
            b"event: response.output_text.delta\ndata: {\"type\":\"response.output_text.delta\",\"delta\":\"hi\"}\n"
        );

    tx.send(Ok(Bytes::from_static(b"\n")))
        .await
        .expect("terminator should send");
    let terminator = tokio::time::timeout(Duration::from_millis(50), body_stream.next())
        .await
        .expect("terminator should stream")
        .expect("stream should yield terminator")
        .expect("terminator should be ok");
    assert_eq!(terminator.as_ref(), b"\n");
}

#[tokio::test]
async fn sse_body_stream_uses_local_keepalive_when_prefetched_blocks_are_control_only() {
    let (_tx, rx) = mpsc::channel::<Result<Bytes, std::io::Error>>(1);
    let mut body_stream = Box::pin(build_sse_body_stream(
        vec![Bytes::from_static(b": upstream-keepalive\n\n")],
        rx,
        true,
        true,
        false,
        Duration::from_secs(60),
    ));

    let first = tokio::time::timeout(Duration::from_millis(50), body_stream.next())
        .await
        .expect("local keepalive should arrive")
        .expect("stream should yield local keepalive")
        .expect("local keepalive should be ok");
    assert_eq!(first.as_ref(), b": aether-keepalive\n\n");
}
