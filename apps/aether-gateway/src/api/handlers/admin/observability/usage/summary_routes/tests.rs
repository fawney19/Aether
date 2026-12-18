#[test]
fn precise_record_ranges_preserve_minutes_and_reject_mixed_presets() {
    let range = "from=2026-09-01T23:45:00Z&to=2026-09-02T00:15:00Z&timezone=Asia%2FShanghai";
    let (from, to) = super::resolve_record_time_bounds(Some(range))
        .unwrap()
        .unwrap();
    assert_eq!(to - from, 30 * 60);
    assert!(super::resolve_record_time_bounds(Some(&format!("{range}&preset=today"))).is_err());
    assert!(super::resolve_record_time_bounds(Some("from=2026-09-01T00:00:00Z")).is_err());
}

#[test]
fn overview_record_drilldown_preserves_actor_and_performance_filters() {
    let raw = "user_id=employee-1&attribution_kind=employee&provider_id=provider-1&api_key_id=key-1&request_id=request-1&endpoint_kind=chat&request_type=chat&is_stream=true&has_format_conversion=false&slow_threshold_ms=12000&status=success";
    let query = super::build_admin_usage_records_query(100, 200, Some(raw), None, None).unwrap();
    assert_eq!(query.user_id, None);
    assert_eq!(query.actor_user_id.as_deref(), Some("employee-1"));
    assert_eq!(query.provider_id.as_deref(), Some("provider-1"));
    assert_eq!(query.api_key_id.as_deref(), Some("key-1"));
    assert_eq!(query.request_id.as_deref(), Some("request-1"));
    assert_eq!(query.slow_threshold_ms, Some(12_000));
    assert_eq!(query.is_stream, Some(true));
    assert_eq!(query.has_format_conversion, Some(false));
    assert_eq!(query.statuses, Some(vec!["completed".into()]));
    let keyword = super::build_admin_usage_keyword_search_query(
        &query,
        vec!["example".into()],
        None,
        Default::default(),
        false,
        false,
        None,
        None,
    );
    assert_eq!(keyword.actor_user_id, query.actor_user_id);
    assert_eq!(keyword.slow_threshold_ms, query.slow_threshold_ms);
    assert_eq!(keyword.has_format_conversion, query.has_format_conversion);
    for invalid in [
        "is_stream=maybe",
        "slow_threshold_ms=0",
        "attribution_kind=owner",
    ] {
        assert!(
            super::build_admin_usage_records_query(100, 200, Some(invalid), None, None).is_err()
        );
    }
}

#[test]
fn overview_record_drilldown_preserves_standalone_key_ownership() {
    let raw = "user_id=owner-1&attribution_kind=standalone&api_key_id=standalone-key";
    let query = super::build_admin_usage_records_query(100, 200, Some(raw), None, None).unwrap();
    assert_eq!(query.attribution_kind.as_deref(), Some("standalone"));
    assert_eq!(query.user_id.as_deref(), Some("owner-1"));
    assert_eq!(query.actor_user_id, None);
    assert_eq!(query.api_key_id.as_deref(), Some("standalone-key"));
    let keyword = super::build_admin_usage_keyword_search_query(
        &query,
        vec!["example".into()],
        None,
        Default::default(),
        false,
        false,
        None,
        None,
    );
    assert_eq!(keyword.attribution_kind, query.attribution_kind);
    assert_eq!(keyword.user_id, query.user_id);
    assert_eq!(keyword.actor_user_id, query.actor_user_id);
    assert_eq!(keyword.api_key_id, query.api_key_id);

    for retired_kind in ["service", "shared"] {
        let raw = format!("attribution_kind={retired_kind}");
        assert!(
            super::build_admin_usage_records_query(100, 200, Some(&raw), None, None).is_err(),
            "{retired_kind}"
        );
    }
}

use aether_data_contracts::repository::candidates::{
    RequestCandidateStatus, StoredRequestCandidate,
};
use aether_data_contracts::repository::usage::StoredRequestUsageAudit;
use serde_json::json;

use crate::api::handlers::shared::usage_attempts::{
    attempt_flags_from_candidates, skipped_candidate_reasons,
};

