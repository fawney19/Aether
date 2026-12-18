#[test]
fn routing_rules_precede_provider_rules_and_keep_provider_fallback() {
    let policy = super::LocalFailoverPolicy {
        routing_rules: aether_scheduling_routing::RoutingFailoverRules {
            success_failover_patterns: vec![aether_scheduling_routing::RoutingFailoverRule {
                pattern: "(?i)capacity.*exhausted".to_string(),
                ..Default::default()
            }],
            error_stop_patterns: vec![aether_scheduling_routing::RoutingFailoverRule {
                pattern: "invalid.*parameter".to_string(),
                status_codes: [400].into_iter().collect(),
            }],
        },
        stop_status_codes: [200, 403].into_iter().collect(),
        continue_status_codes: [400].into_iter().collect(),
        ..Default::default()
    };
    for (status, body, expected) in [
        (
            200,
            "CAPACITY exhausted",
            super::LocalFailoverClassification::RetrySuccessPattern,
        ),
        (
            400,
            "invalid request parameter",
            super::LocalFailoverClassification::StopErrorPattern,
        ),
        (
            400,
            "capacity exhausted",
            super::LocalFailoverClassification::RetryStatusCode,
        ),
        (
            403,
            "permission denied",
            super::LocalFailoverClassification::StopStatusCode,
        ),
        (
            429,
            "rate limited",
            super::LocalFailoverClassification::RetryUpstreamFailure,
        ),
    ] {
        assert_eq!(
            super::classify_local_failover(
                &policy,
                super::LocalFailoverInput::new(status, Some(body))
            ),
            expected
        );
    }
}

#[test]
fn provider_transport_stop_rule_is_respected() {
    let policy = super::LocalFailoverPolicy {
        stop_on_transport_errors: true,
        ..Default::default()
    };
    assert_eq!(
        super::classify_local_transport_error(&policy),
        super::LocalTransportFailoverClassification::StopTransportError
    );
}
use std::collections::BTreeSet;

use super::{
    classify_anthropic_failure_disposition, classify_local_failover,
    classify_local_transport_error, failure_disposition_from_local_classification,
    FailureDisposition, FailureRetryAction, FailureScope, FailureTokenAction,
    LocalFailoverClassification, LocalFailoverInput, LocalTransportFailoverClassification,
};
use crate::execution::orchestration::{LocalFailoverPolicy, LocalFailoverRegexRule};

#[test]
fn classifier_honors_explicit_stop_before_default_retryable_status() {
    let policy = LocalFailoverPolicy {
        stop_status_codes: [503].into_iter().collect(),
        ..LocalFailoverPolicy::default()
    };

    assert_eq!(
        classify_local_failover(&policy, LocalFailoverInput::new(503, None)),
        LocalFailoverClassification::StopStatusCode
    );
}

#[test]
fn classifier_retries_transport_errors_by_default_and_honors_explicit_stop() {
    assert_eq!(
        classify_local_transport_error(&LocalFailoverPolicy::default()),
        LocalTransportFailoverClassification::RetryTransportError
    );

    let stop_policy = LocalFailoverPolicy {
        stop_on_transport_errors: true,
        ..LocalFailoverPolicy::default()
    };
    assert_eq!(
        classify_local_transport_error(&stop_policy),
        LocalTransportFailoverClassification::StopTransportError
    );
    assert_eq!(
        classify_local_transport_error(&stop_policy).as_str(),
        "stop_transport_error"
    );
}

#[test]
fn classifier_detects_success_failover_pattern() {
    let policy = LocalFailoverPolicy {
        success_failover_patterns: vec![LocalFailoverRegexRule {
            pattern: "relay:.*格式错误".to_string(),
            status_codes: BTreeSet::new(),
        }],
        ..LocalFailoverPolicy::default()
    };

    assert_eq!(
        classify_local_failover(
            &policy,
            LocalFailoverInput::new(200, Some("{\"error\":\"relay: 返回格式错误\"}"))
        ),
        LocalFailoverClassification::RetrySuccessPattern
    );
}

