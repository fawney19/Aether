#[test]
fn image_streams_only_prefetch_when_explicitly_requested() {
    for force_prefetch in [false, true] {
        let policy = super::StreamCommitPolicy::for_response(
            true,
            Some("text/event-stream"),
            "openai:image",
            "openai:image",
            false,
            false,
            force_prefetch,
        );
        assert_eq!(policy.commits_on_response_headers(), !force_prefetch);
        assert!(!policy.requires_bounded_frame_wait());
    }
}

#[test]
fn generic_sse_waits_through_setup_and_classifies_fragmented_errors() {
    let setup = b"event: response.created\ndata: {\"type\":\"response.created\"}\n\n";
    let failure = b"event: response.failed\ndata: {\"type\":\"response.failed\",\"response\":{\"error\":{\"type\":\"server_error\",\"message\":\"capacity exhausted\"}}}\n\n";
    for split in 1..failure.len() {
        let policy = super::StreamCommitPolicy::FirstSseSemanticEvent {
            max_bytes: 4096,
            max_wait: std::time::Duration::from_secs(1),
        };
        let mut gate = super::StreamCommitGate::new(policy);
        assert_eq!(
            gate.observe_provider_bytes(setup),
            super::StreamPrecommitObservation::Pending
        );
        for control in [
                b"event: ping\ndata: keepalive\n\n".as_slice(),
                b"data: {\"type\":\"response.output_item.added\",\"item\":{\"type\":\"reasoning\",\"summary\":[]}}\n\n".as_slice(),
                b"data: {\"type\":\"response.reasoning_summary_part.added\",\"part\":{\"type\":\"summary_text\",\"text\":\"\"}}\n\n".as_slice(),
            ] {
                assert_eq!(gate.observe_provider_bytes(control), super::StreamPrecommitObservation::Pending);
            }
        assert_eq!(
            gate.observe_provider_bytes(&failure[..split]),
            super::StreamPrecommitObservation::Pending
        );
        assert!(matches!(
            gate.observe_provider_bytes(&failure[split..]),
            super::StreamPrecommitObservation::UpstreamError { .. }
        ));
    }
}

#[test]
fn generic_sse_commits_on_content_or_tool_call_but_not_role() {
    for output in [
        "data: {\"choices\":[{\"delta\":{\"content\":\"hello\"}}]}\n\n",
        "data: {\"choices\":[{\"delta\":{\"tool_calls\":[{\"id\":\"call-1\"}]}}]}\n\n",
    ] {
        let mut gate =
            super::StreamCommitGate::new(super::StreamCommitPolicy::FirstSseSemanticEvent {
                max_bytes: 4096,
                max_wait: std::time::Duration::from_secs(1),
            });
        assert_eq!(
            gate.observe_provider_bytes(
                b"data: {\"choices\":[{\"delta\":{\"role\":\"assistant\",\"content\":\"\"}}]}\n\n"
            ),
            super::StreamPrecommitObservation::Pending
        );
        assert_eq!(
            gate.observe_provider_bytes(output.as_bytes()),
            super::StreamPrecommitObservation::Commit
        );
        assert_eq!(
            gate.observe_provider_bytes(b"data: {\"error\":{\"message\":\"late error\"}}\n\n"),
            super::StreamPrecommitObservation::Commit
        );
    }
}

#[test]
fn native_anthropic_setup_does_not_hide_an_early_error() {
    let mut gate =
        super::StreamCommitGate::new(super::StreamCommitPolicy::FirstAnthropicSemanticEvent {
            max_bytes: 4096,
            max_wait: std::time::Duration::from_secs(1),
        });
    assert_eq!(gate.observe_provider_bytes(b"event: message_start\ndata: {\"type\":\"message_start\",\"message\":{\"content\":[]}}\n\n"), super::StreamPrecommitObservation::Pending);
    assert_eq!(gate.observe_provider_bytes(b"event: content_block_start\ndata: {\"type\":\"content_block_start\",\"content_block\":{\"type\":\"text\",\"text\":\"\"}}\n\n"), super::StreamPrecommitObservation::Pending);
    assert!(matches!(gate.observe_provider_bytes(b"event: error\ndata: {\"type\":\"error\",\"error\":{\"type\":\"overloaded_error\"}}\n\n"), super::StreamPrecommitObservation::UpstreamError { status_code: 529, .. }));
}
use std::time::Duration;

use super::{
    anthropic_error_status_code, StreamCommitGate, StreamCommitPolicy, StreamCommitState,
    StreamPrecommitObservation,
};

fn native_anthropic_policy() -> StreamCommitPolicy {
    StreamCommitPolicy::FirstAnthropicSemanticEvent {
        max_bytes: 16_384,
        max_wait: Duration::from_millis(750),
    }
}

fn gemini_policy() -> StreamCommitPolicy {
    StreamCommitPolicy::FirstGeminiSemanticEvent {
        max_bytes: 16_384,
        max_wait: Duration::from_millis(750),
    }
}

