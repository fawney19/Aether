use std::time::Duration;

use aether_contracts::{ExecutionPlan, RequestBody};
use serde_json::json;

use super::*;

fn test_plan(url: &str) -> ExecutionPlan {
    ExecutionPlan {
        target: Default::default(),
        request_id: "req-upstream-target".to_string(),
        candidate_id: Some("cand-upstream-target".to_string()),
        provider_name: Some("provider".to_string()),
        provider_id: "provider_id".to_string(),
        endpoint_id: "endpoint_id".to_string(),
        key_id: "key_id".to_string(),
        method: "POST".to_string(),
        url: url.to_string(),
        headers: Default::default(),
        content_type: Some("application/json".to_string()),
        content_encoding: None,
        body: RequestBody::from_json(json!({"stream": true})),
        stream: true,
        client_api_format: "openai".to_string(),
        provider_api_format: "openai".to_string(),
        model_name: Some("model".to_string()),
        proxy: None,
        transport_profile: None,
        timeouts: None,
    }
}

#[test]
fn upstream_target_key_ignores_path_and_query() {
    let left = test_plan("http://127.0.0.1:18181/v1/chat/completions?x=1");
    let right = test_plan("http://127.0.0.1:18181/v1/responses");

    assert_eq!(upstream_target_key(&left), upstream_target_key(&right));
}

#[test]
fn upstream_target_key_from_url_matches_plan_key_without_proxy() {
    let plan = test_plan("http://127.0.0.1:18181/v1/chat/completions?x=1");

    assert_eq!(
        upstream_target_key_from_url("http://127.0.0.1:18181/v1/responses", None)
            .expect("url should parse"),
        upstream_target_key(&plan)
    );
}

#[test]
fn upstream_target_key_from_url_includes_proxy() {
    assert_eq!(
        upstream_target_key_from_url(
            "https://api.example.com/v1/chat/completions?x=1",
            Some("http://proxy.internal:8080")
        )
        .expect("url should parse"),
        "https://api.example.com:443|proxy=http://proxy.internal:8080"
    );
}

#[test]
fn upstream_target_key_strips_proxy_credentials_and_url_components() {
    let key = upstream_target_key_from_url(
            "https://api.example.com/v1/chat/completions?api_key=upstream-secret#fragment",
            Some("http://proxy-user:proxy-password@proxy.internal:8080/connect?token=proxy-secret#secret"),
        )
        .expect("url should parse");

    assert_eq!(
        key,
        "https://api.example.com:443|proxy=http://proxy.internal:8080"
    );
    assert!(!key.contains("proxy-user"));
    assert!(!key.contains("proxy-password"));
    assert!(!key.contains("proxy-secret"));
    assert!(!key.contains("upstream-secret"));
}

#[test]
fn fallback_target_key_hashes_unparsed_url_and_identifiers() {
    let mut plan = test_plan("not a valid https://user:password@example.test/?key=secret");
    plan.provider_id = "provider-secret".to_string();
    plan.endpoint_id = "endpoint-secret".to_string();

    let key = upstream_target_key(&plan);

    assert!(key.starts_with("unparsed|provider_sha256="));
    assert!(!key.contains("provider-secret"));
    assert!(!key.contains("endpoint-secret"));
    assert!(!key.contains("password"));
    assert!(!key.contains("key=secret"));
    assert!(key.len() <= 160);
}

#[test]
fn proxy_identity_handles_ipv6_without_ambiguity() {
    assert_eq!(
        safe_proxy_origin("http://user:pass@[2001:db8::1]:8080/path"),
        "http://[2001:db8::1]:8080"
    );
}

#[test]
fn target_queue_budget_defaults_to_short_budget() {
    assert_eq!(
        target_queue_budget(Duration::from_millis(250)),
        Duration::from_millis(DEFAULT_TARGET_QUEUE_BUDGET_MS)
    );
}

#[tokio::test]
async fn acquire_times_out_when_target_gate_is_saturated() {
    let admission = UpstreamTargetAdmission::new(Some(1), Duration::from_millis(1));
    let plan = test_plan("http://127.0.0.1:18181/v1/chat/completions");
    let _first = admission
        .acquire(&plan, "trace-upstream-target")
        .await
        .expect("first acquire should succeed")
        .expect("gate enabled");

    let err = admission
        .acquire(&plan, "trace-upstream-target")
        .await
        .expect_err("second acquire should time out");

    assert!(matches!(
        err,
        GatewayError::AdmissionTimeout {
            gate: "gateway_upstream_target",
            ..
        }
    ));
    let snapshot = admission
        .snapshot_for_plan(&plan)
        .expect("target snapshot should exist");
    assert_eq!(snapshot.in_flight, 1);
    assert_eq!(snapshot.selected_total, 2);
    assert_eq!(snapshot.saturated_total, 1);
}

#[test]
fn try_acquire_returns_none_when_target_is_saturated() {
    let admission = UpstreamTargetAdmission::new(Some(1), Duration::from_millis(1));
    let plan = test_plan("http://127.0.0.1:18181/v1/chat/completions");
    let _first = admission
        .try_acquire_for_plan(&plan)
        .expect("first try acquire should not error")
        .expect("first permit should be acquired");

    assert!(admission
        .try_acquire_for_plan(&plan)
        .expect("saturated try acquire should not error")
        .is_none());

    let snapshot = admission
        .snapshot_for_plan(&plan)
        .expect("target snapshot should exist");
    assert_eq!(snapshot.in_flight, 1);
    assert_eq!(snapshot.selected_total, 2);
    assert_eq!(snapshot.saturated_total, 1);
    let samples = admission.metric_samples();
    assert!(samples
        .iter()
        .any(|sample| sample.name == "upstream_target_selected_total"));
    assert!(samples
        .iter()
        .any(|sample| sample.name == "upstream_target_saturated_total"));
}

#[test]
fn preselect_records_selection_pressure_before_acquire() {
    let admission = UpstreamTargetAdmission::new(Some(10), Duration::from_millis(1));
    let target = "http://127.0.0.1:18181|proxy=-";

    admission.record_preselect_for_target_key(target);
    admission.record_preselect_for_target_key(target);

    let snapshot = admission
        .snapshot_for_target_key(target)
        .expect("target snapshot should exist");
    assert_eq!(snapshot.in_flight, 0);
    assert_eq!(snapshot.raw_seen_total, 0);
    assert_eq!(snapshot.preselect_total, 2);
    assert_eq!(snapshot.selected_total, 0);
    assert_eq!(snapshot.selection_pressure_total, 2);
}

#[test]
fn raw_seen_records_target_without_acquire() {
    let admission = UpstreamTargetAdmission::new(Some(10), Duration::from_millis(1));
    let target = "http://127.0.0.1:18182|proxy=-";

    admission.record_raw_seen_for_target_key(target);

    let snapshot = admission
        .snapshot_for_target_key(target)
        .expect("target snapshot should exist");
    assert_eq!(snapshot.in_flight, 0);
    assert_eq!(snapshot.raw_seen_total, 1);
    assert_eq!(snapshot.preselect_total, 0);
    assert_eq!(snapshot.selected_total, 0);
}