#[test]
fn classifier_detects_error_stop_pattern() {
    let policy = LocalFailoverPolicy {
        error_stop_patterns: vec![LocalFailoverRegexRule {
            pattern: "content_policy_violation".to_string(),
            status_codes: [400, 403].into_iter().collect(),
        }],
        ..LocalFailoverPolicy::default()
    };

    assert_eq!(
        classify_local_failover(
            &policy,
            LocalFailoverInput::new(400, Some("{\"error\":\"content_policy_violation\"}"))
        ),
        LocalFailoverClassification::StopErrorPattern
    );
}

#[test]
fn classifier_detects_error_stop_pattern_without_status_codes_on_any_error_status() {
    let policy = LocalFailoverPolicy {
        error_stop_patterns: vec![LocalFailoverRegexRule {
            pattern: "content_policy_violation".to_string(),
            status_codes: BTreeSet::new(),
        }],
        ..LocalFailoverPolicy::default()
    };

    for status_code in [400, 429, 503] {
        assert_eq!(
            classify_local_failover(
                &policy,
                LocalFailoverInput::new(
                    status_code,
                    Some("{\"error\":\"content_policy_violation\"}")
                )
            ),
            LocalFailoverClassification::StopErrorPattern
        );
    }
}

#[test]
fn classifier_detects_status_only_error_stop_rule_without_response_text() {
    let policy = LocalFailoverPolicy {
        error_stop_patterns: vec![LocalFailoverRegexRule {
            pattern: String::new(),
            status_codes: [429].into_iter().collect(),
        }],
        ..LocalFailoverPolicy::default()
    };

    assert_eq!(
        classify_local_failover(&policy, LocalFailoverInput::new(429, None)),
        LocalFailoverClassification::StopErrorPattern
    );
    assert_eq!(
        classify_local_failover(&policy, LocalFailoverInput::new(503, None)),
        LocalFailoverClassification::RetryUpstreamFailure
    );
}

