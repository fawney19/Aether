use serde_json::{json, Value};

use super::{
    project_local_failure_health, project_local_key_circuit_closed,
    project_local_key_circuit_failure, project_local_key_circuit_open,
    project_local_success_health,
};
use crate::execution::orchestration::LocalFailoverClassification;

#[test]
fn failure_projection_tracks_consecutive_failures_and_degrades_score() {
    let projected = project_local_failure_health(
        Some(&json!({
            "openai:chat": {
                "health_score": 0.7,
                "consecutive_failures": 1,
                "last_failure_at": "2026-01-01T00:00:00+00:00"
            }
        })),
        "openai:chat",
        LocalFailoverClassification::RetryUpstreamFailure,
        503,
        1_760_000_000,
    )
    .expect("projection should exist");

    assert_eq!(projected["openai:chat"]["consecutive_failures"], json!(2));
    assert_eq!(projected["openai:chat"]["health_score"], json!(0.45));
    assert!(projected["openai:chat"]["last_failure_at"].is_string());
}

#[test]
fn failure_projection_ignores_configured_stop_pattern() {
    assert!(project_local_failure_health(
        None,
        "openai:chat",
        LocalFailoverClassification::StopErrorPattern,
        400,
        1_760_000_000,
    )
    .is_none());
}

#[test]
fn failure_projection_ignores_client_bad_request() {
    assert!(project_local_failure_health(
        None,
        "openai:chat",
        LocalFailoverClassification::RetryUpstreamFailure,
        400,
        1_760_000_000,
    )
    .is_none());
}

#[test]
fn success_projection_resets_only_target_format() {
    let projected = project_local_success_health(
        Some(&json!({
            "openai:chat": {
                "health_score": 0.4,
                "consecutive_failures": 3,
                "last_failure_at": "2026-01-01T00:00:00+00:00"
            },
            "openai:responses": {
                "health_score": 0.8,
                "consecutive_failures": 1,
                "last_failure_at": "2026-01-02T00:00:00+00:00"
            }
        })),
        "openai:chat",
    )
    .expect("projection should exist");

    assert_eq!(
        projected["openai:chat"],
        json!({
            "health_score": 1.0,
            "consecutive_failures": 0,
            "last_failure_at": Value::Null,
        })
    );
    assert_eq!(projected["openai:responses"]["health_score"], json!(0.8));
}

#[test]
fn circuit_open_projection_sets_probe_deadline() {
    let projected = project_local_key_circuit_open(
        None,
        "openai:chat",
        "account_deactivated_401",
        1_760_000_000,
        32,
    )
    .expect("projection should exist");

    assert_eq!(projected["openai:chat"]["open"], json!(true));
    assert_eq!(
        projected["openai:chat"]["reason"],
        json!("account_deactivated_401")
    );
    assert_eq!(
        projected["openai:chat"]["next_probe_at_unix_secs"],
        json!(1_760_000_060u64)
    );
    assert_eq!(projected["openai:chat"]["probe_interval_minutes"], json!(1));
}

#[test]
fn consecutive_failure_circuit_opens_after_threshold_and_backs_off() {
    let before_threshold =
        project_local_key_circuit_failure(None, "openai:chat", 1_760_000_000, 7, 32)
            .expect("projection should exist");
    assert_eq!(before_threshold["openai:chat"]["open"], json!(false));

    let opened = project_local_key_circuit_failure(
        Some(&before_threshold),
        "openai:chat",
        1_760_000_060,
        8,
        32,
    )
    .expect("projection should exist");
    assert_eq!(opened["openai:chat"]["open"], json!(true));
    assert_eq!(
        opened["openai:chat"]["reason"],
        json!("consecutive_failures_8")
    );
    assert_eq!(opened["openai:chat"]["probe_interval_minutes"], json!(1));
    assert_eq!(
        opened["openai:chat"]["next_probe_at_unix_secs"],
        json!(1_760_000_120u64)
    );

    let backed_off =
        project_local_key_circuit_failure(Some(&opened), "openai:chat", 1_760_000_120, 9, 32)
            .expect("projection should exist");
    assert_eq!(
        backed_off["openai:chat"]["probe_interval_minutes"],
        json!(2)
    );
    assert_eq!(
        backed_off["openai:chat"]["next_probe_at_unix_secs"],
        json!(1_760_000_240u64)
    );
}

#[test]
fn circuit_closed_projection_resets_format_circuit() {
    let projected = project_local_key_circuit_closed(
        Some(&json!({
            "openai:chat": {
                "open": true,
                "reason": "account_deactivated_401",
                "next_probe_at_unix_secs": 1_760_001_920u64
            }
        })),
        "openai:chat",
    )
    .expect("projection should exist");

    assert_eq!(projected["openai:chat"]["open"], json!(false));
    assert_eq!(projected["openai:chat"]["reason"], Value::Null);
    assert_eq!(
        projected["openai:chat"]["next_probe_at_unix_secs"],
        Value::Null
    );
}
