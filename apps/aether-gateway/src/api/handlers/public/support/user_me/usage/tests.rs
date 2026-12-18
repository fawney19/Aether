use std::collections::BTreeMap;

use aether_data_contracts::repository::{
    candidates::{RequestCandidateStatus, StoredRequestCandidate},
    usage::StoredRequestUsageAudit,
};
use serde_json::json;

use super::{
    build_users_me_usage_active_payload, build_users_me_usage_record_payload,
    parse_users_me_usage_ids, parse_users_me_usage_record_filter, users_me_usage_client_is_stream,
    users_me_usage_is_failed, users_me_usage_terminal_candidate_state_override,
    users_me_usage_upstream_is_stream, MAX_USERS_ME_USAGE_IDS, MAX_USERS_ME_USAGE_ID_BYTES,
};

#[test]
fn user_active_usage_ids_are_trimmed_and_deduplicated() {
    let ids = parse_users_me_usage_ids(Some("ids=req-2,%20req-1,req-2"))
        .expect("bounded ids should parse")
        .expect("non-empty ids should be present");

    assert_eq!(ids.into_iter().collect::<Vec<_>>(), vec!["req-1", "req-2"]);
    assert_eq!(
        parse_users_me_usage_ids(Some("other=value")).expect("missing ids should parse"),
        None
    );
}

#[test]
fn user_active_usage_ids_reject_query_amplification() {
    let too_many = (0..=MAX_USERS_ME_USAGE_IDS)
        .map(|index| format!("req-{index}"))
        .collect::<Vec<_>>()
        .join(",");
    assert!(parse_users_me_usage_ids(Some(&format!("ids={too_many}"))).is_err());

    let oversized = "x".repeat(MAX_USERS_ME_USAGE_ID_BYTES + 1);
    assert!(parse_users_me_usage_ids(Some(&format!("ids={oversized}"))).is_err());
}

#[tokio::test]
async fn users_me_usage_attempts_are_counted_before_pagination_and_scoped_to_owner() {
    use super::{personal_usage_page, UsageAuditKeywordSearchQuery};
    use crate::{data::GatewayDataState, AppState};
    use aether_data_runtime::repository::{
        candidates::InMemoryRequestCandidateRepository, usage::InMemoryUsageReadRepository,
    };
    use std::sync::Arc;

    let mut usage = Vec::new();
    let mut attempts = Vec::new();
    for index in 0..=300 {
        let mut item = sample_usage("completed");
        item.id = format!("usage-{index}");
        item.request_id = format!("req-{index}");
        item.created_at_unix_ms = 1_000_000 - index;
        item.request_metadata = Some(json!({ "user_agent": "codex/qa" }));
        item.client_family = None;
        if index == 299 {
            item.provider_name = "unknown".into();
        }
        if index == 7 {
            item.status = "streaming".into();
        }
        if index == 1 {
            item.user_id = Some("other".into());
        }
        if matches!(index, 1 | 7 | 265 | 299) {
            let mut attempt =
                sample_candidate(RequestCandidateStatus::Success, Some(200), Some(45), None);
            attempt.id = format!("retry-{index}");
            attempt.request_id = item.request_id.clone();
            attempt.retry_index = 1;
            attempts.push(attempt);
        }
        usage.push(item);
    }
    let state = AppState::new().unwrap().with_data_state_for_tests(
        GatewayDataState::with_usage_reader_for_tests(Arc::new(InMemoryUsageReadRepository::seed(
            usage,
        )))
        .with_request_candidate_reader(Arc::new(
            InMemoryRequestCandidateRepository::seed(attempts),
        )),
    );
    let filters = parse_users_me_usage_record_filter(Some(
        "status=has_retry&client_family=codex&hide_unknown=true",
    ));
    assert!(filters.hide_unknown);
    let query = UsageAuditKeywordSearchQuery {
        user_id: Some("user-1".into()),
        model: Some("gpt-5".into()),
        keywords: vec!["gpt".into()],
        newest_first: true,
        ..Default::default()
    };
    let (total, rows, flags) = personal_usage_page(&state, query.clone(), &filters, 1, 1)
        .await
        .unwrap();
    assert_eq!(total, 3);
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].id, "usage-265");
    assert!(flags["usage-265"].has_retry);
    assert!(!flags["usage-265"].has_fallback);
    let dashboard = UsageAuditKeywordSearchQuery {
        dashboard_only: true,
        ..query.clone()
    };
    let (total, rows, _) = personal_usage_page(&state, dashboard, &filters, 0, 10)
        .await
        .unwrap();
    assert_eq!(total, 1);
    assert_eq!(rows[0].id, "usage-265");
    let (total, rows, _) = personal_usage_page(&state, query, &filters, 4, 1)
        .await
        .unwrap();
    assert_eq!(total, 3);
    assert!(rows.is_empty());
}

