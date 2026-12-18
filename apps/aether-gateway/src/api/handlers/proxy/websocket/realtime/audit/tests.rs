use std::collections::BTreeMap;

use aether_contracts::{ExecutionTimeouts, RequestBody};

use super::*;

fn sample_plan() -> ExecutionPlan {
    ExecutionPlan {
        target: Default::default(),
        request_id: "realtime-request".to_string(),
        candidate_id: Some("candidate-realtime".to_string()),
        provider_name: Some("OpenAI".to_string()),
        provider_id: "provider-realtime".to_string(),
        endpoint_id: "endpoint-realtime".to_string(),
        key_id: "key-realtime".to_string(),
        method: "GET".to_string(),
        url: "wss://example.test/v1/realtime?model=gpt-realtime".to_string(),
        headers: BTreeMap::new(),
        content_type: None,
        content_encoding: None,
        body: RequestBody {
            json_body: None,
            body_bytes_b64: None,
            body_ref: None,
        },
        stream: true,
        client_api_format: "openai:realtime".to_string(),
        provider_api_format: "openai:realtime".to_string(),
        model_name: Some("gpt-realtime".to_string()),
        proxy: None,
        transport_profile: None,
        timeouts: Some(ExecutionTimeouts::default()),
    }
}

fn terminal(usage: RealtimeUsageTotals) -> RealtimeSessionTerminal {
    RealtimeSessionTerminal {
        disposition: RealtimeSessionDisposition::Completed,
        status_code: 200,
        termination: "client_close_frame",
        elapsed_ms: 1500,
        first_upstream_frame_ms: Some(30),
        client_frames: 4,
        client_bytes: 600,
        upstream_frames: 8,
        upstream_bytes: 1200,
        usage,
    }
}

#[test]
fn response_done_usage_becomes_authoritative_session_usage() {
    let event = RealtimeSessionAudit::new(
        &sample_plan(),
        Some(&json!({"user_id": "user-1", "api_key_id": "api-key-1"})),
    )
    .build_terminal_event(terminal(RealtimeUsageTotals {
        responses: 2,
        input_tokens: 120,
        output_tokens: 40,
        total_tokens: 160,
        cached_input_tokens: 30,
        input_audio_tokens: 20,
        output_audio_tokens: 10,
    }));

    assert_eq!(event.event_type, UsageEventType::Completed);
    assert_eq!(event.data.input_tokens, Some(120));
    assert_eq!(event.data.output_tokens, Some(40));
    assert_eq!(event.data.total_tokens, Some(160));
    assert_eq!(event.data.cache_read_input_tokens, Some(30));
    let metadata = event.data.request_metadata.expect("metadata");
    assert_eq!(metadata[USAGE_AVAILABLE_METADATA_KEY], true);
    assert_eq!(metadata[USAGE_PRICING_AVAILABLE_METADATA_KEY], false);
    assert_eq!(metadata[WEBSOCKET_MODE_METADATA_KEY], true);
    assert_eq!(
        metadata[WEBSOCKET_TRANSPORT_METADATA_KEY],
        REALTIME_WEBSOCKET_TRANSPORT
    );
    assert_eq!(
        metadata[REALTIME_SESSION_METADATA_KEY]["usage_state"],
        "authoritative"
    );
    assert_eq!(
        metadata[REALTIME_SESSION_METADATA_KEY]["pricing_state"],
        "unsupported_audio_breakdown"
    );
    assert_eq!(
        metadata[REALTIME_SESSION_METADATA_KEY]["input_audio_tokens"],
        20
    );
    assert_eq!(
        metadata[REALTIME_SESSION_METADATA_KEY]["usage_scope"],
        "response_done"
    );
    assert_eq!(
        metadata[REALTIME_SESSION_METADATA_KEY]["input_transcription_usage_included"],
        false
    );
}

#[test]
fn missing_response_done_usage_is_visible_but_unmetered() {
    let event = RealtimeSessionAudit::new(&sample_plan(), None)
        .build_terminal_event(terminal(RealtimeUsageTotals::default()));

    assert_eq!(event.data.input_tokens, None);
    assert_eq!(event.data.output_tokens, None);
    assert_eq!(event.data.total_tokens, None);
    assert_eq!(event.data.total_cost_usd, None);
    let metadata = event.data.request_metadata.expect("metadata");
    assert_eq!(metadata[USAGE_AVAILABLE_METADATA_KEY], false);
    assert_eq!(metadata[USAGE_PRICING_AVAILABLE_METADATA_KEY], false);
    assert_eq!(
        metadata[REALTIME_SESSION_METADATA_KEY]["usage_state"],
        "unavailable"
    );
    assert_eq!(
        metadata[REALTIME_SESSION_METADATA_KEY]["pricing_state"],
        "usage_unavailable"
    );
}

#[test]
fn text_only_response_done_usage_remains_priceable() {
    let event = RealtimeSessionAudit::new(&sample_plan(), None).build_terminal_event(terminal(
        RealtimeUsageTotals {
            responses: 1,
            input_tokens: 12,
            output_tokens: 4,
            total_tokens: 16,
            cached_input_tokens: 2,
            input_audio_tokens: 0,
            output_audio_tokens: 0,
        },
    ));

    let metadata = event.data.request_metadata.expect("metadata");
    assert_eq!(metadata[USAGE_AVAILABLE_METADATA_KEY], true);
    assert_eq!(metadata[USAGE_PRICING_AVAILABLE_METADATA_KEY], true);
    assert_eq!(
        metadata[REALTIME_SESSION_METADATA_KEY]["pricing_state"],
        "compatible_text_usage"
    );
}

#[test]
fn failed_session_preserves_authoritative_usage_without_becoming_billable() {
    let mut failed = terminal(RealtimeUsageTotals {
        responses: 1,
        input_tokens: 18,
        output_tokens: 3,
        total_tokens: 21,
        cached_input_tokens: 4,
        input_audio_tokens: 7,
        output_audio_tokens: 0,
    });
    failed.disposition = RealtimeSessionDisposition::Failed;
    failed.status_code = 502;
    failed.termination = "upstream_read_failed";

    let event = RealtimeSessionAudit::new(&sample_plan(), None).build_terminal_event(failed);

    assert_eq!(event.event_type, UsageEventType::Failed);
    assert_eq!(event.data.input_tokens, Some(18));
    assert_eq!(event.data.total_tokens, Some(21));
    assert_eq!(
        event.data.error_category.as_deref(),
        Some("transport_error")
    );
    let metadata = event.data.request_metadata.expect("metadata");
    assert_eq!(metadata[USAGE_AVAILABLE_METADATA_KEY], true);
    assert_eq!(metadata[USAGE_PRICING_AVAILABLE_METADATA_KEY], false);
    assert_eq!(metadata[REALTIME_SESSION_METADATA_KEY]["state"], "failed");
}

#[test]
fn failed_session_without_response_usage_is_explicitly_unavailable() {
    let mut failed = terminal(RealtimeUsageTotals::default());
    failed.disposition = RealtimeSessionDisposition::Failed;
    failed.status_code = 502;
    failed.termination = "upstream_closed";

    let event = RealtimeSessionAudit::new(&sample_plan(), None).build_terminal_event(failed);

    assert_eq!(event.event_type, UsageEventType::Failed);
    assert_eq!(event.data.input_tokens, None);
    assert_eq!(event.data.total_tokens, None);
    let metadata = event.data.request_metadata.expect("metadata");
    assert_eq!(metadata[USAGE_AVAILABLE_METADATA_KEY], false);
    assert_eq!(metadata[USAGE_PRICING_AVAILABLE_METADATA_KEY], false);
}
