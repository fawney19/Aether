use serde_json::json;

use super::{
    attempt_identity_from_report_context, local_execution_candidate_metadata_from_report_context,
    next_same_key_retry_attempt, next_same_key_retry_index, ExecutionAttemptIdentity,
    LocalExecutionCandidateMetadata, POOL_KEY_RETRY_INDEX_STRIDE,
};
use aether_ai_serving::{AiExecutionAttempt, AiSyncAttempt};
use aether_runtime_state::RuntimeLockLease;

#[test]
fn first_candidate_defaults_to_one_same_key_retry() {
    assert_eq!(
        next_same_key_retry_index(ExecutionAttemptIdentity::new(0, 0), None),
        Some(1)
    );
    assert_eq!(
        next_same_key_retry_index(ExecutionAttemptIdentity::new(0, 1), None),
        None
    );
}

#[test]
fn first_candidate_uses_policy_sticky_key_attempts_without_upper_bound() {
    assert_eq!(
        next_same_key_retry_index(ExecutionAttemptIdentity::new(0, 2), Some(3)),
        None
    );
    assert_eq!(
        next_same_key_retry_index(ExecutionAttemptIdentity::new(0, 1), Some(3)),
        Some(2)
    );
    assert_eq!(
        next_same_key_retry_index(ExecutionAttemptIdentity::new(0, 4_999), Some(10_000)),
        Some(5_000)
    );
}

#[test]
fn zero_and_one_mean_single_attempt() {
    assert_eq!(
        next_same_key_retry_index(ExecutionAttemptIdentity::new(0, 0), Some(0)),
        None
    );
    assert_eq!(
        next_same_key_retry_index(ExecutionAttemptIdentity::new(0, 0), Some(1)),
        None
    );
}

#[test]
fn failover_candidates_never_retry_on_the_same_key() {
    for candidate_index in 1..5 {
        assert_eq!(
            next_same_key_retry_index(ExecutionAttemptIdentity::new(candidate_index, 0), None),
            None
        );
        assert_eq!(
            next_same_key_retry_index(ExecutionAttemptIdentity::new(candidate_index, 0), Some(50)),
            None
        );
    }
}

#[test]
fn pool_groups_only_retry_their_first_key_within_the_stride() {
    let first_pool_key = ExecutionAttemptIdentity::new(0, 0).with_pool_key_index(Some(0));
    assert_eq!(next_same_key_retry_index(first_pool_key, Some(3)), Some(1));

    let at_stride_limit = ExecutionAttemptIdentity::new(0, POOL_KEY_RETRY_INDEX_STRIDE - 1)
        .with_pool_key_index(Some(0));
    assert_eq!(
        next_same_key_retry_index(at_stride_limit, Some(10_000)),
        None
    );

    let second_pool_key =
        ExecutionAttemptIdentity::new(0, POOL_KEY_RETRY_INDEX_STRIDE).with_pool_key_index(Some(1));
    assert_eq!(
        next_same_key_retry_index(second_pool_key, Some(10_000)),
        None
    );
}

#[test]
fn next_same_key_retry_attempt_rewrites_candidate_id_and_retry_index() {
    let attempt = AiSyncAttempt {
        plan: aether_contracts::ExecutionPlan {
            target: Default::default(),
            request_id: "trace-1".to_string(),
            candidate_id: Some("candidate-a".to_string()),
            provider_name: None,
            provider_id: "provider-1".to_string(),
            endpoint_id: "endpoint-1".to_string(),
            key_id: "key-1".to_string(),
            method: "POST".to_string(),
            url: "https://example.com".to_string(),
            headers: Default::default(),
            content_type: None,
            content_encoding: None,
            body: aether_contracts::RequestBody {
                json_body: None,
                body_bytes_b64: None,
                body_ref: None,
            },
            stream: false,
            client_api_format: "openai:chat".to_string(),
            provider_api_format: "openai:chat".to_string(),
            model_name: None,
            proxy: None,
            transport_profile: None,
            timeouts: None,
        },
        report_kind: None,
        report_context: Some(json!({
            "candidate_id": "candidate-a",
            "candidate_index": 0,
            "retry_index": 0,
            "sticky_key_attempts": 2,
        })),
    };

    let retry = next_same_key_retry_attempt(&attempt).expect("one same-key retry remains");
    let retry_candidate_id = retry.plan.candidate_id.clone().expect("fresh candidate id");
    assert_ne!(retry_candidate_id, "candidate-a");
    assert_eq!(retry.plan.key_id, "key-1");
    let context = retry.report_context_ref().expect("context retained");
    assert_eq!(context["candidate_id"], json!(retry_candidate_id));
    assert_eq!(context["retry_index"], json!(1));
    assert_eq!(context["candidate_index"], json!(0));

    assert!(
        next_same_key_retry_attempt(&retry).is_none(),
        "budget of 2 attempts is exhausted after one retry"
    );
}

#[test]
fn parse_attempt_identity_from_report_context_reads_candidate_and_retry_indices() {
    let identity = attempt_identity_from_report_context(Some(&json!({
        "candidate_index": 4,
        "retry_index": 1,
        "pool_key_index": 7,
    })))
    .expect("attempt identity should parse");

    assert_eq!(
        identity,
        ExecutionAttemptIdentity {
            candidate_index: 4,
            retry_index: 1,
            pool_key_index: Some(7),
        }
    );
}

#[test]
fn parse_candidate_metadata_from_report_context_reads_group_and_pool_metadata() {
    let metadata = local_execution_candidate_metadata_from_report_context(Some(&json!({
        "candidate_group_id": "group-1",
        "pool_key_index": 3,
        "pool_key_lease_key": "ap:provider-1:lease:key-1",
        "pool_key_lease_owner": "gateway-1",
        "pool_key_lease_token": "gateway-1:token-1",
        "pool_key_lease_fencing_token": 7,
        "pool_key_lease_ttl_ms": 900000,
        "sticky_key_attempts": 3,
    })));

    assert_eq!(
        metadata,
        LocalExecutionCandidateMetadata {
            candidate_group_id: Some("group-1".to_string()),
            pool_key_index: Some(3),
            pool_key_lease: Some(RuntimeLockLease {
                key: "ap:provider-1:lease:key-1".to_string(),
                owner: "gateway-1".to_string(),
                token: "gateway-1:token-1".to_string(),
                fencing_token: 7,
                ttl_ms: 900000,
            }),
            scheduler_affinity_epoch: None,
            sticky_key_attempts: Some(3),
        }
    );
}