#[test]
fn users_me_usage_transport_statuses_are_disjoint_server_side_filters() {
    let live_websocket = parse_users_me_usage_record_filter(Some(
        "limit=20&api_format=codex%3Alive&status=websocket",
    ));
    assert_eq!(live_websocket.api_format.as_deref(), Some("codex:live"));
    assert_eq!(live_websocket.is_websocket, Some(true));

    let live_without_status = parse_users_me_usage_record_filter(Some("api_format=codex%3Alive"));
    assert_eq!(
        live_without_status.api_format.as_deref(),
        Some("codex:live")
    );
    assert_eq!(live_without_status.is_websocket, None);

    for status in ["websocket", "ws", "WS"] {
        let filter =
            parse_users_me_usage_record_filter(Some(format!("limit=20&status={status}").as_str()));
        assert_eq!(filter.is_websocket, Some(true));
        assert_eq!(filter.is_stream, None);
        assert_eq!(filter.statuses, None);
        assert!(!filter.error_only);
    }

    for (status, expected_stream) in [("stream", true), ("standard", false)] {
        let filter =
            parse_users_me_usage_record_filter(Some(format!("limit=20&status={status}").as_str()));
        assert_eq!(filter.is_stream, Some(expected_stream));
        assert_eq!(filter.is_websocket, Some(false));
        assert_eq!(filter.statuses, None);
        assert!(!filter.error_only);
    }
}

fn sample_usage(status: &str) -> StoredRequestUsageAudit {
    StoredRequestUsageAudit::new(
        "usage-1".to_string(),
        "req-1".to_string(),
        Some("user-1".to_string()),
        Some("api-key-1".to_string()),
        Some("alice".to_string()),
        Some("default".to_string()),
        "OpenAI".to_string(),
        "gpt-5".to_string(),
        None,
        Some("provider-1".to_string()),
        Some("endpoint-1".to_string()),
        Some("provider-key-1".to_string()),
        Some("chat".to_string()),
        Some("openai:chat".to_string()),
        Some("openai".to_string()),
        Some("chat".to_string()),
        Some("openai:chat".to_string()),
        Some("openai".to_string()),
        Some("chat".to_string()),
        false,
        false,
        10,
        20,
        30,
        0.0,
        0.0,
        Some(200),
        None,
        None,
        Some(120),
        None,
        status.to_string(),
        "settled".to_string(),
        100,
        101,
        Some(102),
    )
    .expect("usage should build")
}

fn sample_candidate(
    status: RequestCandidateStatus,
    status_code: Option<i32>,
    latency_ms: Option<i32>,
    error_message: Option<&str>,
) -> StoredRequestCandidate {
    StoredRequestCandidate::new(
        "candidate-1".to_string(),
        "req-1".to_string(),
        Some("user-1".to_string()),
        Some("api-key-1".to_string()),
        Some("alice".to_string()),
        Some("default".to_string()),
        0,
        0,
        Some("provider-1".to_string()),
        Some("endpoint-1".to_string()),
        Some("provider-key-1".to_string()),
        status,
        None,
        false,
        status_code,
        None,
        error_message.map(str::to_string),
        latency_ms,
        None,
        None,
        None,
        1_000,
        Some(1_000),
        Some(10_210),
    )
    .expect("candidate should build")
}

