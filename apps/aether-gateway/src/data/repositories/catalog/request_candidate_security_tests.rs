use serde_json::json;

use super::{
    sanitize_request_candidate_row, sanitize_request_candidate_rows, StoredRequestCandidate,
};
use aether_data_contracts::repository::candidates::RequestCandidateStatus;

fn untrusted_candidate() -> StoredRequestCandidate {
    let mut candidate = StoredRequestCandidate::new(
        "candidate-untrusted".to_string(),
        "request-1".to_string(),
        None,
        None,
        None,
        None,
        0,
        0,
        Some("provider-1".to_string()),
        Some("endpoint-1".to_string()),
        Some("key-1".to_string()),
        RequestCandidateStatus::Failed,
        None,
        false,
        Some(500),
        None,
        None,
        None,
        None,
        None,
        None,
        1,
        None,
        Some(2),
    )
    .expect("candidate should build");
    candidate.skip_reason = Some("Bearer candidate-secret".to_string());
    candidate.error_type = Some("candidate-secret".to_string());
    candidate.error_message = Some("Bearer candidate-secret".to_string());
    candidate.extra_data = Some(json!({
        "gateway_execution_runtime": true,
        "request_body": {"token": "candidate-secret"}
    }));
    candidate.required_capabilities = Some(json!({
        "vision": 1,
        "tenant_secret": "candidate-secret"
    }));
    candidate
}

fn assert_candidate_is_sanitized(candidate: &StoredRequestCandidate) {
    assert_eq!(candidate.skip_reason.as_deref(), Some("unclassified_skip"));
    assert_eq!(candidate.error_type.as_deref(), Some("unclassified_error"));
    assert_eq!(
        candidate.error_message.as_deref(),
        Some("Bearer candidate-secret")
    );
    assert_eq!(
        candidate.extra_data,
        Some(json!({"gateway_execution_runtime": true}))
    );
    assert_eq!(
        candidate.required_capabilities,
        Some(json!({"vision": true}))
    );
    let mut public_candidate = candidate.clone();
    public_candidate.sanitize_sensitive_diagnostics();
    assert!(!serde_json::to_string(&public_candidate)
        .expect("candidate should serialize")
        .contains("candidate-secret"));
}

#[test]
fn gateway_candidate_boundary_preserves_admin_errors_and_removes_request_payloads() {
    let candidate = sanitize_request_candidate_row(untrusted_candidate());
    assert_candidate_is_sanitized(&candidate);

    let candidates = sanitize_request_candidate_rows(vec![untrusted_candidate()]);
    assert_candidate_is_sanitized(&candidates[0]);
}
