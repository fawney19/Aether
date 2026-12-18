use super::*;

#[test]
fn execution_stream_frame_codec_has_a_bounded_line_length() {
    assert_eq!(
        execution_stream_frame_codec().max_length(),
        crate::execution::runtime::MAX_EXECUTION_STREAM_FRAME_LINE_BYTES
    );
}

#[test]
fn post_stop_reader_yields_after_bounded_empty_chunks() {
    let polls = Arc::new(AtomicUsize::new(0));
    let polls_for_stream = Arc::clone(&polls);
    let stream = futures_util::stream::poll_fn(move |_| {
        let poll = polls_for_stream.fetch_add(1, Ordering::SeqCst);
        if poll < POST_STOP_MAX_EMPTY_CHUNKS_PER_POLL * 2 {
            std::task::Poll::Ready(Some(Ok::<Bytes, std::io::Error>(Bytes::new())))
        } else {
            std::task::Poll::Ready(Some(Ok::<Bytes, std::io::Error>(Bytes::from_static(b"x"))))
        }
    });
    let mut reader = Box::pin(PostStopLimitedStreamReader::new(
        stream,
        PostStopFrameReadBudget::new(),
    ));
    let waker = futures_util::task::noop_waker();
    let mut context = std::task::Context::from_waker(&waker);
    let mut storage = [0u8; 1];
    let mut read_buf = tokio::io::ReadBuf::new(&mut storage);

    let result = tokio::io::AsyncRead::poll_read(reader.as_mut(), &mut context, &mut read_buf);

    assert!(result.is_pending());
    assert_eq!(
        polls.load(Ordering::SeqCst),
        POST_STOP_MAX_EMPTY_CHUNKS_PER_POLL
    );
}

#[tokio::test]
async fn post_stop_activation_trims_prefetched_current_item_immediately() {
    const GIANT_TAIL_BYTES: usize = 4 * 1024 * 1024;

    let mut combined = ndjson_frame(StreamFrame {
        frame_type: StreamFrameType::Data,
        payload: StreamFramePayload::Data {
            chunk_b64: None,
            text: Some("event: message_stop\ndata: {\"type\":\"message_stop\"}\n\n".to_string()),
        },
    })
    .to_vec();
    combined.resize(combined.len() + GIANT_TAIL_BYTES, b'x');
    let frame_stream =
        futures_util::stream::iter([Ok::<Bytes, std::io::Error>(Bytes::from(combined))]);
    let reader = PostStopLimitedStreamReader::new(frame_stream, PostStopFrameReadBudget::new());
    let mut lines = tokio_util::codec::FramedRead::new(reader, execution_stream_frame_codec());

    read_next_frame(&mut lines)
        .await
        .expect("frame should decode")
        .expect("data frame should exist");
    assert!(lines
        .get_ref()
        .current
        .as_ref()
        .is_some_and(|current| current.len() > ANTHROPIC_POST_STOP_DRAIN_MAX_BYTES));

    let already_buffered = lines.read_buffer().len();
    lines.read_buffer_mut().reserve(GIANT_TAIL_BYTES);
    assert!(lines.read_buffer().capacity() >= GIANT_TAIL_BYTES);
    assert!(!activate_post_stop_frame_read_budget(&mut lines));
    let retained = lines
        .get_ref()
        .current
        .as_ref()
        .map(Bytes::len)
        .unwrap_or_default();
    assert_eq!(
        retained,
        ANTHROPIC_POST_STOP_DRAIN_MAX_BYTES.saturating_sub(already_buffered)
    );
    assert_eq!(lines.read_buffer().len(), already_buffered);
    assert!(lines.read_buffer().capacity() <= ANTHROPIC_POST_STOP_DRAIN_MAX_BYTES);
}

#[test]
fn post_stop_activation_releases_over_limit_framed_buffer() {
    let frame_stream = futures_util::stream::empty::<Result<Bytes, std::io::Error>>();
    let reader = PostStopLimitedStreamReader::new(frame_stream, PostStopFrameReadBudget::new());
    let mut lines = tokio_util::codec::FramedRead::new(reader, execution_stream_frame_codec());
    lines
        .read_buffer_mut()
        .resize(ANTHROPIC_POST_STOP_DRAIN_MAX_BYTES + 1, b'x');

    assert!(activate_post_stop_frame_read_budget(&mut lines));
    assert!(lines.read_buffer().is_empty());
    assert_eq!(lines.read_buffer().capacity(), 0);
}