#[test]
fn user_usage_record_payload_rehydrates_cache_creation_total_from_classified_fields() {
    let item = StoredRequestUsageAudit {
        cache_creation_input_tokens: 0,
        cache_creation_ephemeral_5m_input_tokens: 9,
        cache_creation_ephemeral_1h_input_tokens: 11,
        ..sample_usage("completed")
    };

    let payload = build_users_me_usage_record_payload(&item, false, &BTreeMap::new(), false);

    assert_eq!(payload["cache_creation_input_tokens"], 20);
    assert_eq!(payload["cache_creation_ephemeral_5m_input_tokens"], 9);
    assert_eq!(payload["cache_creation_ephemeral_1h_input_tokens"], 11);
}

#[test]
fn user_usage_active_payload_rehydrates_cache_creation_total_from_classified_fields() {
    let item = StoredRequestUsageAudit {
        cache_creation_input_tokens: 0,
        cache_creation_ephemeral_5m_input_tokens: 4,
        cache_creation_ephemeral_1h_input_tokens: 6,
        ..sample_usage("streaming")
    };

    let payload = build_users_me_usage_active_payload(&item);

    assert_eq!(payload["cache_creation_input_tokens"], 10);
    assert_eq!(payload["cache_creation_ephemeral_5m_input_tokens"], 4);
    assert_eq!(payload["cache_creation_ephemeral_1h_input_tokens"], 6);
}

#[test]
fn user_usage_payloads_preserve_routing_group_snapshot_and_precise_display_cost() {
    for (metadata, multiplier, cost, group_name) in [
        (None, 1.0, json!(0.0), serde_json::Value::Null),
        (
            Some(json!({"routing_group_billing_multiplier": 0.0})),
            0.0,
            json!(0.0),
            serde_json::Value::Null,
        ),
        (
            Some(json!({
                "routing_group_billing_multiplier": 2.5,
                "routing_group_id": "group-1",
                "routing_group_name": "请求时的分组",
                "rate_multiplier": 0.5
            })),
            2.5,
            json!(0.000004),
            json!("请求时的分组"),
        ),
        (
            Some(json!({
                "billing_multiplier_snapshot": {"version": 1, "factors": {"routing_group": 2.5, "user_group": 2.0}, "multiplier": 5.0},
                "routing_group_billing_multiplier": 2.5,
                "routing_group_id": "group-1",
                "routing_group_name": "请求时的分组",
                "rate_multiplier": 0.5
            })),
            5.0,
            json!(0.000007),
            json!("请求时的分组"),
        ),
    ] {
        let item = StoredRequestUsageAudit {
            total_cost_usd: 0.00000149,
            actual_total_cost_usd: 0.0000002,
            request_metadata: metadata,
            ..sample_usage("completed")
        };
        let record = build_users_me_usage_record_payload(&item, false, &BTreeMap::new(), false);
        let active = build_users_me_usage_active_payload(&item);
        for payload in [&record, &active] {
            assert_eq!(payload["billing_multiplier"], multiplier);
            assert_eq!(payload["billing_cost"], cost);
            assert_eq!(payload["routing_group_name"], group_name);
            assert_eq!(payload["cost"], 0.000001);
        }
        assert!(record.get("actual_cost").is_none());
        assert!(record.get("rate_multiplier").is_none());
    }
}

#[test]
fn user_usage_payloads_expose_response_model_separately_from_mapping() {
    let item = StoredRequestUsageAudit {
        target_model: Some("provider-mapped-model".to_string()),
        request_metadata: Some(json!({
            "provider_response_model": "gpt-5.1"
        })),
        ..sample_usage("completed")
    };

    let record = build_users_me_usage_record_payload(&item, false, &BTreeMap::new(), false);
    let active = build_users_me_usage_active_payload(&item);

    for payload in [&record, &active] {
        assert_eq!(payload["target_model"], "provider-mapped-model");
        assert_eq!(payload["response_model"], "gpt-5.1");
    }
}

