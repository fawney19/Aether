use super::*;

#[test]
fn live_has_a_distinct_frontdoor_self_loop_error() {
    assert_eq!(
        LIVE_UPSTREAM_ERRORS.frontdoor_self_loop,
        "codex_live_websocket_frontdoor_self_loop"
    );
}

#[test]
fn turn_done_is_opaque_and_does_not_request_connection_close() {
    let message = AxumWsMessage::Text(r#"{"type":"turn.done","future":true}"#.into());
    let (_, is_close, is_session_close) = client_frame_metadata(&message);
    assert!(!is_close);
    assert!(!is_session_close);
}

#[test]
fn only_session_close_starts_the_bounded_drain() {
    let message = AxumWsMessage::Text(r#"{"type":"session.close","future":true}"#.into());
    let (_, is_close, is_session_close) = client_frame_metadata(&message);
    assert!(!is_close);
    assert!(is_session_close);
}

#[test]
fn session_update_model_is_pinned_without_dropping_unknown_fields() {
    let rewritten = rewrite_live_session_model(
            r#"{"type":"session.update","session":{"model":"client-alias","future":true},"event_id":"evt_1","unknown":{"nested":1}}"#,
            "provider-model",
        )
        .expect("session model should be rewritten");
    let value: Value = serde_json::from_str(&rewritten).expect("rewritten JSON");
    assert_eq!(value["session"]["model"], "provider-model");
    assert_eq!(value["session"]["future"], true);
    assert_eq!(value["event_id"], "evt_1");
    assert_eq!(value["unknown"]["nested"], 1);
}

#[test]
fn non_routing_live_frames_remain_opaque() {
    for raw in [
        r#"{"type":"input_audio_buffer.append","audio":"AA=="}"#,
        r#"{"type":"session.update","session":{"future":true}}"#,
        r#"{"type":"session.update","session":null}"#,
        "not-json",
    ] {
        assert_eq!(rewrite_live_session_model(raw, "provider-model"), None);
    }
}
