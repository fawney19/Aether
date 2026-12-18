use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use aether_contracts::ExecutionTimeouts;
use aether_data_contracts::repository::candidates::RequestCandidateStatus;
use serde_json::json;

use super::super::observation::ResponsesStructuredTerminalObserver;

use super::super::frame::ParsedResponsesWebSocketFrame;
use super::super::settlement::{
    attempt_facts_for_outcome, settle_signal_for_client_delivery_failure,
};
use super::{
    attach_client_delivery_to_report_context, attach_plan_usage_reservation_deferred,
    attach_plan_usage_reservation_token, prepare_websocket_report_context,
    provider_terminal_outcome, release_then_record_responses_websocket_admission_failure,
    resolve_responses_websocket_turn_timeouts, responses_websocket_admission_failure_update,
    websocket_event_as_sse_line, ResponsesWebSocketTurnDeadline, ResponsesWebSocketTurnOutcome,
    ResponsesWebSocketTurnTimeoutPhase,
};
use crate::execution::runtime::attempt_lifecycle::{
    classify_attempt_settlement, AttemptBilling, AttemptCandidateError, AttemptCandidateStatus,
    AttemptClientDelivery, AttemptProviderEffect, AttemptSettlementInputs,
};
use crate::GatewayError;

#[test]
fn server_plan_usage_reservation_token_overrides_seed_value() {
    let context = attach_plan_usage_reservation_token(
        Some(json!({
            "candidate_index": 2,
            "plan_usage_reservation_token": "client-controlled-token"
        })),
        "server-reservation-token",
    )
    .expect("reservation context");

    assert_eq!(context["candidate_index"], 2);
    assert_eq!(
        context["plan_usage_reservation_token"],
        "server-reservation-token"
    );
    assert_eq!(context["plan_usage_reservation_deferred"], false);
}

#[test]
fn gateway_can_defer_a_server_owned_reservation_after_transport_handoff() {
    let context = attach_plan_usage_reservation_deferred(Some(json!({
        "plan_usage_reservation_token": "server-reservation-token",
        "plan_usage_reservation_deferred": false
    })))
    .expect("reservation context");

    assert_eq!(context["plan_usage_reservation_deferred"], true);
}

#[tokio::test]
async fn admission_failure_releases_pool_lease_before_recording_candidate_terminal() {
    let phase = Arc::new(AtomicU8::new(0));
    let release_phase = Arc::clone(&phase);
    let record_phase = Arc::clone(&phase);

    release_then_record_responses_websocket_admission_failure(
        async move {
            assert_eq!(release_phase.swap(1, Ordering::SeqCst), 0);
        },
        async move {
            assert_eq!(record_phase.swap(2, Ordering::SeqCst), 1);
        },
    )
    .await;

    assert_eq!(phase.load(Ordering::SeqCst), 2);
}

#[test]
fn admission_timeout_terminalizes_the_seeded_candidate() {
    let update = responses_websocket_admission_failure_update(
        1_000,
        1_025,
        &GatewayError::AdmissionTimeout {
            trace_id: "turn-1".to_string(),
            gate: "gateway_upstream_execution",
            queue_budget_ms: 25,
        },
    );

    assert_eq!(update.status, RequestCandidateStatus::Failed);
    assert_eq!(update.status_code, Some(429));
    assert_eq!(
        update.error_type.as_deref(),
        Some("gateway_admission_timeout")
    );
    assert_eq!(
        update.error_message.as_deref(),
        Some("gateway admission gate gateway_upstream_execution timed out after 25ms")
    );
    assert_eq!(update.latency_ms, Some(25));
    assert_eq!(update.started_at_unix_ms, Some(1_000));
    assert_eq!(update.finished_at_unix_ms, Some(1_025));
}

#[test]
fn non_timeout_admission_failure_still_terminalizes_the_seeded_candidate() {
    let update = responses_websocket_admission_failure_update(
        50,
        40,
        &GatewayError::Internal("admission gate closed".to_string()),
    );

    assert_eq!(update.status, RequestCandidateStatus::Failed);
    assert_eq!(update.status_code, Some(500));
    assert_eq!(
        update.error_type.as_deref(),
        Some("gateway_admission_failed")
    );
    assert_eq!(update.latency_ms, Some(0));
    assert_eq!(update.started_at_unix_ms, Some(50));
    assert_eq!(update.finished_at_unix_ms, Some(40));
}