#[test]
fn user_usage_payloads_project_end_to_end_timings_from_metadata() {
    let item = StoredRequestUsageAudit {
        response_time_ms: Some(626),
        first_byte_time_ms: Some(120),
        request_metadata: Some(json!({
            "end_to_end_time_ms": 10_626,
            "end_to_end_first_byte_time_ms": 10_120,
        })),
        ..sample_usage("completed")
    };

    let record = build_users_me_usage_record_payload(&item, false, &BTreeMap::new(), false);
    let active = build_users_me_usage_active_payload(&item);

    for payload in [&record, &active] {
        assert_eq!(payload["response_time_ms"], 626);
        assert_eq!(payload["first_byte_time_ms"], 120);
        assert_eq!(payload["end_to_end_time_ms"], 10_626);
        assert_eq!(payload["end_to_end_first_byte_time_ms"], 10_120);
    }
}

#[test]
fn user_usage_payloads_expose_requested_and_provider_reasoning_mapping() {
    let item = StoredRequestUsageAudit {
        request_body: Some(json!({
            "reasoning": { "effort": "xhigh" }
        })),
        provider_request_body: Some(json!({
            "reasoning": { "effort": "max" }
        })),
        ..sample_usage("completed")
    };

    let record = build_users_me_usage_record_payload(&item, false, &BTreeMap::new(), false);
    let active = build_users_me_usage_active_payload(&item);

    assert_eq!(record["requested_reasoning_effort"], "xhigh");
    assert_eq!(active["requested_reasoning_effort"], "xhigh");
    assert_eq!(record["reasoning_effort"], "max");
    assert_eq!(active["reasoning_effort"], "max");
}

#[test]
fn user_usage_payloads_expose_gemini_thinking_config_reasoning_mapping() {
    let item = StoredRequestUsageAudit {
        request_body: Some(json!({
            "generationConfig": {
                "thinkingConfig": { "includeThoughts": true, "thinkingLevel": "HIGH" }
            }
        })),
        provider_request_body: Some(json!({
            "generationConfig": { "thinkingConfig": { "thinkingBudget": 8192 } }
        })),
        ..sample_usage("completed")
    };

    let record = build_users_me_usage_record_payload(&item, false, &BTreeMap::new(), false);
    let active = build_users_me_usage_active_payload(&item);

    assert_eq!(record["requested_reasoning_effort"], "high");
    assert_eq!(active["requested_reasoning_effort"], "high");
    assert_eq!(record["reasoning_effort"], "xhigh");
    assert_eq!(active["reasoning_effort"], "xhigh");
}

#[test]
fn user_usage_payloads_expose_websocket_transport() {
    let item = StoredRequestUsageAudit {
        request_metadata: Some(json!({
            "websocket_mode": true,
            "websocket_transport": "responses",
            "usage_available": false,
            "usage_pricing_available": false,
            "realtime_session": {
                "input_audio_tokens": 7,
                "output_audio_tokens": 3,
            },
        })),
        ..sample_usage("completed")
    };

    let record = build_users_me_usage_record_payload(&item, false, &BTreeMap::new(), false);
    let active = build_users_me_usage_active_payload(&item);

    assert_eq!(record["is_websocket"], true);
    assert_eq!(active["is_websocket"], true);
    assert_eq!(record["websocket_transport"], "responses");
    assert_eq!(active["websocket_transport"], "responses");
    assert_eq!(record["usage_available"], false);
    assert_eq!(active["usage_available"], false);
    assert_eq!(record["usage_pricing_available"], false);
    assert_eq!(active["usage_pricing_available"], false);
    assert_eq!(record["input_audio_tokens"], 7);
    assert_eq!(active["input_audio_tokens"], 7);
    assert_eq!(record["output_audio_tokens"], 3);
    assert_eq!(active["output_audio_tokens"], 3);
}

