use super::*;

#[tokio::test]
async fn direct_inline_idle_timeout_after_first_chunk_emits_terminal_read_timeout() {
    let message_start = Bytes::from_static(
        b"event: message_start\ndata: {\"type\":\"message_start\",\"message\":{}}\n\n",
    );
    let mut state = direct_anthropic_inline_state("req-inline-idle-timeout", Vec::new());
    state.stream_idle_timeout = Some(Duration::from_millis(5));
    state.upstream = Some(
        futures_util::stream::iter(vec![Ok(message_start.clone())])
            .chain(futures_util::stream::pending())
            .boxed(),
    );
    let (first, state) = state.next_item().await.expect("first chunk should stream");
    assert_eq!(first.expect("first chunk"), message_start);
    let (error, mut state) = tokio::time::timeout(Duration::from_secs(1), state.next_item())
        .await
        .expect("idle timeout should complete")
        .expect("terminal error should stream");
    let error = String::from_utf8(error.expect("terminal error should encode").to_vec()).unwrap();
    assert!(error.starts_with("event: error\n"));
    let failure = state
        .finalizer
        .as_ref()
        .unwrap()
        .terminal_failure()
        .unwrap();
    assert_eq!(failure.error_type, "read_timeout");
    assert_eq!(failure.status_code, 504);
    assert!(
        state.upstream.is_none(),
        "timeout should drop the upstream before settlement"
    );
    discard_direct_test_finalizer(&mut state);
}

#[tokio::test]
async fn direct_inline_idle_timeout_preserves_successful_protocol_completion() {
    for terminal in [
            "data: [DONE]\n\n",
            "event: response.completed\ndata: {\"type\":\"response.completed\",\"response\":{\"status\":\"completed\"}}\n\n",
        ] {
            let mut state = direct_anthropic_inline_state("req-inline-idle-completed", Vec::new());
            state.finalizer.as_mut().unwrap().core_mut().requires_anthropic_message_stop = false;
            state.stream_idle_timeout = Some(Duration::from_millis(5));
            state.upstream = Some(futures_util::stream::iter(vec![Ok(Bytes::from(terminal))])
                .chain(futures_util::stream::pending()).boxed());
            let (first, mut state) = state.next_item().await.expect("terminal chunk should stream");
            assert_eq!(first.unwrap(), Bytes::from(terminal));
            assert!(state.finalizer.as_ref().unwrap().core().client_stream_completion_tracker.successful_completion());
            let item = tokio::time::timeout(Duration::from_secs(1), state.next_upstream_item())
                .await.expect("teardown idle should finish");
            assert!(item.is_none());
            assert!(state.upstream.is_none());
            assert!(state.finalizer.as_ref().unwrap().terminal_failure().is_none(),
                "successful protocol terminal must not become a read timeout");
            discard_direct_test_finalizer(&mut state);
        }
}

#[test]
fn idle_timeout_completion_tracker_does_not_treat_failure_as_success() {
    for terminal in [
        "event: response.failed\ndata: {\"type\":\"response.failed\"}\n\n",
        "event: response.incomplete\ndata: {\"type\":\"response.incomplete\"}\n\n",
        "event: error\ndata: {\"type\":\"error\"}\n\n",
        "event: response.completed\ndata: {\"type\":\"response.failed\"}\n\n",
    ] {
        let mut tracker = ClientVisibleStreamCompletionTracker::default();
        assert!(tracker.observe_chunk(terminal.as_bytes()));
        assert!(!tracker.successful_completion());
    }
}

