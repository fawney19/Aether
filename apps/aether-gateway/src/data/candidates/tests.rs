use super::super::GatewayDataState;
use super::{read_request_candidate_trace, RequestCandidateFinalStatus};
use aether_data_contracts::repository::candidates::{
    derive_request_candidate_final_status, RequestCandidateStatus, StoredRequestCandidate,
};
use aether_data_runtime::repository::candidates::InMemoryRequestCandidateRepository;
use std::sync::Arc;

fn sample_candidate(
    id: &str,
    request_id: &str,
    candidate_index: i32,
    status: RequestCandidateStatus,
    started_at_unix_ms: Option<i64>,
    latency_ms: Option<i32>,
    status_code: Option<i32>,
) -> StoredRequestCandidate {
    StoredRequestCandidate::new(
        id.to_string(),
        request_id.to_string(),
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
        None,
        latency_ms,
        Some(1),
        None,
        None,
        (100 + i64::from(candidate_index)) * 1_000,
        started_at_unix_ms.map(|v| v * 1_000),
        started_at_unix_ms.map(|value| (value + 1) * 1_000),
    )
    .expect("candidate should build")
}

#[test]
fn derive_final_status_prefers_success() {
    let candidates = vec![sample_candidate(
        "cand-1",
        "req-1",
        0,
        RequestCandidateStatus::Success,
        Some(100),
        Some(25),
        Some(200),
    )];

    assert_eq!(
        derive_request_candidate_final_status(&candidates),
        RequestCandidateFinalStatus::Success
    );
}

#[tokio::test]
async fn read_request_candidate_trace_filters_attempted_rows() {
    let repository = Arc::new(InMemoryRequestCandidateRepository::seed(vec![
        sample_candidate(
            "cand-1",
            "req-1",
            0,
            RequestCandidateStatus::Pending,
            None,
            None,
            None,
        ),
        sample_candidate(
            "cand-2",
            "req-1",
            1,
            RequestCandidateStatus::Failed,
            Some(101),
            Some(33),
            Some(502),
        ),
    ]));
    let state = GatewayDataState::with_request_candidate_reader_for_tests(repository);

    let trace = read_request_candidate_trace(&state, "req-1", true)
        .await
        .expect("trace should succeed")
        .expect("trace should exist");

    assert_eq!(trace.total_candidates, 1);
    assert_eq!(trace.candidates[0].id, "cand-2");
    assert_eq!(trace.final_status, RequestCandidateFinalStatus::Failed);
    assert_eq!(trace.total_latency_ms, 33);
}

#[tokio::test]
async fn request_candidate_trace_recovers_missing_transport_latency_from_timestamps() {
    let repository = Arc::new(InMemoryRequestCandidateRepository::seed(vec![
        sample_candidate(
            "cand-timeout",
            "req-failover",
            0,
            RequestCandidateStatus::Failed,
            Some(100),
            None,
            None,
        ),
        sample_candidate(
            "cand-success",
            "req-failover",
            1,
            RequestCandidateStatus::Success,
            Some(101),
            Some(626),
            Some(200),
        ),
    ]));
    let state = GatewayDataState::with_request_candidate_reader_for_tests(repository);

    let trace = read_request_candidate_trace(&state, "req-failover", true)
        .await
        .expect("trace should succeed")
        .expect("trace should exist");

    assert_eq!(trace.total_candidates, 2);
    assert_eq!(trace.final_status, RequestCandidateFinalStatus::Success);
    assert_eq!(trace.total_latency_ms, 1_626);
}
