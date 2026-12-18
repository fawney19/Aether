use std::collections::BTreeMap;

use super::{
    project_local_adaptive_rate_limit, project_local_adaptive_success,
    LocalAdaptiveRateLimitProjection,
};
use crate::execution::orchestration::LocalFailoverClassification;
use aether_data_contracts::repository::provider_catalog::StoredProviderCatalogKey;
use serde_json::{json, Value};

fn sample_adaptive_key() -> StoredProviderCatalogKey {
    let mut key = StoredProviderCatalogKey::new(
        "key-1".to_string(),
        "provider-1".to_string(),
        "adaptive".to_string(),
        "api_key".to_string(),
        None,
        true,
    )
    .expect("key should build");
    key.rpm_limit = None;
    key
}

fn assert_rpm_projection(projection: &LocalAdaptiveRateLimitProjection) {
    assert_eq!(projection.last_429_type, "rpm");
    assert_eq!(projection.utilization_samples, Some(json!([])));
    assert!(projection.adjustment_history.is_some());
}

#[test]
fn rate_limit_projection_increments_adaptive_rpm_observation() {
    let mut key = sample_adaptive_key();
    key.rpm_429_count = Some(2);

    let projection = project_local_adaptive_rate_limit(
        &key,
        LocalFailoverClassification::RetryUpstreamFailure,
        429,
        Some(19),
        None,
        1_760_000_000,
    )
    .expect("projection should exist");

    assert_rpm_projection(&projection);
    assert_eq!(projection.rpm_429_count, 3);
    assert_eq!(projection.last_429_at_unix_secs, 1_760_000_000);
    assert_eq!(projection.learned_rpm_limit, None);
    assert_eq!(projection.status_snapshot["observation_count"], json!(1));
    assert_eq!(
        projection.status_snapshot["learning_confidence"],
        json!(0.0)
    );
    assert_eq!(
        projection.status_snapshot["enforcement_active"],
        json!(false)
    );
}

#[test]
fn rate_limit_projection_ignores_fixed_limit_keys() {
    let mut key = sample_adaptive_key();
    key.rpm_limit = Some(20);

    assert!(project_local_adaptive_rate_limit(
        &key,
        LocalFailoverClassification::RetryUpstreamFailure,
        429,
        Some(10),
        None,
        1_760_000_000,
    )
    .is_none());
}

#[test]
fn rate_limit_projection_ignores_non_rate_limit_failures() {
    let key = sample_adaptive_key();

    assert!(project_local_adaptive_rate_limit(
        &key,
        LocalFailoverClassification::RetryUpstreamFailure,
        503,
        Some(10),
        None,
        1_760_000_000,
    )
    .is_none());
}

#[test]
fn rate_limit_projection_learns_limit_from_consistent_headers() {
    let mut key = sample_adaptive_key();
    key.adjustment_history = Some(json!([
        {
            "type": "429_observation",
            "timestamp": "2026-04-19T00:00:00Z",
            "current_rpm": 44,
            "upstream_limit": 40
        }
    ]));
    let headers = BTreeMap::from([("x-ratelimit-limit-requests".to_string(), "42".to_string())]);

    let projection = project_local_adaptive_rate_limit(
        &key,
        LocalFailoverClassification::RetryUpstreamFailure,
        429,
        Some(45),
        Some(&headers),
        1_760_000_000,
    )
    .expect("projection should exist");

    assert_rpm_projection(&projection);
    assert_eq!(projection.rpm_429_count, 1);
    assert_eq!(projection.learned_rpm_limit, Some(38));
    assert_eq!(projection.last_rpm_peak, Some(42));
    assert_eq!(
        projection.status_snapshot["header_observation_count"],
        json!(2)
    );
    assert_eq!(
        projection.status_snapshot["latest_upstream_limit"],
        json!(42)
    );
    assert_eq!(
        projection.status_snapshot["learning_confidence"],
        json!(0.8)
    );
    assert_eq!(
        projection.status_snapshot["enforcement_active"],
        json!(true)
    );
    assert_eq!(
        projection
            .adjustment_history
            .as_ref()
            .and_then(Value::as_array)
            .map(|items| items.len()),
        Some(3)
    );
}