#[test]
fn detects_client_visible_sse_terminal_events() {
    assert!(stream_chunk_contains_sse_done(b"data: [DONE]\n\n"));
    assert!(stream_chunk_contains_sse_done(
        b"event: message_stop\ndata: {\"type\":\"message_stop\"}\n\n"
    ));
    assert!(stream_chunk_contains_sse_done(
        b"event: response.completed\ndata: {\"type\":\"response.completed\",\"response\":{}}\n\n"
    ));
    assert!(stream_chunk_contains_sse_done(
            b"event: response.failed\ndata: {\"type\":\"response.failed\",\"response\":{\"status\":\"failed\"}}\n\n"
        ));
    assert!(!stream_chunk_contains_sse_done(
        b"event: content_block_delta\ndata: {\"type\":\"content_block_delta\"}\n\n"
    ));
}

#[test]
fn detects_client_visible_sse_terminal_events_across_chunks() {
    let mut tracker = ClientVisibleStreamCompletionTracker::default();
    assert!(!tracker.observe_chunk(b"data: [DO"));
    assert!(!tracker.observe_chunk(b"NE]\n"));
    assert!(tracker.observe_chunk(b"\n"));

    let mut tracker = ClientVisibleStreamCompletionTracker::default();
    assert!(!tracker.observe_chunk(b"event: response.comp"));
    assert!(!tracker.observe_chunk(b"leted\r\n"));
    assert!(
        tracker.observe_chunk(b"data: {\"type\":\"response.completed\",\"response\":{}}\r\n\r\n")
    );
}

#[test]
fn client_visible_terminal_tracker_reports_the_exact_record_boundary() {
    let message_stop = b"event: message_stop\r\ndata: {\"type\":\"message_stop\"}\r\n\r\n";
    let trailing_error =
        b"event: error\ndata: {\"type\":\"error\",\"error\":{\"type\":\"api_error\"}}\n\n";
    let chunk = [message_stop.as_slice(), trailing_error.as_slice()].concat();
    let mut tracker = ClientVisibleStreamCompletionTracker::default();

    assert_eq!(
        tracker.observe_chunk_terminal_end(&chunk),
        Some(message_stop.len())
    );
    assert!(tracker.completed);
}

#[test]
fn anthropic_terminal_tracker_ignores_non_message_stop_terminals() {
    let mut tracker = ClientVisibleStreamCompletionTracker::default();

    assert!(!tracker.observe_anthropic_message_stop(b"data: [DONE]\n\n"));
    assert!(!tracker.observe_anthropic_message_stop(
        b"event: response.completed\ndata: {\"type\":\"response.completed\"}\n\n"
    ));
    assert!(tracker.observe_anthropic_message_stop(
        b"event: message_stop\ndata: {\"type\":\"message_stop\"}\n\n"
    ));
}

#[test]
fn terminal_tracker_caps_multiline_record_and_resumes_after_boundary() {
    let line = b"data: short-payload\r\n";
    let repeated = SSE_TERMINAL_DETECTOR_MAX_RECORD_BYTES / line.len() + 2;
    let oversized_record = line.repeat(repeated);
    let mut tracker = ClientVisibleStreamCompletionTracker::default();

    assert!(!tracker.observe_anthropic_message_stop(&oversized_record));
    assert!(!tracker.observe_anthropic_message_stop(
        b"event: message_stop\r\ndata: {\"type\":\"message_stop\"}\r\n"
    ));
    assert!(!tracker.observe_anthropic_message_stop(b"\r\n"));
    assert!(tracker.observe_anthropic_message_stop(
        b"event: message_stop\r\ndata: {\"type\":\"message_stop\"}\r\n\r\n"
    ));
}