#[test]
fn user_usage_active_override_uses_terminal_candidate_latency() {
    let mut candidate = sample_candidate(
        RequestCandidateStatus::Success,
        Some(200),
        Some(9_210),
        None,
    );
    candidate.error_message = Some("private upstream diagnostic".to_string());
    candidate.extra_data = Some(json!({
        "upstream_response": {"body": {"error": {"message": "private upstream diagnostic"}}}
    }));

    let payload = users_me_usage_terminal_candidate_state_override(&[candidate]).expect("override");

    assert_eq!(payload["status"], "completed");
    assert_eq!(payload["response_time_ms"], 9_210);
    assert_eq!(payload["status_code"], 200);
    assert!(!payload.to_string().contains("private upstream diagnostic"));
    assert_eq!(
        payload["response_time_updated_at"],
        "1970-01-01T00:00:10.210+00:00"
    );
}

#[test]
fn user_usage_active_override_ignores_terminal_candidate_when_newer_attempt_is_live() {
    let failed = sample_candidate(
        RequestCandidateStatus::Failed,
        Some(503),
        Some(1_000),
        Some("first attempt failed"),
    );
    let mut streaming = sample_candidate(RequestCandidateStatus::Streaming, None, None, None);
    streaming.candidate_index = 1;
    streaming.started_at_unix_ms = Some(10_500);
    streaming.finished_at_unix_ms = None;

    let payload = users_me_usage_terminal_candidate_state_override(&[failed, streaming]);

    assert!(payload.is_none());
}

#[test]
fn user_usage_payload_keeps_claude_effective_input_when_cache_read_is_large() {
    let item = StoredRequestUsageAudit {
        provider_name: "Claude".to_string(),
        model: "claude-sonnet-4-5".to_string(),
        api_format: Some("claude:messages".to_string()),
        api_family: Some("claude".to_string()),
        endpoint_api_format: Some("claude:messages".to_string()),
        provider_api_family: Some("claude".to_string()),
        input_tokens: 4941,
        output_tokens: 973,
        total_tokens: 59474,
        cache_creation_input_tokens: 687,
        cache_read_input_tokens: 52873,
        ..sample_usage("completed")
    };

    let payload = build_users_me_usage_record_payload(&item, false, &BTreeMap::new(), false);

    assert_eq!(payload["input_tokens"], 4941);
    assert_eq!(payload["effective_input_tokens"], 4941);
    assert_eq!(payload["cache_creation_input_tokens"], 687);
    assert_eq!(payload["cache_read_input_tokens"], 52873);
}

#[test]
fn user_usage_active_pending_with_failure_signal_is_not_active() {
    let item = StoredRequestUsageAudit {
        status_code: Some(503),
        error_message: Some("upstream failed".to_string()),
        ..sample_usage("pending")
    };

    assert!(users_me_usage_is_failed(&item));
}

#[test]
fn user_usage_payload_does_not_return_historical_raw_error_text() {
    let item = StoredRequestUsageAudit {
        status_code: Some(401),
        error_message: Some(
            "upstream said Authorization: Bearer live-secret at https://api.example?key=secret"
                .to_string(),
        ),
        error_category: Some("authentication_error".to_string()),
        ..sample_usage("failed")
    };

    let record = build_users_me_usage_record_payload(&item, false, &BTreeMap::new(), false);
    let active = build_users_me_usage_active_payload(&item);
    assert_eq!(record["error_message"], "authentication_error");
    assert_eq!(active["error_message"], "authentication_error");
    assert!(!record.to_string().contains("live-secret"));
    assert!(!active.to_string().contains("live-secret"));
}

#[test]
fn user_usage_payloads_include_symmetric_stream_fields() {
    let item = StoredRequestUsageAudit {
        is_stream: true,
        request_metadata: Some(json!({
            "client_requested_stream": false
        })),
        ..sample_usage("completed")
    };

    assert!(!users_me_usage_client_is_stream(&item));

    let record_payload = build_users_me_usage_record_payload(&item, false, &BTreeMap::new(), false);
    assert_eq!(record_payload["is_stream"], true);
    assert_eq!(record_payload["upstream_is_stream"], true);
    assert_eq!(record_payload["client_requested_stream"], false);
    assert_eq!(record_payload["client_is_stream"], false);

    let active_payload = build_users_me_usage_active_payload(&item);
    assert_eq!(active_payload["is_stream"], true);
    assert_eq!(active_payload["upstream_is_stream"], true);
    assert_eq!(active_payload["client_requested_stream"], false);
    assert_eq!(active_payload["client_is_stream"], false);
}