#[test]
fn rate_limit_projection_learns_limit_from_consistent_local_observations() {
    let mut key = sample_adaptive_key();
    key.adjustment_history = Some(json!([
        {
            "type": "429_observation",
            "timestamp": "2026-04-19T00:00:00Z",
            "current_rpm": 20,
            "upstream_limit": null
        },
        {
            "type": "429_observation",
            "timestamp": "2026-04-19T00:01:00Z",
            "current_rpm": 22,
            "upstream_limit": null
        }
    ]));

    let projection = project_local_adaptive_rate_limit(
        &key,
        LocalFailoverClassification::RetryUpstreamFailure,
        429,
        Some(21),
        None,
        1_760_000_000,
    )
    .expect("projection should exist");

    assert_eq!(projection.learned_rpm_limit, Some(18));
    assert_eq!(projection.last_rpm_peak, Some(21));
    assert_eq!(
        projection.status_snapshot["learning_confidence"],
        json!(0.6)
    );
    assert_eq!(
        projection.status_snapshot["enforcement_active"],
        json!(true)
    );
}

#[test]
fn rate_limit_projection_records_429_as_rpm_observation() {
    let mut key = sample_adaptive_key();
    key.learned_rpm_limit = Some(100);

    let projection = project_local_adaptive_rate_limit(
        &key,
        LocalFailoverClassification::RetryUpstreamFailure,
        429,
        Some(110),
        None,
        1_760_000_000,
    )
    .expect("projection should exist");

    assert_eq!(projection.last_429_type, "rpm");
    assert_eq!(projection.rpm_429_count, 1);
    assert_eq!(projection.learned_rpm_limit, Some(100));
    assert_eq!(
        projection
            .adjustment_history
            .as_ref()
            .and_then(Value::as_array)
            .map(|items| items.len()),
        Some(1)
    );
}

#[test]
fn adaptive_success_projection_expands_limit_for_high_utilization() {
    let mut key = sample_adaptive_key();
    key.learned_rpm_limit = Some(20);
    key.last_rpm_peak = Some(25);
    key.last_429_at_unix_secs = Some(1_759_999_000);
    key.adjustment_history = Some(json!([
        {
            "timestamp": "2026-04-19T00:00:00Z",
            "old_limit": 0,
            "new_limit": 20,
            "reason": "rpm_429",
            "confidence": 0.8
        }
    ]));
    key.utilization_samples = Some(json!([
        {"ts": 1759999960, "util": 0.90},
        {"ts": 1759999970, "util": 0.95},
        {"ts": 1759999980, "util": 0.85},
        {"ts": 1759999990, "util": 0.80}
    ]));

    let projection =
        project_local_adaptive_success(&key, 19, 1_760_000_000).expect("projection should exist");

    assert_eq!(projection.learned_rpm_limit, Some(25));
    assert_eq!(projection.utilization_samples, Some(json!([])));
    assert_eq!(
        projection
            .adjustment_history
            .as_ref()
            .and_then(Value::as_array)
            .and_then(|items| items.last())
            .and_then(Value::as_object)
            .and_then(|record| record.get("reason"))
            .and_then(Value::as_str),
        Some("high_utilization")
    );
}

#[test]
fn adaptive_success_projection_ignores_low_confidence_learning() {
    let mut key = sample_adaptive_key();
    key.learned_rpm_limit = Some(20);
    key.adjustment_history = Some(json!([
        {
            "timestamp": "2026-04-19T00:00:00Z",
            "old_limit": 0,
            "new_limit": 20,
            "reason": "rpm_429",
            "confidence": 0.55
        }
    ]));
    key.last_429_at_unix_secs = Some(1_760_000_000);

    assert!(project_local_adaptive_success(&key, 18, 1_760_000_000).is_none());
}