#[test]
fn merge_stream_terminal_summary_prefers_more_complete_observed_usage() {
    let mut runtime_usage = StandardizedUsage::new();
    runtime_usage.output_tokens = 137;
    let mut observed_usage = StandardizedUsage::new();
    observed_usage.input_tokens = 26;
    observed_usage.output_tokens = 137;

    let merged = merge_stream_terminal_summary(
        Some(ExecutionStreamTerminalSummary {
            standardized_usage: Some(runtime_usage),
            model: Some("gpt-5.5".to_string()),
            provider_actual_service_tier: Some("priority".to_string()),
            unknown_event_count: 1,
            ..ExecutionStreamTerminalSummary::default()
        }),
        Some(ExecutionStreamTerminalSummary {
            standardized_usage: Some(observed_usage),
            response_id: Some("resp_123".to_string()),
            provider_actual_service_tier: Some("default".to_string()),
            observed_finish: true,
            unknown_event_count: 2,
            ..ExecutionStreamTerminalSummary::default()
        }),
    )
    .expect("summary should merge");
    let usage = merged
        .standardized_usage
        .expect("merged usage should exist");

    assert_eq!(usage.input_tokens, 26);
    assert_eq!(usage.output_tokens, 137);
    assert_eq!(merged.model.as_deref(), Some("gpt-5.5"));
    assert_eq!(merged.response_id.as_deref(), Some("resp_123"));
    assert_eq!(
        merged.provider_actual_service_tier.as_deref(),
        Some("default")
    );
    assert!(merged.observed_finish);
    assert_eq!(merged.unknown_event_count, 3);
}

#[test]
fn detects_missing_observed_finish_only_without_usage_signal() {
    assert!(stream_terminal_summary_missing_observed_finish(Some(
        &ExecutionStreamTerminalSummary {
            response_id: Some("resp_missing_finish".to_string()),
            model: Some("gpt-5.5".to_string()),
            observed_finish: false,
            ..ExecutionStreamTerminalSummary::default()
        }
    )));

    let mut usage = StandardizedUsage::new();
    usage.output_tokens = 12;
    assert!(!stream_terminal_summary_missing_observed_finish(Some(
        &ExecutionStreamTerminalSummary {
            standardized_usage: Some(usage),
            observed_finish: false,
            ..ExecutionStreamTerminalSummary::default()
        }
    )));
    assert!(!stream_terminal_summary_missing_observed_finish(Some(
        &ExecutionStreamTerminalSummary {
            observed_finish: true,
            ..ExecutionStreamTerminalSummary::default()
        }
    )));
    assert!(!stream_terminal_summary_missing_observed_finish(None));
}

#[test]
fn requires_terminal_event_for_openai_responses_streams() {
    assert!(stream_requires_observed_terminal_event(
        "openai:responses",
        None
    ));
    assert!(stream_requires_observed_terminal_event(
        "openai:responses:compact",
        None
    ));
    assert!(!stream_requires_observed_terminal_event(
        "openai:chat",
        None
    ));
    assert!(stream_requires_observed_terminal_event(
        "openai:chat",
        Some(&json!({
            "provider_stream_event_api_format": "openai:responses"
        }))
    ));
}

#[test]
fn synthesizes_missing_terminal_summary_for_openai_responses_empty_stream() {
    let mut summary = None;
    ensure_stream_terminal_summary_for_missing_observed_finish(&mut summary, true);

    let summary = summary.expect("summary should be synthesized");
    assert!(!summary.observed_finish);
    assert_eq!(
        summary.parser_error.as_deref(),
        Some("execution runtime stream ended before provider terminal event")
    );
    assert!(stream_terminal_summary_missing_observed_finish_with_requirement(Some(&summary), true));
    assert!(stream_terminal_summary_represents_failure_with_requirement(
        Some(&summary),
        true
    ));
}

#[test]
fn terminal_required_stream_fails_even_with_usage_without_finish() {
    let mut usage = StandardizedUsage::new();
    usage.output_tokens = 12;
    let mut summary = Some(ExecutionStreamTerminalSummary {
        standardized_usage: Some(usage),
        observed_finish: false,
        ..ExecutionStreamTerminalSummary::default()
    });

    ensure_stream_terminal_summary_for_missing_observed_finish(&mut summary, true);
    let summary = summary.as_ref().expect("summary should remain present");
    assert!(stream_terminal_summary_missing_observed_finish_with_requirement(Some(summary), true));
    assert!(stream_terminal_summary_represents_failure_with_requirement(
        Some(summary),
        true
    ));
}