#[test]
fn policy_selects_bounded_anthropic_gate_only_for_native_same_format_sse() {
    let native = StreamCommitPolicy::for_response(
        true,
        Some("text/event-stream; charset=utf-8"),
        "claude:messages",
        "claude:messages",
        false,
        false,
        false,
    );
    assert!(native.is_native_anthropic());
    assert_eq!(
        native.max_precommit_wait(),
        Some(Duration::from_millis(750))
    );
    assert!(StreamCommitPolicy::for_response(
        true,
        Some("text/event-stream"),
        "openai:chat",
        "claude:messages",
        false,
        false,
        false,
    )
    .requires_bounded_frame_wait());
    assert!(StreamCommitPolicy::for_response(
        true,
        Some("text/event-stream"),
        "claude:messages",
        "claude:messages",
        false,
        true,
        false,
    )
    .requires_bounded_frame_wait());
}

#[test]
fn policy_selects_bounded_gemini_gate_for_event_streams() {
    let policy = StreamCommitPolicy::for_response(
        true,
        Some("text/event-stream"),
        "gemini:generate_content",
        "openai:responses",
        false,
        true,
        false,
    );

    assert!(policy.is_gemini());
    assert!(policy.requires_bounded_frame_wait());
    assert_eq!(
        policy.max_precommit_wait(),
        Some(Duration::from_millis(750))
    );
}

#[test]
fn gemini_gate_commits_on_first_nonempty_thought() {
    let mut gate = StreamCommitGate::new(gemini_policy());
    let thought = b"data: {\"response\":{\"candidates\":[{\"content\":{\"role\":\"model\",\"parts\":[{\"thought\":true,\"text\":\"checking\"}]}}]}}\n\n";

    assert_eq!(
        gate.observe_provider_bytes(thought),
        StreamPrecommitObservation::Commit
    );
    assert_eq!(gate.state(), StreamCommitState::Committed);
}

#[test]
fn gemini_gate_commits_on_function_call_even_with_thought_marker() {
    let mut gate = StreamCommitGate::new(gemini_policy());
    let tool_call = b"data: {\"response\":{\"candidates\":[{\"content\":{\"role\":\"model\",\"parts\":[{\"thought\":true,\"functionCall\":{\"name\":\"validate\",\"args\":{}}}]}}]}}\n\n";

    assert_eq!(
        gate.observe_provider_bytes(tool_call),
        StreamPrecommitObservation::Commit
    );
    assert_eq!(gate.state(), StreamCommitState::Committed);
}

#[test]
fn gemini_gate_rejects_malformed_function_call_before_commit() {
    let mut gate = StreamCommitGate::new(gemini_policy());
    let thought = b"data: {\"response\":{\"candidates\":[{\"content\":{\"role\":\"model\",\"parts\":[{\"thoughtSignature\":\"signature\",\"text\":\"\"}]}}]}}\n\n";
    let malformed = b"data: {\"response\":{\"candidates\":[{\"content\":{\"role\":\"model\",\"parts\":[{\"thoughtSignature\":\"signature\",\"text\":\"\"}]},\"finishReason\":\"MALFORMED_FUNCTION_CALL\",\"finishMessage\":\"Malformed function call: Function call is empty - no input to parse.\"}]}}\n\n";

    assert_eq!(
        gate.observe_provider_bytes(thought),
        StreamPrecommitObservation::Pending
    );
    let StreamPrecommitObservation::UpstreamError {
        status_code,
        body_json,
    } = gate.observe_provider_bytes(malformed)
    else {
        panic!("malformed Gemini function call should fail before stream commit");
    };

    assert_eq!(status_code, 502);
    assert_eq!(body_json["error"]["code"], "MALFORMED_FUNCTION_CALL");
    assert_eq!(
        body_json["error"]["message"],
        "Malformed function call: Function call is empty - no input to parse."
    );
    assert_eq!(gate.state(), StreamCommitState::Terminal);
}

#[test]
fn gemini_gate_detects_malformed_function_call_across_chunk_boundaries() {
    let malformed = b"data: {\"response\":{\"candidates\":[{\"content\":{\"role\":\"model\",\"parts\":[{\"thoughtSignature\":\"signature\",\"text\":\"\"}]},\"finishReason\":\"MALFORMED_FUNCTION_CALL\",\"finishMessage\":\"empty call\"}]}}\r\n\r\n";

    for split in 1..malformed.len() {
        let mut gate = StreamCommitGate::new(gemini_policy());
        let first_observation = gate.observe_provider_bytes(&malformed[..split]);
        if !matches!(
            first_observation,
            StreamPrecommitObservation::UpstreamError {
                status_code: 502,
                ..
            }
        ) {
            assert_eq!(first_observation, StreamPrecommitObservation::Pending);
            assert!(matches!(
                gate.observe_provider_bytes(&malformed[split..]),
                StreamPrecommitObservation::UpstreamError {
                    status_code: 502,
                    ..
                }
            ));
        }
        assert_eq!(gate.state(), StreamCommitState::Terminal);
    }
}