#[test]
fn followup_context_uses_a_fresh_request_and_candidate() {
    let context = prepare_websocket_report_context(
        Some(json!({
            "request_id":"connection",
            "candidate_id":"candidate",
            "candidate_index": 0,
            "pool_key_lease_key": "lease",
            "original_request_body":{"model":"public"}
        })),
        "turn-2",
        false,
        &json!({"type":"response.create","model":"public"}),
        &json!({"type":"response.create","model":"provider-public"}),
        "connection",
        2,
        "logical-turn-2",
        1,
    );
    assert_eq!(context["request_id"], "turn-2");
    assert!(context.get("candidate_id").is_none());
    assert!(context.get("candidate_index").is_none());
    assert!(context.get("pool_key_lease_key").is_none());
    assert_eq!(context["original_request_body"]["type"], "response.create");
    assert_eq!(context["model"], "public");
    assert_eq!(context["mapped_model"], "provider-public");
    assert_eq!(context["websocket_mode"], true);
    assert_eq!(context["websocket_transport"], "responses");
    assert_eq!(context["websocket_logical_turn_id"], "logical-turn-2");
    assert_eq!(context["websocket_turn_attempt"], 1);
}

#[test]
fn replanned_context_keeps_selected_candidate_and_records_the_new_client_model() {
    let context = prepare_websocket_report_context(
        Some(json!({
            "request_id": "prewarm",
            "candidate_id": "terra-candidate",
            "original_request_body": {"model": "gpt-5.6-sol", "generate": false}
        })),
        "turn-2",
        true,
        &json!({
            "type": "response.create",
            "model": "gpt-5.6-terra",
            "input": "hello"
        }),
        &json!({
            "type": "response.create",
            "model": "gpt-5.6-terra-provider",
            "input": "hello"
        }),
        "connection",
        2,
        "logical-turn-2",
        2,
    );

    assert_eq!(context["request_id"], "turn-2");
    assert_eq!(context["candidate_id"], "terra-candidate");
    assert_eq!(context["original_request_body"]["model"], "gpt-5.6-terra");
    assert_eq!(context["model"], "gpt-5.6-terra");
    assert_eq!(context["mapped_model"], "gpt-5.6-terra-provider");
    assert_eq!(context["websocket_mode"], true);
    assert_eq!(context["websocket_logical_turn_id"], "logical-turn-2");
    assert_eq!(context["websocket_turn_attempt"], 2);
}

#[test]
fn completed_event_is_captured_as_a_responses_sse_terminal_event() {
    let event = json!({
        "type": "response.completed",
        "response": {
            "id": "resp_ws_usage_123",
            "model": "gpt-5.6",
            "usage": {
                "input_tokens": 3,
                "output_tokens": 5,
                "total_tokens": 8
            }
        }
    });
    let raw = serde_json::to_string(&event).expect("event should serialize");
    let frame = ParsedResponsesWebSocketFrame::parse(&raw).expect("event should parse");
    let outcome = provider_terminal_outcome(&frame);
    assert_eq!(
        outcome,
        Some(ResponsesWebSocketTurnOutcome::ProviderTerminal {
            status_code: 200,
            cancelled: false
        })
    );
    let capture =
        String::from_utf8(websocket_event_as_sse_line(&event)).expect("capture should be UTF-8");
    assert_eq!(capture, format!("data: {event}\n\n"));

    let report_context = json!({
        "provider_api_format": "openai:responses",
        "client_api_format": "openai:responses",
    });
    let mut observer = ResponsesStructuredTerminalObserver::default();
    observer.observe_events(&report_context, &[&event]);
    let summary = observer.finish(&report_context);
    let usage = summary
        .standardized_usage
        .expect("response.completed usage must reach the terminal summary");
    assert_eq!(usage.input_tokens, 3);
    assert_eq!(usage.output_tokens, 5);
    assert_eq!(usage.dimensions.get("total_tokens"), Some(&json!(8)));
}

