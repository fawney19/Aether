use super::*;
use serde_json::json;

#[test]
fn provider_response_observation_is_first_write_wins() {
    let first_headers =
        BTreeMap::from([("x-codex-primary-used-percent".to_string(), "10".to_string())]);
    let second_headers =
        BTreeMap::from([("x-codex-primary-used-percent".to_string(), "20".to_string())]);

    let report_context = attach_provider_response_headers_to_report_context(
        Some(json!("seed-value")),
        &first_headers,
        100,
        200,
        "observation-1",
    );
    let report_context = attach_provider_response_headers_to_report_context(
        report_context,
        &second_headers,
        300,
        400,
        "observation-2",
    )
    .expect("report context should exist");

    assert_eq!(report_context["seed"], json!("seed-value"));
    assert_eq!(
        report_context["provider_response_headers"]["x-codex-primary-used-percent"],
        json!("10")
    );
    assert_eq!(
        report_context["provider_request_started_at_unix_ms"],
        json!(100)
    );
    assert_eq!(
        report_context["provider_response_headers_observed_at_unix_ms"],
        json!(200)
    );
    assert_eq!(
        report_context["provider_request_order_id"],
        json!("observation-1")
    );
}

#[test]
fn provider_response_observation_does_not_complete_a_partial_triplet() {
    let report_context = attach_provider_response_headers_to_report_context(
        Some(json!({"provider_response_headers": {"x-existing": "1"}})),
        &BTreeMap::from([("x-new".to_string(), "2".to_string())]),
        300,
        400,
        "observation-2",
    )
    .expect("report context should exist");

    assert_eq!(
        report_context["provider_response_headers"]["x-existing"],
        json!("1")
    );
    assert!(report_context
        .get("provider_request_started_at_unix_ms")
        .is_none());
    assert!(report_context
        .get("provider_response_headers_observed_at_unix_ms")
        .is_none());
    assert!(report_context.get("provider_request_order_id").is_none());
}
