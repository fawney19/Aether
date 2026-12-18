use super::*;

#[tokio::test]
async fn error_survives_a_full_buffer() {
    let buffer = ResponseBuffer::new(CHUNK_BYTES);
    let mut receiver = buffer.take_receiver().unwrap();
    assert!(buffer.push(Bytes::from(vec![b'x'; CHUNK_BYTES])));
    buffer.finish(Err("proxy disconnected".into()));
    assert!(matches!(
        receiver.recv().await,
        Some(LocalBodyEvent::Chunk(_))
    ));
    assert!(
        matches!(receiver.recv().await, Some(LocalBodyEvent::Error(error)) if error == "proxy disconnected")
    );
    assert!(receiver.recv().await.is_none());
}

#[tokio::test]
async fn small_frames_are_coalesced_within_the_byte_budget() {
    let buffer = ResponseBuffer::new(4096);
    let mut receiver = buffer.take_receiver().unwrap();
    for _ in 0..4096 {
        assert!(buffer.push(Bytes::from_static(b"x")));
    }
    assert!(!buffer.push(Bytes::from_static(b"x")));
    assert_eq!(buffer.state.lock().chunks.len(), 1);
    buffer.finish(Ok(()));
    assert!(
        matches!(receiver.recv().await, Some(LocalBodyEvent::Chunk(chunk)) if chunk.len() == 4096)
    );
    assert!(matches!(receiver.recv().await, Some(LocalBodyEvent::End)));
}

#[tokio::test]
async fn terminal_wakes_an_empty_receiver_and_is_not_overwritten() {
    let buffer = ResponseBuffer::new(1024);
    let mut receiver = buffer.take_receiver().unwrap();
    let task = tokio::spawn(async move { receiver.recv().await });
    tokio::task::yield_now().await;
    buffer.finish(Err("cancelled".into()));
    buffer.finish(Ok(()));
    assert!(
        matches!(task.await.unwrap(), Some(LocalBodyEvent::Error(error)) if error == "cancelled")
    );
}