#[test]
fn a_legitimate_incomplete_is_a_successful_provider_terminal_that_keeps_its_usage() {
    // 写满 max_output_tokens 的 incomplete 是合法终态：状态码不再是 502，
    // usage 观测器照样能看到 finish 和 token，记账层不该把它当解析失败。
    let event = json!({
        "type": "response.incomplete",
        "response": {
            "id": "resp_ws_incomplete_123",
            "model": "gpt-5.6",
            "status": "incomplete",
            "incomplete_details": {"reason": "max_output_tokens"},
            "output": [],
            "usage": {
                "input_tokens": 4,
                "output_tokens": 7,
                "total_tokens": 11
            }
        }
    });
    let raw = serde_json::to_string(&event).expect("event should serialize");
    let frame = ParsedResponsesWebSocketFrame::parse(&raw).expect("event should parse");
    let outcome = provider_terminal_outcome(&frame);
    assert_eq!(
        outcome,
        Some(ResponsesWebSocketTurnOutcome::ProviderTerminal {
            status_code: 200,
            cancelled: false
        })
    );
    let outcome = outcome.expect("incomplete should end the turn");
    let facts = attempt_facts_for_outcome(None, AttemptClientDelivery::Complete, outcome);
    assert!(!facts.provider.cancelled_by_provider());
    assert!(facts.forced_error().is_none());
    assert!(!facts.provider.stream_timeout());
    assert!(facts.provider.is_terminal());

    let report_context = json!({
        "provider_api_format": "openai:responses",
        "client_api_format": "openai:responses",
    });
    let mut observer = ResponsesStructuredTerminalObserver::default();
    observer.observe_events(&report_context, &[&event]);
    let summary = observer.finish(&report_context);
    assert!(summary.observed_finish);
    assert_eq!(summary.finish_reason.as_deref(), Some("length"));
    assert!(summary.parser_error.is_none());
    let usage = summary
        .standardized_usage
        .expect("incomplete usage must reach the terminal summary");
    assert_eq!(usage.input_tokens, 4);
    assert_eq!(usage.output_tokens, 7);

    // 结算表用这些事实决定是否投射供应商失败：合法 incomplete 即使被记账层
    // 判成失败，也必须落在「不扣健康分、只释放 lease」一侧，且账单照记。
    let settlement = classify_attempt_settlement(AttemptSettlementInputs {
        facts,
        report_represents_failure: true,
        observed_finish: summary.observed_finish,
        has_parser_error: summary.parser_error.is_some(),
    });
    assert_eq!(settlement.status_code, 200);
    assert_eq!(settlement.billing, AttemptBilling::Billed);
    assert_eq!(
        settlement.provider_effect,
        AttemptProviderEffect::ReleasePoolKeyLease
    );
    assert!(settlement.submit_execution_report);
}

#[test]
fn an_incomplete_without_a_legitimate_reason_still_projects_a_provider_failure() {
    let raw =
        r#"{"type":"response.incomplete","response":{"incomplete_details":{"reason":"error"}}}"#;
    let frame = ParsedResponsesWebSocketFrame::parse(raw).expect("event should parse");

    assert_eq!(
        provider_terminal_outcome(&frame),
        Some(ResponsesWebSocketTurnOutcome::ProviderTerminal {
            status_code: 502,
            cancelled: false
        })
    );
}

