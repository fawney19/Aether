use super::*;

#[derive(Debug, Clone, Copy)]
struct MockUpstream {
    frames: &'static [UpstreamFrameKind],
    cursor: usize,
}

impl MockUpstream {
    const fn new(frames: &'static [UpstreamFrameKind]) -> Self {
        Self { frames, cursor: 0 }
    }

    fn next(&mut self) -> Option<UpstreamFrameKind> {
        let frame = self.frames.get(self.cursor).copied()?;
        self.cursor += 1;
        Some(frame)
    }
}

#[test]
fn mock_upstream_terminal_event_finalizes_without_waiting_for_an_extra_frame() {
    let mut upstream = MockUpstream::new(&[
        UpstreamFrameKind::Started,
        UpstreamFrameKind::Other,
        UpstreamFrameKind::Terminal,
    ]);

    assert_eq!(
        classify_upstream_frame(upstream.next().unwrap()),
        UpstreamFrameAction::Continue
    );
    assert_eq!(
        classify_upstream_frame(upstream.next().unwrap()),
        UpstreamFrameAction::Continue
    );
    assert_eq!(
        classify_upstream_frame(upstream.next().unwrap()),
        UpstreamFrameAction::FinalizeTurn
    );
    assert_eq!(upstream.next(), None);
}

#[test]
fn mock_upstream_quota_429_attempts_one_transparent_retry_then_can_close() {
    let first = classify_quota_relay(QuotaRelayFacts {
        drain_ready: true,
        retry_current_turn: true,
        transparent_retry_failed: false,
        usage_limit_error: true,
        upstream_closed: false,
    });
    assert_eq!(first, QuotaRelayAction::AttemptTransparentRetry);

    // A failed transparent retry must not loop forever.  Once the adapter
    // no longer permits replay, the terminal quota event is forwarded and
    // the exhausted upstream is detached.
    let after_retry_failure = classify_quota_relay(QuotaRelayFacts {
        drain_ready: true,
        retry_current_turn: false,
        transparent_retry_failed: true,
        usage_limit_error: true,
        upstream_closed: true,
    });
    assert_eq!(after_retry_failure, QuotaRelayAction::ForwardQuotaAndDetach);
}

#[test]
fn quota_error_is_forwarded_after_transparent_retry_is_unavailable() {
    assert_eq!(
        classify_quota_relay(QuotaRelayFacts {
            drain_ready: true,
            retry_current_turn: false,
            transparent_retry_failed: false,
            usage_limit_error: true,
            upstream_closed: false,
        }),
        QuotaRelayAction::ForwardQuotaAndDetach
    );
}

#[test]
fn connection_admission_loss_is_retryable_and_invalid_json_is_terminal() {
    assert_eq!(
        fatal_relay_policy(FatalRelaySignal::ConnectionAdmissionLost),
        FatalRelayPolicy {
            status_code: 503,
            close_code: 1013,
            error_code: "gateway_connection_admission_lost",
            client_message: "Gateway capacity lease was lost; reconnect to continue",
            close_reason: "connection_admission_lost",
        }
    );
    assert_eq!(
        fatal_relay_policy(FatalRelaySignal::InvalidUpstreamText),
        FatalRelayPolicy {
            status_code: 502,
            close_code: 1011,
            error_code: "responses_websocket_invalid_upstream_event",
            client_message: "Provider returned an invalid WebSocket event",
            close_reason: "invalid_upstream_event",
        }
    );
}

#[test]
fn invalid_json_never_maps_to_a_waiting_state() {
    let mut upstream = MockUpstream::new(&[UpstreamFrameKind::InvalidText]);
    let action = classify_upstream_frame(upstream.next().unwrap());
    assert_eq!(action, UpstreamFrameAction::FinalizeAndClose);
    assert_eq!(upstream.next(), None);
}

#[test]
fn unexpected_named_lane_is_a_terminal_provider_protocol_error() {
    assert_eq!(
        fatal_relay_policy(FatalRelaySignal::UnexpectedUpstreamStreamId),
        FatalRelayPolicy {
            status_code: 502,
            close_code: 1011,
            error_code: "responses_websocket_unexpected_upstream_stream_id",
            client_message: "Provider returned a named-lane event on a default-lane connection",
            close_reason: "unexpected_upstream_stream_id",
        }
    );
}

#[test]
fn quota_snapshot_without_definitive_error_does_not_trigger_retry() {
    assert_eq!(
        classify_quota_relay(QuotaRelayFacts {
            drain_ready: true,
            retry_current_turn: true,
            transparent_retry_failed: false,
            usage_limit_error: false,
            upstream_closed: false,
        }),
        QuotaRelayAction::None
    );

    assert_eq!(
        classify_quota_relay(QuotaRelayFacts {
            drain_ready: true,
            retry_current_turn: false,
            transparent_retry_failed: true,
            usage_limit_error: false,
            upstream_closed: true,
        }),
        QuotaRelayAction::ForwardQuotaAndDetach
    );
}