#[test]
fn gate_detects_anthropic_error_across_every_chunk_boundary() {
    let event = b"event: error\r\ndata: {\"type\":\"error\",\"error\":{\"type\":\"overloaded_error\",\"message\":\"busy\"}}\r\n\r\n";
    for split in 1..event.len() {
        let mut gate = StreamCommitGate::new(native_anthropic_policy());
        let first_observation = gate.observe_provider_bytes(&event[..split]);
        if matches!(
            first_observation,
            StreamPrecommitObservation::UpstreamError {
                status_code: 529,
                ..
            }
        ) {
            assert_eq!(event[split - 1], b'\r');
        } else {
            assert_eq!(first_observation, StreamPrecommitObservation::Pending);
            assert!(matches!(
                gate.observe_provider_bytes(&event[split..]),
                StreamPrecommitObservation::UpstreamError {
                    status_code: 529,
                    ..
                }
            ));
        }
        assert_eq!(gate.state(), StreamCommitState::Terminal);
    }
}

#[test]
fn gate_detects_cr_only_and_mixed_line_ending_errors() {
    for event in [
        "event: error\rdata: {\"type\":\"error\",\"error\":{\"type\":\"overloaded_error\"}}\r\r",
        "event: error\r\ndata: {\"type\":\"error\",\"error\":{\"type\":\"overloaded_error\"}}\n\r",
    ] {
        for split in 1..event.len() {
            let mut gate = StreamCommitGate::new(native_anthropic_policy());
            assert_eq!(
                gate.observe_provider_bytes(&event.as_bytes()[..split]),
                StreamPrecommitObservation::Pending,
                "gate committed before complete mixed-line event at split {split}",
            );
            assert!(matches!(
                gate.observe_provider_bytes(&event.as_bytes()[split..]),
                StreamPrecommitObservation::UpstreamError {
                    status_code: 529,
                    ..
                }
            ));
        }
    }
}

#[test]
fn unknown_and_ping_events_do_not_commit_before_anthropic_error() {
    let mut gate = StreamCommitGate::new(native_anthropic_policy());
    assert_eq!(
        gate.observe_provider_bytes(
            b"event: future_event\ndata: {\"type\":\"future_event\",\"value\":1}\n\n"
        ),
        StreamPrecommitObservation::Pending
    );
    assert_eq!(
        gate.observe_provider_bytes(b"event: ping\ndata: {\"type\":\"ping\"}\n\n"),
        StreamPrecommitObservation::Pending
    );
    assert!(matches!(
            gate.observe_provider_bytes(
                b"event: error\ndata: {\"type\":\"error\",\"error\":{\"type\":\"rate_limit_error\"}}\n\n"
            ),
            StreamPrecommitObservation::UpstreamError {
                status_code: 429,
                ..
            }
        ));
}

#[test]
fn first_semantic_event_commits_before_later_error_in_same_chunk() {
    let mut gate = StreamCommitGate::new(native_anthropic_policy());
    let observation = gate.observe_provider_bytes(
            concat!(
                "event: content_block_delta\n",
                "data: {\"type\":\"content_block_delta\",\"delta\":{\"type\":\"text_delta\",\"text\":\"hello\"}}\n\n",
                "event: error\n",
                "data: {\"type\":\"error\",\"error\":{\"type\":\"overloaded_error\"}}\n\n",
            )
            .as_bytes(),
        );

    assert_eq!(observation, StreamPrecommitObservation::Commit);
    assert_eq!(gate.state(), StreamCommitState::Committed);
}

#[test]
fn transport_fragment_count_does_not_commit_an_incomplete_anthropic_error() {
    let policy = StreamCommitPolicy::FirstAnthropicSemanticEvent {
        max_bytes: 1024,
        max_wait: Duration::from_millis(750),
    };
    let mut gate = StreamCommitGate::new(policy);
    let event =
        b"event: error\ndata: {\"type\":\"error\",\"error\":{\"type\":\"overloaded_error\"}}\n\n";
    for byte in &event[..event.len() - 1] {
        assert_eq!(
            gate.observe_provider_bytes(std::slice::from_ref(byte)),
            StreamPrecommitObservation::Pending,
        );
    }
    assert!(matches!(
        gate.observe_provider_bytes(&event[event.len() - 1..]),
        StreamPrecommitObservation::UpstreamError {
            status_code: 529,
            ..
        }
    ));
}

#[test]
fn anthropic_error_status_mapping_matches_messages_api_taxonomy() {
    for (error_type, status_code) in [
        ("invalid_request_error", 400),
        ("authentication_error", 401),
        ("permission_error", 403),
        ("not_found_error", 404),
        ("request_too_large", 413),
        ("rate_limit_error", 429),
        ("overloaded_error", 529),
        ("api_error", 500),
    ] {
        let body = serde_json::json!({
            "type": "error",
            "error": { "type": error_type, "message": "upstream failure" }
        });
        assert_eq!(
            anthropic_error_status_code(&body),
            status_code,
            "unexpected status for {error_type}"
        );
    }
}