/// relay 级：provider 终态帧已经到达，但客户端 socket 已经关闭。
///
/// 走的是 relay loop 写客户端失败时的完整决策链——真实帧解析 →
/// 记录 provider 事实 → 记录投递失败 → 选结算信号 → 结算表。旧实现在这里
/// 用 client_disconnected() 覆盖 outcome，于是一条已经产出 token 的响应被
/// 记成 void billing、不投射供应商效果、也不提交 execution report。
#[test]
fn a_provider_terminal_that_reaches_a_closed_client_socket_is_still_billed() {
    let completed = json!({
        "type": "response.completed",
        "response": {
            "id": "resp_ws_delivery_failed",
            "model": "gpt-5.6",
            "usage": {"input_tokens": 3, "output_tokens": 5, "total_tokens": 8}
        }
    });
    let raw = serde_json::to_string(&completed).expect("event should serialize");
    let frame = ParsedResponsesWebSocketFrame::parse(&raw).expect("event should parse");

    // relay loop 观察到终态帧：attempt 记下 provider 事实。
    let observed = provider_terminal_outcome(&frame).expect("completed ends the turn");
    let recorded_provider =
        attempt_facts_for_outcome(None, AttemptClientDelivery::Complete, observed).provider;

    // 随后写客户端失败：记录投递失败，并按 provider 终态选结算信号。
    let delivery = AttemptClientDelivery::Aborted {
        reason: "gateway could not relay the provider event to the client",
    };
    let signal = settle_signal_for_client_delivery_failure(Some(observed));
    assert_eq!(
        signal, observed,
        "a reached terminal must remain the signal"
    );

    let facts = attempt_facts_for_outcome(Some(recorded_provider), delivery, signal);

    // 终态摘要保留真实 usage 与 finish_reason，不被改写成 cancelled。
    let report_context = json!({
        "provider_api_format": "openai:responses",
        "client_api_format": "openai:responses",
    });
    let mut observer = ResponsesStructuredTerminalObserver::default();
    observer.observe_events(&report_context, &[&completed]);
    let summary = observer.finish(&report_context);
    assert!(summary.observed_finish);
    assert!(summary.parser_error.is_none());
    let usage = summary
        .standardized_usage
        .clone()
        .expect("usage must survive a delivery failure");
    assert_eq!(usage.input_tokens, 3);
    assert_eq!(usage.output_tokens, 5);

    let settlement = classify_attempt_settlement(AttemptSettlementInputs {
        facts,
        report_represents_failure: false,
        observed_finish: summary.observed_finish,
        has_parser_error: summary.parser_error.is_some(),
    });
    assert_eq!(settlement.billing, AttemptBilling::Billed);
    assert_eq!(settlement.status_code, 200);
    assert_eq!(settlement.candidate_status, AttemptCandidateStatus::Success);
    assert_eq!(
        settlement.provider_effect,
        AttemptProviderEffect::ProviderSuccess
    );
    assert!(settlement.submit_execution_report);
    // 投递失败仍然留痕。
    assert_eq!(
        settlement.candidate_error,
        AttemptCandidateError::ClientDeliveryFailed
    );
}

/// 同一条链路，但供应商还没给出终态：仍然作废账单、不提交 report。
#[test]
fn a_closed_client_socket_before_any_terminal_still_voids_the_bill() {
    let signal = settle_signal_for_client_delivery_failure(None);
    let facts = attempt_facts_for_outcome(
        None,
        AttemptClientDelivery::Aborted {
            reason: "gateway could not relay the provider event to the client",
        },
        signal,
    );
    let settlement = classify_attempt_settlement(AttemptSettlementInputs {
        facts,
        report_represents_failure: false,
        observed_finish: false,
        has_parser_error: false,
    });

    assert_eq!(settlement.billing, AttemptBilling::Void);
    assert_eq!(settlement.status_code, 499);
    assert_eq!(
        settlement.candidate_status,
        AttemptCandidateStatus::Cancelled
    );
    assert_eq!(
        settlement.provider_effect,
        AttemptProviderEffect::ReleasePoolKeyLease
    );
    assert!(!settlement.submit_execution_report);
}

/// 投递失败只往 report context 里加字段，不改既有字段。
#[test]
fn the_client_delivery_marker_only_adds_report_context_fields() {
    let context = attach_client_delivery_to_report_context(
        Some(json!({
            "request_id": "turn-2",
            "websocket_mode": true,
            "original_request_body": {"model": "public"},
        })),
        "gateway could not relay the provider event to the client",
    )
    .expect("marker should produce a report context");

    assert_eq!(context["websocket_client_delivery"], "aborted");
    assert_eq!(
        context["websocket_client_delivery_reason"],
        "gateway could not relay the provider event to the client"
    );
    assert_eq!(context["request_id"], "turn-2");
    assert_eq!(context["websocket_mode"], true);
    assert_eq!(context["original_request_body"]["model"], "public");
}

