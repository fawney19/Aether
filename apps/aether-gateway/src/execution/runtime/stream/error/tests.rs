use super::{append_error_frame_payload, MAX_ERROR_BODY_BYTES};

#[test]
fn oversized_base64_error_frame_is_rejected_before_decode() {
    let mut body = Vec::new();
    let encoded = "x".repeat((MAX_ERROR_BODY_BYTES + 2) / 3 * 4 + 1);

    let keep_reading = append_error_frame_payload(&mut body, Some(&encoded), None)
        .expect("oversized frame should be handled without a decode error");

    assert!(!keep_reading);
    assert!(body.is_empty());
}

#[test]
fn error_frame_payload_is_capped_to_remaining_capture_budget() {
    let mut body = vec![b'a'; MAX_ERROR_BODY_BYTES - 2];

    let keep_reading = append_error_frame_payload(&mut body, None, Some("hello"))
        .expect("text payload should append");

    assert!(!keep_reading);
    assert_eq!(body.len(), MAX_ERROR_BODY_BYTES);
    assert_eq!(&body[MAX_ERROR_BODY_BYTES - 2..], b"he");
}