#[test]
fn user_usage_payload_infers_client_family_from_user_agent() {
    let item = StoredRequestUsageAudit {
        request_metadata: Some(json!({
            "client_ip": "192.168.0.28",
            "user_agent": "codex_vscode/0.131.0-alpha.9 (Windows 10.0.26200; x86_64)"
        })),
        ..sample_usage("completed")
    };

    let record_payload = build_users_me_usage_record_payload(&item, false, &BTreeMap::new(), false);
    let active_payload = build_users_me_usage_active_payload(&item);

    assert_eq!(record_payload["client_family"], "codex_vscode");
    assert_eq!(record_payload["client_ip"], "192.168.0.28");
    assert_eq!(active_payload["client_family"], "codex_vscode");
    assert_eq!(active_payload["client_ip"], "192.168.0.28");
}

#[test]
fn user_usage_payload_labels_openai_js_user_agent_as_sdk() {
    let item = StoredRequestUsageAudit {
        request_metadata: Some(json!({
            "user_agent": "OpenAI/JS 6.34.0"
        })),
        ..sample_usage("completed")
    };

    let record_payload = build_users_me_usage_record_payload(&item, false, &BTreeMap::new(), false);

    assert_eq!(record_payload["client_family"], "openai_js_sdk");
}

#[test]
fn user_usage_stream_inference_falls_back_to_request_body_stream_flag() {
    let item = StoredRequestUsageAudit {
        is_stream: true,
        request_body: Some(json!({
            "model": "gpt-5.4",
            "stream": false
        })),
        ..sample_usage("completed")
    };

    assert!(!users_me_usage_client_is_stream(&item));

    let record_payload = build_users_me_usage_record_payload(&item, false, &BTreeMap::new(), false);
    assert_eq!(record_payload["is_stream"], true);
    assert_eq!(record_payload["upstream_is_stream"], true);
    assert_eq!(record_payload["client_requested_stream"], false);
    assert_eq!(record_payload["client_is_stream"], false);
}

#[test]
fn user_usage_stream_defaults_to_non_stream_for_openai_responses_request_body_without_flag() {
    let item = StoredRequestUsageAudit {
        is_stream: true,
        api_format: Some("openai:responses".to_string()),
        request_body: Some(json!({
            "model": "gpt-5.4",
            "input": [{"role": "user", "content": "hi"}],
            "store": false
        })),
        ..sample_usage("completed")
    };

    assert!(!users_me_usage_client_is_stream(&item));

    let record_payload = build_users_me_usage_record_payload(&item, false, &BTreeMap::new(), false);
    assert_eq!(record_payload["is_stream"], true);
    assert_eq!(record_payload["upstream_is_stream"], true);
    assert_eq!(record_payload["client_requested_stream"], false);
    assert_eq!(record_payload["client_is_stream"], false);

    let active_payload = build_users_me_usage_active_payload(&item);
    assert_eq!(active_payload["is_stream"], true);
    assert_eq!(active_payload["upstream_is_stream"], true);
    assert_eq!(active_payload["client_requested_stream"], false);
    assert_eq!(active_payload["client_is_stream"], false);
}

#[test]
fn user_usage_stream_defaults_to_non_stream_for_openai_search() {
    let item = StoredRequestUsageAudit {
        is_stream: false,
        api_format: Some("openai:search".to_string()),
        request_body: Some(json!({
            "id": "session-search-1",
            "model": "gpt-5.6-sol",
            "input": "current documentation"
        })),
        ..sample_usage("completed")
    };

    assert!(!users_me_usage_client_is_stream(&item));

    let record_payload = build_users_me_usage_record_payload(&item, false, &BTreeMap::new(), false);
    assert_eq!(record_payload["client_requested_stream"], false);
    assert_eq!(record_payload["client_is_stream"], false);
}