#[test]
fn error_event_uses_the_top_level_status_code() {
    let event = json!({
        "type": "error",
        "status_code": 429,
        "error": {"type": "usage_limit_reached"},
    });
    let raw = serde_json::to_string(&event).expect("event should serialize");
    let frame = ParsedResponsesWebSocketFrame::parse(&raw).expect("event should parse");
    assert_eq!(
        provider_terminal_outcome(&frame),
        Some(ResponsesWebSocketTurnOutcome::ProviderTerminal {
            status_code: 429,
            cancelled: false,
        })
    );
}

#[test]
fn quota_close_fallback_preserves_the_client_visible_status() {
    let outcome = ResponsesWebSocketTurnOutcome::provider_quota_exhausted();
    assert_eq!(outcome.status_code(), 429);
    assert!(matches!(
        outcome,
        ResponsesWebSocketTurnOutcome::Failure {
            status_code: 429,
            ..
        }
    ));
}

#[test]
fn an_abandoned_turn_after_upstream_send_is_recorded_as_a_gateway_failure() {
    let outcome = ResponsesWebSocketTurnOutcome::relay_task_abandonment(true);
    let facts = attempt_facts_for_outcome(None, AttemptClientDelivery::Complete, outcome);
    let settlement = classify_attempt_settlement(AttemptSettlementInputs {
        facts,
        report_represents_failure: true,
        observed_finish: false,
        has_parser_error: false,
    });

    assert_eq!(settlement.status_code, 500);
    assert_eq!(settlement.billing, AttemptBilling::Billed);
    assert!(!facts.provider.cancelled_by_provider());
    assert!(facts.forced_error().is_some());
    assert!(settlement.submit_execution_report);
}

#[test]
fn an_abandoned_turn_before_upstream_send_is_void_and_does_not_penalize_provider() {
    let outcome = ResponsesWebSocketTurnOutcome::relay_task_abandonment(false);
    let facts = attempt_facts_for_outcome(None, AttemptClientDelivery::Complete, outcome);
    let settlement = classify_attempt_settlement(AttemptSettlementInputs {
        facts,
        report_represents_failure: false,
        observed_finish: false,
        has_parser_error: false,
    });

    assert_eq!(settlement.status_code, 499);
    assert_eq!(settlement.billing, AttemptBilling::Void);
    assert_eq!(
        settlement.candidate_status,
        AttemptCandidateStatus::Cancelled
    );
    assert_eq!(settlement.candidate_error, AttemptCandidateError::Cancelled);
    assert_eq!(
        settlement.provider_effect,
        AttemptProviderEffect::ReleasePoolKeyLease
    );
    assert!(!settlement.submit_execution_report);
}

#[test]
fn turn_timeouts_reuse_provider_first_byte_and_request_deadlines() {
    let (first_event, terminal) =
        resolve_responses_websocket_turn_timeouts(Some(&ExecutionTimeouts {
            first_byte_ms: Some(12_345),
            total_ms: Some(67_890),
            ..ExecutionTimeouts::default()
        }));

    assert_eq!(first_event, Duration::from_millis(12_345));
    assert_eq!(terminal, Duration::from_millis(67_890));
}

#[test]
fn first_event_deadline_never_outlives_the_turn_deadline() {
    let started_at = Instant::now();
    let first_event = Duration::from_secs(30);
    let terminal = Duration::from_secs(10);
    let deadline = ResponsesWebSocketTurnDeadline {
        phase: ResponsesWebSocketTurnTimeoutPhase::AwaitingFirstEvent,
        deadline: started_at + first_event.min(terminal),
        timeout: first_event.min(terminal),
    };

    assert_eq!(
        deadline.phase,
        ResponsesWebSocketTurnTimeoutPhase::AwaitingFirstEvent
    );
    assert_eq!(deadline.timeout, Duration::from_secs(10));
    assert_eq!(deadline.deadline, started_at + Duration::from_secs(10));
}