use super::{
    admin_usage_terminal_candidate_state_override, build_admin_usage_keyword_search_query,
    build_admin_usage_records_query, latest_admin_usage_image_progress, AdminUsageSearchContext,
};

fn sample_candidate(
    candidate_index: i32,
    status: RequestCandidateStatus,
    status_code: Option<i32>,
    latency_ms: Option<i32>,
    error_message: Option<&str>,
) -> StoredRequestCandidate {
    StoredRequestCandidate::new(
        format!("candidate-{candidate_index}"),
        "req-1".to_string(),
        Some("user-1".to_string()),
        Some("api-key-1".to_string()),
        Some("alice".to_string()),
        Some("default".to_string()),
        candidate_index,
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

/// 构造一条"被调度跳过"的候选（从未向上游发起请求）。
fn skipped_candidate(candidate_index: i32, reason: &str) -> StoredRequestCandidate {
    let mut candidate = sample_candidate(
        candidate_index,
        RequestCandidateStatus::Skipped,
        None,
        None,
        None,
    );
    candidate.skip_reason = Some(reason.to_string());
    // 跳过候选没有开始时间，is_attempted 因此为 false
    candidate.started_at_unix_ms = None;
    candidate
}

#[test]
fn skipped_candidate_reasons_are_deduplicated_in_candidate_order() {
    let reasons = skipped_candidate_reasons(&[
        skipped_candidate(0, "key_rpm_exhausted"),
        skipped_candidate(1, "provider_inactive"),
        skipped_candidate(2, "key_rpm_exhausted"),
    ]);

    assert_eq!(
        reasons,
        vec![
            "key_rpm_exhausted".to_string(),
            "provider_inactive".to_string()
        ]
    );
}

#[test]
fn skipped_candidate_reasons_ignore_attempted_candidates() {
    // 真正发起过请求的失败候选不属于"被跳过"，避免与 has_fallback 语义混淆
    let failed = sample_candidate(
        0,
        RequestCandidateStatus::Failed,
        Some(503),
        Some(1_000),
        Some("upstream exploded"),
    );
    assert!(skipped_candidate_reasons(&[failed]).is_empty());
}

#[test]
fn attempt_flags_report_skipped_candidates_without_fallback() {
    let candidates = vec![
        skipped_candidate(0, "key_rpm_exhausted"),
        sample_candidate(
            1,
            RequestCandidateStatus::Success,
            Some(200),
            Some(900),
            None,
        ),
    ];

    let flags = attempt_flags_from_candidates(&sample_usage_audit(), &candidates);

    // 这正是用户遇到的场景：换了提供商，但没有任何候选失败过
    assert!(flags.has_skipped_candidate);
    assert!(!flags.has_fallback);
    assert_eq!(
        flags.skipped_candidate_reasons,
        vec!["key_rpm_exhausted".to_string()]
    );
}

#[test]
fn attempt_flags_keep_fallback_and_skipped_candidate_independent() {
    let candidates = vec![
        skipped_candidate(0, "provider_inactive"),
        sample_candidate(
            1,
            RequestCandidateStatus::Failed,
            Some(503),
            Some(500),
            None,
        ),
        sample_candidate(
            2,
            RequestCandidateStatus::Success,
            Some(200),
            Some(700),
            None,
        ),
    ];

    let flags = attempt_flags_from_candidates(&sample_usage_audit(), &candidates);

    assert!(flags.has_skipped_candidate);
    assert!(flags.has_fallback);
}

/// 最小可用的用量审计行，仅用于驱动 flags 计算（其中候选 id 为空即可）。
fn sample_usage_audit() -> StoredRequestUsageAudit {
    StoredRequestUsageAudit::new(
        "usage-1".to_string(),
        "req-1".to_string(),
        Some("user-1".to_string()),
        Some("api-key-1".to_string()),
        Some("alice".to_string()),
        Some("default".to_string()),
        "OpenAI".to_string(),
        "gpt-4.1".to_string(),
        None,
        None,
        None,
        None,
        None,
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
        None,
        None,
        "completed".to_string(),
        "settled".to_string(),
        1_000,
        1_001,
        None,
    )
    .expect("usage should build")
}

#[test]
fn admin_usage_active_override_uses_current_terminal_candidate_latency() {
    let candidate = sample_candidate(
        0,
        RequestCandidateStatus::Success,
        Some(200),
        Some(9_210),
        None,
    );

    let payload = admin_usage_terminal_candidate_state_override(&[candidate]).expect("override");

    assert_eq!(payload["status"], "completed");
    assert_eq!(payload["response_time_ms"], 9_210);
    assert_eq!(
        payload["response_time_updated_at"],
        "1970-01-01T00:00:10.210+00:00"
    );
}

#[test]
fn admin_usage_active_override_ignores_terminal_candidate_when_newer_attempt_is_live() {
    let failed = sample_candidate(
        0,
        RequestCandidateStatus::Failed,
        Some(503),
        Some(1_000),
        Some("first attempt failed"),
    );
    let mut streaming = sample_candidate(1, RequestCandidateStatus::Streaming, None, None, None);
    streaming.started_at_unix_ms = Some(10_500);
    streaming.finished_at_unix_ms = None;

    let payload = admin_usage_terminal_candidate_state_override(&[failed, streaming]);

    assert!(payload.is_none());
}

#[test]
fn admin_usage_active_override_ignores_retryable_candidate_failure() {
    let mut failed = sample_candidate(
        0,
        RequestCandidateStatus::Failed,
        Some(502),
        Some(1_000),
        Some("provider returned HTTP 200 without visible model output"),
    );
    failed.extra_data = Some(json!({
        "error_flow": {
            "decision": "retry_next_candidate",
            "retryable": true,
            "propagation": "suppressed",
            "classification": "retry_upstream_failure"
        }
    }));

    let payload = admin_usage_terminal_candidate_state_override(&[failed]);

    assert!(payload.is_none());
}

#[test]
fn admin_usage_image_progress_sanitizes_untrusted_candidate_data() {
    let mut candidate = sample_candidate(0, RequestCandidateStatus::Streaming, None, None, None);
    candidate.extra_data = Some(json!({
        "image_progress": {
            "phase": "upstream_streaming",
            "upstream_sse_frame_count": 3,
            "message": "Bearer candidate-secret",
            "request_body": {"token": "candidate-secret"}
        }
    }));

    let progress = latest_admin_usage_image_progress(&[candidate])
        .expect("safe progress summary should remain");

    assert_eq!(
        progress,
        json!({
            "phase": "upstream_streaming",
            "upstream_sse_frame_count": 3
        })
    );
    assert!(!progress.to_string().contains("candidate-secret"));
}

#[test]
fn admin_usage_transport_statuses_are_disjoint_in_list_and_keyword_queries() {
    for status in ["websocket", "ws", "WS"] {
        let raw_query = format!("status={status}");
        let list_query =
            build_admin_usage_records_query(100, 200, Some(&raw_query), None, None).unwrap();

        assert_eq!(list_query.is_websocket, Some(true));
        assert_eq!(list_query.is_stream, None);

        let keyword_query = build_admin_usage_keyword_search_query(
            &list_query,
            vec!["live".to_string()],
            None,
            AdminUsageSearchContext::default(),
            false,
            false,
            None,
            None,
        );
        assert_eq!(keyword_query.is_websocket, Some(true));
    }

    for (status, expected_stream) in [("stream", true), ("standard", false)] {
        let raw_query = format!("status={status}");
        let list_query =
            build_admin_usage_records_query(100, 200, Some(&raw_query), None, None).unwrap();
        assert_eq!(list_query.is_stream, Some(expected_stream));
        assert_eq!(list_query.is_websocket, Some(false));

        let keyword_query = build_admin_usage_keyword_search_query(
            &list_query,
            vec!["live".to_string()],
            None,
            AdminUsageSearchContext::default(),
            false,
            false,
            None,
            None,
        );
        assert_eq!(keyword_query.is_stream, Some(expected_stream));
        assert_eq!(keyword_query.is_websocket, Some(false));
    }
}