#[test]
fn user_usage_upstream_stream_prefers_request_metadata_flag() {
    let item = StoredRequestUsageAudit {
        is_stream: false,
        request_metadata: Some(json!({
            "client_requested_stream": false,
            "upstream_is_stream": true
        })),
        ..sample_usage("completed")
    };

    let record_payload = build_users_me_usage_record_payload(&item, false, &BTreeMap::new(), false);
    assert_eq!(record_payload["is_stream"], false);
    assert_eq!(record_payload["upstream_is_stream"], true);
    assert_eq!(record_payload["client_requested_stream"], false);
    assert_eq!(record_payload["client_is_stream"], false);

    let active_payload = build_users_me_usage_active_payload(&item);
    assert_eq!(active_payload["is_stream"], false);
    assert_eq!(active_payload["upstream_is_stream"], true);
    assert_eq!(active_payload["client_requested_stream"], false);
    assert_eq!(active_payload["client_is_stream"], false);
}

#[test]
fn user_usage_stream_modes_fall_back_to_captured_response_bodies_when_request_metadata_is_missing()
{
    let item = StoredRequestUsageAudit {
        is_stream: true,
        response_body: Some(json!({
            "chunks": [
                {"type": "response.created"},
                {"type": "response.output_text.delta", "delta": "Hello"}
            ],
            "metadata": {
                "stream": true,
                "stored_chunks": 2,
                "total_chunks": 2
            }
        })),
        client_response_body: Some(json!({
            "id": "resp-1",
            "object": "response",
            "status": "completed",
            "output": []
        })),
        ..sample_usage("completed")
    };

    assert!(!users_me_usage_client_is_stream(&item));
    assert!(users_me_usage_upstream_is_stream(&item));

    let record_payload = build_users_me_usage_record_payload(&item, false, &BTreeMap::new(), false);
    assert_eq!(record_payload["is_stream"], true);
    assert_eq!(record_payload["upstream_is_stream"], true);
    assert_eq!(record_payload["client_requested_stream"], false);
    assert_eq!(record_payload["client_is_stream"], false);

    let active_payload = build_users_me_usage_active_payload(&item);
    assert_eq!(active_payload["is_stream"], true);
    assert_eq!(active_payload["upstream_is_stream"], true);
    assert_eq!(active_payload["client_requested_stream"], false);
    assert_eq!(active_payload["client_is_stream"], false);
}

#[test]
fn user_usage_stream_modes_fall_back_to_captured_response_headers_when_bodies_are_detached() {
    let item = StoredRequestUsageAudit {
        is_stream: true,
        response_headers: Some(json!({
            "content-type": "text/event-stream; charset=utf-8"
        })),
        client_response_headers: Some(json!({
            "content-type": "application/json"
        })),
        response_body_ref: Some("usage://request/req-1/response_body".to_string()),
        client_response_body_ref: Some("usage://request/req-1/client_response_body".to_string()),
        request_metadata: Some(json!({"chat_pii_redaction": true})),
        ..sample_usage("completed")
    };

    assert!(!users_me_usage_client_is_stream(&item));
    assert!(users_me_usage_upstream_is_stream(&item));

    let record_payload = build_users_me_usage_record_payload(&item, false, &BTreeMap::new(), false);
    assert_eq!(record_payload["is_stream"], true);
    assert_eq!(record_payload["upstream_is_stream"], true);
    assert_eq!(record_payload["client_requested_stream"], false);
    assert_eq!(record_payload["client_is_stream"], false);

    let active_payload = build_users_me_usage_active_payload(&item);
    assert_eq!(active_payload["is_stream"], true);
    assert_eq!(active_payload["upstream_is_stream"], true);
    assert_eq!(active_payload["client_requested_stream"], false);
    assert_eq!(active_payload["client_is_stream"], false);
    assert_eq!(record_payload["chat_pii_redaction"], true);
    assert_eq!(active_payload["chat_pii_redaction"], true);
}
