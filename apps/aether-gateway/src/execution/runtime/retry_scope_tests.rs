use aether_ai_serving::AiAttemptRetryScope;

use super::ai_attempt_retry_scope_from_failure_disposition;
use crate::execution::orchestration::{classify_failure_disposition, LocalFailoverClassification};

#[test]
fn anthropic_failure_scope_survives_runtime_mapping() {
    let retry_scope = |status_code| {
        ai_attempt_retry_scope_from_failure_disposition(classify_failure_disposition(
            "claude:messages",
            LocalFailoverClassification::RetryUpstreamFailure,
            status_code,
        ))
    };

    assert_eq!(retry_scope(429), AiAttemptRetryScope::Credential);
    assert_eq!(retry_scope(500), AiAttemptRetryScope::Endpoint);
    assert_eq!(retry_scope(529), AiAttemptRetryScope::Provider);
    assert_eq!(retry_scope(400), AiAttemptRetryScope::Candidate);
}

#[test]
fn non_anthropic_retry_keeps_existing_candidate_order() {
    let disposition = classify_failure_disposition(
        "openai:chat",
        LocalFailoverClassification::RetryUpstreamFailure,
        429,
    );

    assert_eq!(
        ai_attempt_retry_scope_from_failure_disposition(disposition),
        AiAttemptRetryScope::Candidate
    );
    assert!(!disposition.preserve_upstream_error);
}