#[test]
fn classifier_stops_cyber_policy_when_policy_enabled() {
    let policy = LocalFailoverPolicy {
        stop_cyber_policy_errors: true,
        ..LocalFailoverPolicy::default()
    };

    assert_eq!(
        classify_local_failover(
            &policy,
            LocalFailoverInput::new(
                400,
                Some(
                    r#"{"type":"error","error":{"type":"invalid_request","code":"cyber_policy","message":"flagged"}}"#,
                )
            )
        ),
        LocalFailoverClassification::StopCyberPolicy
    );
    assert_eq!(
        classify_local_failover(
            &policy,
            LocalFailoverInput::new(400, Some(r#"{"error":{"code":"cyber_policy_violation"}}"#))
        ),
        LocalFailoverClassification::StopCyberPolicy
    );
    assert_eq!(
        classify_local_failover(
            &policy,
            LocalFailoverInput::new(400, Some(r#"{"outer":{"error":{"code":"cyber_policy"}}}"#))
        ),
        LocalFailoverClassification::StopCyberPolicy
    );
    assert_eq!(
        classify_local_failover(
            &policy,
            LocalFailoverInput::new(400, Some(r#"{"error":{"code":"other"}}"#))
        ),
        LocalFailoverClassification::RetryUpstreamFailure
    );
}

#[test]
fn classifier_retries_cyber_policy_when_policy_disabled() {
    let policy = LocalFailoverPolicy {
        stop_cyber_policy_errors: false,
        ..LocalFailoverPolicy::default()
    };
    assert_eq!(
        classify_local_failover(
            &policy,
            LocalFailoverInput::new(
                400,
                Some(r#"{"error":{"code":"cyber_policy","message":"flagged"}}"#)
            )
        ),
        LocalFailoverClassification::RetryUpstreamFailure
    );
}

#[test]
fn classifier_detects_success_continue_status_code() {
    let policy = LocalFailoverPolicy {
        continue_status_codes: [200].into_iter().collect(),
        ..LocalFailoverPolicy::default()
    };

    assert_eq!(
        classify_local_failover(&policy, LocalFailoverInput::new(200, None)),
        LocalFailoverClassification::RetryStatusCode
    );
}

#[test]
fn classifier_retries_all_error_statuses_without_custom_rule() {
    for (status_code, response_text) in [
            (
                400,
                "{\"error\":{\"type\":\"invalid_request_error\",\"message\":\"prompt is too long\"}}",
            ),
            (
                400,
                "{\"error\":{\"message\":\"Unsupported parameter: max_tokens is not supported with this model\"}}",
            ),
            (
                400,
                "{\"error\":{\"message\":\"Unknown parameter: 'tools[0].n'.\"}}",
            ),
            (
                400,
                "{\"error\":{\"message\":\"invalid model for this endpoint\"}}",
            ),
            (
                400,
                "{\"error\":{\"message\":\"invalid `signature` in `thinking` block: signature is for a different request\"}}",
            ),
            (
                400,
                "{\"error\":{\"message\":\"resource_exhausted: quota reached\"}}",
            ),
            (
                401,
                "{\"error\":{\"type\":\"invalid_request_error\",\"message\":\"Your authentication token has been invalidated. Please try signing in again.\"}}",
            ),
            (
                402,
                "{\"error\":{\"type\":\"invalid_request_error\",\"message\":\"payment required: credit balance exhausted\"}}",
            ),
            (
                403,
                "{\"error\":{\"type\":\"invalid_request_error\",\"message\":\"verify your account before continuing\"}}",
            ),
            (429, "{\"error\":{\"message\":\"rate limited\"}}"),
            (500, "{\"error\":{\"message\":\"upstream failed\"}}"),
        ] {
            assert_eq!(
                classify_local_failover(
                    &LocalFailoverPolicy::default(),
                    LocalFailoverInput::new(status_code, Some(response_text))
                ),
                LocalFailoverClassification::RetryUpstreamFailure
            );
        }
}

#[test]
fn classifier_passes_through_client_errors_when_protocol_default_disables_failover() {
    let policy = LocalFailoverPolicy {
        retry_client_errors_by_default: false,
        ..LocalFailoverPolicy::default()
    };

    for status_code in [400, 401, 429, 499] {
        assert_eq!(
            classify_local_failover(&policy, LocalFailoverInput::new(status_code, None)),
            LocalFailoverClassification::UseDefault
        );
    }
    assert_eq!(
        classify_local_failover(&policy, LocalFailoverInput::new(500, None)),
        LocalFailoverClassification::RetryUpstreamFailure
    );
}

#[test]
fn classifier_explicit_continue_rule_overrides_protocol_client_error_default() {
    let policy = LocalFailoverPolicy {
        continue_status_codes: [429].into_iter().collect(),
        retry_client_errors_by_default: false,
        ..LocalFailoverPolicy::default()
    };

    assert_eq!(
        classify_local_failover(&policy, LocalFailoverInput::new(429, None)),
        LocalFailoverClassification::RetryStatusCode
    );
}

#[test]
fn classifier_keeps_embedded_rate_limit_error_in_success_response_on_default_path() {
    assert_eq!(
        classify_local_failover(
            &LocalFailoverPolicy::default(),
            LocalFailoverInput::new(
                200,
                Some("{\"error\":{\"message\":\"quota reached\",\"type\":\"rate_limit_error\"}}")
            )
        ),
        LocalFailoverClassification::UseDefault
    );
}

#[test]
fn legacy_classification_preserves_candidate_by_candidate_retry() {
    assert_eq!(
        failure_disposition_from_local_classification(
            LocalFailoverClassification::RetryUpstreamFailure,
            429,
        ),
        FailureDisposition {
            retry_action: FailureRetryAction::NextCandidate,
            failure_scope: FailureScope::None,
            token_action: FailureTokenAction::None,
            preserve_upstream_error: false,
        }
    );
    assert_eq!(
        failure_disposition_from_local_classification(
            LocalFailoverClassification::StopErrorPattern,
            400,
        )
        .retry_action,
        FailureRetryAction::Stop
    );
}

#[test]
fn anthropic_bad_request_stops_and_preserves_upstream_error() {
    let disposition = classify_anthropic_failure_disposition(
        LocalFailoverClassification::RetryUpstreamFailure,
        400,
    );

    assert_eq!(disposition.retry_action, FailureRetryAction::Stop);
    assert_eq!(disposition.failure_scope, FailureScope::None);
    assert_eq!(disposition.token_action, FailureTokenAction::None);
    assert!(disposition.preserve_upstream_error);
}

#[test]
fn anthropic_auth_failures_refresh_then_rotate_only_when_needed() {
    let unauthorized = classify_anthropic_failure_disposition(
        LocalFailoverClassification::RetryUpstreamFailure,
        401,
    );
    assert_eq!(
        unauthorized.retry_action,
        FailureRetryAction::NextCredential
    );
    assert_eq!(unauthorized.failure_scope, FailureScope::Credential);
    assert_eq!(unauthorized.token_action, FailureTokenAction::ForceRefresh);

    let forbidden = classify_anthropic_failure_disposition(
        LocalFailoverClassification::RetryUpstreamFailure,
        403,
    );
    assert_eq!(forbidden.retry_action, FailureRetryAction::NextCredential);
    assert_eq!(forbidden.failure_scope, FailureScope::Credential);
    assert_eq!(forbidden.token_action, FailureTokenAction::None);
}

#[test]
fn anthropic_rate_limit_rotates_with_credential_model_scope() {
    let disposition = classify_anthropic_failure_disposition(
        LocalFailoverClassification::RetryUpstreamFailure,
        429,
    );

    assert_eq!(disposition.retry_action, FailureRetryAction::NextCredential);
    assert_eq!(disposition.failure_scope, FailureScope::CredentialModel);
    assert!(disposition.failure_scope.affects_credential());
    assert!(!disposition.failure_scope.allows_key_wide_effects());
    assert!(disposition.preserve_upstream_error);
}

#[test]
fn anthropic_overload_moves_endpoint_without_credential_penalty() {
    let disposition = classify_anthropic_failure_disposition(
        LocalFailoverClassification::RetryUpstreamFailure,
        529,
    );

    assert_eq!(disposition.retry_action, FailureRetryAction::NextEndpoint);
    assert_eq!(disposition.failure_scope, FailureScope::Provider);
    assert!(!disposition.failure_scope.affects_credential());
    assert!(!disposition.failure_scope.allows_key_wide_effects());
    assert_eq!(disposition.token_action, FailureTokenAction::None);
    assert!(disposition.preserve_upstream_error);
}

#[test]
fn anthropic_not_found_moves_endpoint_and_oversize_stops() {
    let not_found = classify_anthropic_failure_disposition(
        LocalFailoverClassification::RetryUpstreamFailure,
        404,
    );
    assert_eq!(not_found.retry_action, FailureRetryAction::NextEndpoint);
    assert_eq!(not_found.failure_scope, FailureScope::Endpoint);
    assert!(not_found.preserve_upstream_error);

    let oversized = classify_anthropic_failure_disposition(
        LocalFailoverClassification::RetryUpstreamFailure,
        413,
    );
    assert_eq!(oversized.retry_action, FailureRetryAction::Stop);
    assert_eq!(oversized.failure_scope, FailureScope::None);
    assert!(oversized.preserve_upstream_error);
}

#[test]
fn only_unscoped_and_credential_failures_allow_key_wide_effects() {
    assert!(FailureScope::None.allows_key_wide_effects());
    assert!(FailureScope::Credential.allows_key_wide_effects());
    assert!(!FailureScope::CredentialModel.allows_key_wide_effects());
    assert!(!FailureScope::Endpoint.allows_key_wide_effects());
    assert!(!FailureScope::Provider.allows_key_wide_effects());
}

#[test]
fn anthropic_explicit_stop_keeps_failure_resource_scope() {
    let auth =
        classify_anthropic_failure_disposition(LocalFailoverClassification::StopStatusCode, 401);
    assert_eq!(auth.retry_action, FailureRetryAction::Stop);
    assert_eq!(auth.failure_scope, FailureScope::Credential);
    assert_eq!(auth.token_action, FailureTokenAction::ForceRefresh);

    let overloaded =
        classify_anthropic_failure_disposition(LocalFailoverClassification::StopStatusCode, 529);
    assert_eq!(overloaded.retry_action, FailureRetryAction::Stop);
    assert_eq!(overloaded.failure_scope, FailureScope::Provider);
}
