use serde_json::json;

use super::{encode_opaque_websocket_event, ParsedResponsesWebSocketFrame};

#[test]
fn parses_started_frame_once_with_raw_text_and_event_metadata() {
    let raw = r#"{"type":"response.in_progress","response":{"status":200}}"#;
    let frame = ParsedResponsesWebSocketFrame::parse(raw).expect("valid frame");

    assert_eq!(frame.raw_text(), raw);
    assert_eq!(frame.event_type(), Some("response.in_progress"));
    assert_eq!(frame.status(), None);
    assert!(frame.is_started());
    assert!(!frame.is_terminal());
    assert_eq!(frame.event()["response"]["status"], 200);
    assert_eq!(frame.event_type_for_log(), "response.in_progress");
}

#[test]
fn continuation_id_requires_a_successful_persistable_terminal() {
    for event_type in ["response.completed", "response.done"] {
        let raw = format!(r#"{{"type":"{event_type}","response":{{"id":"resp_persisted"}}}}"#);
        let frame = ParsedResponsesWebSocketFrame::parse(&raw).expect("valid terminal");
        assert_eq!(frame.continuation_response_id(), Some("resp_persisted"));
    }
    let incomplete = ParsedResponsesWebSocketFrame::parse(
            r#"{"type":"response.incomplete","response":{"id":"resp_partial","incomplete_details":{"reason":"max_output_tokens"}}}"#,
        )
        .expect("valid incomplete terminal");
    assert_eq!(incomplete.continuation_response_id(), Some("resp_partial"));

    for raw in [
        r#"{"type":"response.failed","response":{"id":"resp_failed"}}"#,
        r#"{"type":"response.cancelled","response":{"id":"resp_cancelled"}}"#,
        r#"{"type":"response.completed","status_code":500,"response":{"id":"resp_error"}}"#,
    ] {
        let frame = ParsedResponsesWebSocketFrame::parse(raw).expect("valid terminal");
        assert_eq!(frame.continuation_response_id(), None);
    }
}

#[test]
fn future_response_event_keeps_its_exact_original_text_and_unknown_fields() {
    let raw = "{ \n  \"future_top_level\": {\"nested\": [1, true, null]}, \n  \"type\": \"response.future_capability.delta\", \n  \"delta\": {\"new_wire_shape\": \"opaque\"}\n}";
    let frame = ParsedResponsesWebSocketFrame::parse(raw).expect("valid future event");

    assert_eq!(frame.raw_text(), raw);
    assert_eq!(
        frame.event()["future_top_level"],
        json!({"nested": [1, true, null]})
    );
    assert_eq!(frame.event()["delta"], json!({"new_wire_shape": "opaque"}));
    assert!(!frame.is_terminal());
}

#[test]
fn peeled_batch_event_encoding_preserves_the_complete_opaque_value() {
    let frame = ParsedResponsesWebSocketFrame::parse(
            r#"{"chunks":[{"type":"response.future.done","future_capability":{"mode":"new"},"response":{"id":"resp_future","future_usage":{"novel_tokens":7}}}]}"#,
        )
        .expect("valid private envelope");
    let events = frame.protocol_events();
    let event = events.first().expect("one future response event");
    let encoded = encode_opaque_websocket_event(event).expect("Value serialization succeeds");
    let round_trip: serde_json::Value =
        serde_json::from_str(&encoded).expect("encoded event stays valid JSON");

    assert_eq!(round_trip, **event);
    assert_eq!(round_trip["future_capability"], json!({"mode": "new"}));
    assert_eq!(round_trip["response"]["future_usage"]["novel_tokens"], 7);
}

#[test]
fn detects_a_top_level_named_lane_identity() {
    let frame = ParsedResponsesWebSocketFrame::parse(
        r#"{"type":"response.in_progress","stream_id":"planner","response":{"id":"resp_1"}}"#,
    )
    .expect("valid named-lane event");

    assert!(frame.carries_stream_id());
}

#[test]
fn detects_a_named_lane_identity_inside_a_batch() {
    let frame = ParsedResponsesWebSocketFrame::parse(
            r#"{"type":"codex.response.metadata","chunks":[{"type":"codex.rate_limits"},{"type":"response.completed","stream_id":"planner","response":{"id":"resp_1"}}]}"#,
        )
        .expect("valid named-lane batch");

    assert!(frame.carries_stream_id());
}

#[test]
fn response_payload_fields_are_not_mistaken_for_lane_framing() {
    let frame = ParsedResponsesWebSocketFrame::parse(
            r#"{"type":"response.completed","response":{"id":"resp_1","metadata":{"stream_id":"model-owned"}}}"#,
        )
        .expect("valid default-lane event");

    assert!(!frame.carries_stream_id());
}

#[test]
fn classifies_terminal_status_and_cancellation() {
    let completed =
        ParsedResponsesWebSocketFrame::parse(r#"{"type":"response.completed","status_code":201}"#)
            .expect("valid frame");
    assert_eq!(completed.status(), Some(201));
    assert_eq!(
        completed
            .terminal()
            .map(|terminal| (terminal.status_code, terminal.cancelled)),
        Some((201, false))
    );

    let cancelled = ParsedResponsesWebSocketFrame::parse(r#"{"type":"response.cancelled"}"#)
        .expect("valid frame");
    assert_eq!(cancelled.status(), Some(499));
    assert_eq!(
        cancelled
            .terminal()
            .map(|terminal| (terminal.status_code, terminal.cancelled)),
        Some((499, true))
    );

    let error = ParsedResponsesWebSocketFrame::parse(
        r#"{"type":"error","status_code":429,"error":{"type":"usage_limit_reached"}}"#,
    )
    .expect("valid frame");
    assert_eq!(error.status(), Some(429));
    assert!(error.is_terminal());

    let failed = ParsedResponsesWebSocketFrame::parse(
        r#"{"type":"response.failed","response":{"error":{"code":"rate_limit_exceeded"}}}"#,
    )
    .expect("valid frame");
    assert_eq!(failed.status(), Some(429));
}

#[test]
fn a_legitimate_incomplete_is_a_terminal_but_not_a_provider_failure() {
    for reason in [
        "max_output_tokens",
        "max_tokens",
        "content_filter",
        "tool_calls",
        "function_call",
        "MAX_OUTPUT_TOKENS",
    ] {
        let raw = format!(
            r#"{{"type":"response.incomplete","response":{{"status":"incomplete","incomplete_details":{{"reason":"{reason}"}}}}}}"#
        );
        let frame = ParsedResponsesWebSocketFrame::parse(&raw).expect("valid frame");

        assert!(frame.is_terminal(), "{reason} should end the turn");
        assert_eq!(
            frame
                .terminal()
                .map(|terminal| (terminal.status_code, terminal.cancelled)),
            Some((200, false)),
            "{reason} is a legitimate terminal result, not a 502 provider failure"
        );
    }
}

#[test]
fn a_top_level_incomplete_details_reason_is_also_honored() {
    let frame = ParsedResponsesWebSocketFrame::parse(
        r#"{"type":"response.incomplete","incomplete_details":{"reason":"max_output_tokens"}}"#,
    )
    .expect("valid frame");

    assert_eq!(frame.status(), Some(200));
}

#[test]
fn an_incomplete_without_a_reason_or_with_a_failure_reason_stays_a_provider_failure() {
    for raw in [
        r#"{"type":"response.incomplete"}"#,
        r#"{"type":"response.incomplete","response":{"incomplete_details":null}}"#,
        r#"{"type":"response.incomplete","response":{"incomplete_details":{"reason":""}}}"#,
        r#"{"type":"response.incomplete","response":{"incomplete_details":{"reason":"error"}}}"#,
        r#"{"type":"response.incomplete","response":{"incomplete_details":{"reason":"server_error"}}}"#,
    ] {
        let frame = ParsedResponsesWebSocketFrame::parse(raw).expect("valid frame");

        assert_eq!(
            frame.status(),
            Some(502),
            "an incomplete without a usable reason must stay a provider failure: {raw}"
        );
    }
}

#[test]
fn a_future_incomplete_reason_is_forward_compatible_without_hiding_explicit_errors() {
    let future = ParsedResponsesWebSocketFrame::parse(
            r#"{"type":"response.incomplete","response":{"incomplete_details":{"reason":"future_context_boundary"}}}"#,
        )
        .expect("valid frame");
    assert_eq!(future.status(), Some(200));

    let future_with_error = ParsedResponsesWebSocketFrame::parse(
            r#"{"type":"response.incomplete","response":{"error":{"code":"future_provider_error"},"incomplete_details":{"reason":"future_context_boundary"}}}"#,
        )
        .expect("valid frame");
    assert_eq!(future_with_error.status(), Some(502));
}

#[test]
fn a_legitimate_incomplete_still_respects_an_explicit_provider_status() {
    let explicit = ParsedResponsesWebSocketFrame::parse(
            r#"{"type":"response.incomplete","status_code":503,"response":{"incomplete_details":{"reason":"max_output_tokens"}}}"#,
        )
        .expect("valid frame");
    assert_eq!(explicit.status(), Some(503));

    let quota = ParsedResponsesWebSocketFrame::parse(
            r#"{"type":"response.incomplete","response":{"error":{"code":"rate_limit_exceeded"},"incomplete_details":{"reason":"max_output_tokens"}}}"#,
        )
        .expect("valid frame");
    assert_eq!(quota.status(), Some(429));
}

#[test]
fn a_legitimate_incomplete_batched_inside_a_chunks_envelope_is_not_a_failure() {
    let frame = ParsedResponsesWebSocketFrame::parse(
            r#"{"chunks":[{"type":"response.output_text.delta","delta":"hi"},{"type":"response.incomplete","response":{"incomplete_details":{"reason":"max_output_tokens"},"usage":{"total_tokens":9}}}]}"#,
        )
        .expect("valid frame");

    assert!(frame.is_chunked());
    assert!(frame.is_terminal());
    assert_eq!(frame.status(), Some(200));
    assert_eq!(frame.event_type(), Some("response.incomplete"));
    assert_eq!(
        frame.terminal_event().and_then(|event| event
            .pointer("/response/usage/total_tokens")
            .and_then(serde_json::Value::as_u64)),
        Some(9)
    );
}

#[test]
fn detects_a_terminal_batched_inside_a_chunks_envelope() {
    let frame = ParsedResponsesWebSocketFrame::parse(
            r#"{"chunks":[{"type":"response.output_text.delta","delta":"hi"},{"type":"response.completed","response":{"usage":{"total_tokens":8}}}]}"#,
        )
        .expect("valid frame");

    assert!(frame.is_chunked());
    assert!(frame.is_terminal());
    assert_eq!(frame.status(), Some(200));
    // The label and the recorded error body must name the event that ended
    // the turn, not the envelope.
    assert_eq!(frame.event_type(), Some("response.completed"));
    assert_eq!(
        frame.terminal_event().and_then(|event| event
            .pointer("/response/usage/total_tokens")
            .and_then(serde_json::Value::as_u64)),
        Some(8)
    );
    assert_eq!(frame.protocol_events().len(), 2);
}

#[test]
fn detects_a_start_event_batched_inside_a_chunks_envelope() {
    let frame = ParsedResponsesWebSocketFrame::parse(
        r#"{"chunks":[{"type":"codex.rate_limits"},{"type":"response.created"}]}"#,
    )
    .expect("valid frame");

    assert!(frame.is_started());
    assert!(!frame.is_terminal());
    assert_eq!(frame.protocol_events().len(), 2);
}

#[test]
fn an_envelope_may_carry_its_own_type_alongside_batched_events() {
    let frame = ParsedResponsesWebSocketFrame::parse(
            r#"{"type":"codex.response.metadata","chunks":[{"type":"response.failed","response":{"error":{"code":"rate_limit_exceeded"}}}]}"#,
        )
        .expect("valid frame");

    assert_eq!(frame.protocol_events().len(), 2);
    assert!(frame.is_terminal());
    assert_eq!(frame.status(), Some(429));
    assert_eq!(frame.event_type(), Some("response.failed"));
}

#[test]
fn a_batch_without_a_terminal_does_not_end_the_turn() {
    let frame = ParsedResponsesWebSocketFrame::parse(
            r#"{"chunks":[{"type":"response.output_text.delta","delta":"a"},{"type":"response.output_text.delta","delta":"b"}]}"#,
        )
        .expect("valid frame");

    assert!(!frame.is_terminal());
    assert!(!frame.is_started());
    assert!(frame.terminal_event().is_none());
}

#[test]
fn an_unrecognized_shape_is_still_surfaced_as_one_event() {
    let frame =
        ParsedResponsesWebSocketFrame::parse(r#"{"unexpected":true}"#).expect("valid frame");

    assert_eq!(frame.protocol_events().len(), 1);
    assert!(!frame.is_chunked());
    assert!(!frame.is_terminal());
    assert_eq!(frame.event_type(), None);
    assert_eq!(frame.event_type_for_log(), "invalid_json");
}

#[test]
fn preserves_safe_log_label_boundaries() {
    let unsafe_label =
        ParsedResponsesWebSocketFrame::parse(r#"{"type":"not safe / contains spaces"}"#)
            .expect("valid frame");
    assert_eq!(unsafe_label.event_type_for_log(), "unknown");

    let missing_label =
        ParsedResponsesWebSocketFrame::parse(r#"{"message":"ok"}"#).expect("valid frame");
    assert_eq!(missing_label.event_type_for_log(), "invalid_json");
}

#[test]
fn rejects_invalid_json() {
    assert!(ParsedResponsesWebSocketFrame::parse("not-json").is_err());
}
