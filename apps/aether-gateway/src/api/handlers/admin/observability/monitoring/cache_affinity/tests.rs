use super::{
    admin_monitoring_scheduler_affinity_record_from_raw, parse_admin_monitoring_cache_affinity_key,
    parse_admin_monitoring_scheduler_affinity_key,
};
use serde_json::json;

#[test]
fn parses_legacy_scheduler_affinity_key_with_multi_segment_api_format() {
    let parsed = parse_admin_monitoring_scheduler_affinity_key(
        "scheduler_affinity:user-key-1:openai:chat:gpt-4.1",
    )
    .expect("legacy scheduler key should parse");

    assert_eq!(parsed.affinity_key, "user-key-1");
    assert_eq!(parsed.api_format, "openai:chat");
    assert_eq!(parsed.model_name, "gpt-4.1");
    assert_eq!(parsed.client_family, None);
    assert_eq!(parsed.session_hash, None);
}

#[test]
fn parses_v2_scheduler_affinity_key_with_client_family() {
    let parsed = parse_admin_monitoring_scheduler_affinity_key(
            "scheduler_affinity:v2:user-key-1:openai:responses:gpt-5.5:codex:d35efdccd572e9c5430e17d663dfde4cce83ea7e6665ac332f565780c98b1dff",
        )
        .expect("v2 scheduler key should parse");

    assert_eq!(parsed.affinity_key, "user-key-1");
    assert_eq!(parsed.api_format, "openai:responses");
    assert_eq!(parsed.model_name, "gpt-5.5");
    assert_eq!(parsed.client_family.as_deref(), Some("codex"));
    assert_eq!(
        parsed.session_hash.as_deref(),
        Some("d35efdccd572e9c5430e17d663dfde4cce83ea7e6665ac332f565780c98b1dff")
    );
}

#[test]
fn parses_v2_scheduler_affinity_key_for_openai_search() {
    let parsed = parse_admin_monitoring_scheduler_affinity_key(
        "scheduler_affinity:v2:user-key-1:openai:search:gpt-5.6-sol:codex:sessionhash",
    )
    .expect("Search scheduler key should parse");

    assert_eq!(parsed.affinity_key, "user-key-1");
    assert_eq!(parsed.api_format, "openai:search");
    assert_eq!(parsed.model_name, "gpt-5.6-sol");
    assert_eq!(parsed.client_family.as_deref(), Some("codex"));
    assert_eq!(parsed.session_hash.as_deref(), Some("sessionhash"));
}

#[test]
fn parses_v2_scheduler_affinity_key_with_three_segment_api_format() {
    let parsed = parse_admin_monitoring_scheduler_affinity_key(
        "scheduler_affinity:v2:user-key-1:openai:responses:compact:gpt-5.5:opencode:sessionhash",
    )
    .expect("compact v2 scheduler key should parse");

    assert_eq!(parsed.affinity_key, "user-key-1");
    assert_eq!(parsed.api_format, "openai:responses:compact");
    assert_eq!(parsed.model_name, "gpt-5.5");
    assert_eq!(parsed.client_family.as_deref(), Some("opencode"));
    assert_eq!(parsed.session_hash.as_deref(), Some("sessionhash"));
}

#[test]
fn parses_scheduler_affinity_key_with_unregistered_two_segment_api_format() {
    let parsed = parse_admin_monitoring_scheduler_affinity_key(
        "scheduler_affinity:v2:user-key-1:openai:image:gpt-image-1:opencode:sessionhash",
    )
    .expect("image v2 scheduler key should parse");

    assert_eq!(parsed.affinity_key, "user-key-1");
    assert_eq!(parsed.api_format, "openai:image");
    assert_eq!(parsed.model_name, "gpt-image-1");
    assert_eq!(parsed.client_family.as_deref(), Some("opencode"));
    assert_eq!(parsed.session_hash.as_deref(), Some("sessionhash"));
}

#[test]
fn keeps_legacy_cache_affinity_single_segment_api_format() {
    let parsed =
        parse_admin_monitoring_cache_affinity_key("cache_affinity:user-key-1:openai:model-alpha")
            .expect("cache affinity key should parse");

    assert_eq!(parsed.affinity_key, "user-key-1");
    assert_eq!(parsed.api_format, "openai");
    assert_eq!(parsed.model_name, "model-alpha");
}

#[test]
fn scheduler_raw_record_exposes_client_family_and_known_count() {
    let raw_value = json!({
        "provider_id": "provider-1",
        "endpoint_id": "endpoint-1",
        "key_id": "provider-key-1",
        "created_at": 1710000000u64,
        "expire_at": 1710000300u64,
        "request_count": 3u64,
    })
    .to_string();

    let record = admin_monitoring_scheduler_affinity_record_from_raw(
        "scheduler_affinity:v2:user-key-1:openai:responses:gpt-5.5:codex:sessionhash",
        &raw_value,
    )
    .expect("raw scheduler affinity should parse");

    assert_eq!(record.affinity_key, "user-key-1");
    assert_eq!(record.api_format, "openai:responses");
    assert_eq!(record.model_name, "gpt-5.5");
    assert_eq!(record.client_family.as_deref(), Some("codex"));
    assert_eq!(record.session_hash.as_deref(), Some("sessionhash"));
    assert_eq!(record.request_count, 3);
    assert!(record.request_count_known);
}

#[test]
fn scheduler_raw_record_treats_zero_request_count_as_known() {
    let raw_value = json!({
        "provider_id": "provider-1",
        "endpoint_id": "endpoint-1",
        "key_id": "provider-key-1",
        "created_at": 1710000000u64,
        "expire_at": 1710000300u64,
        "request_count": 0u64,
    })
    .to_string();

    let record = admin_monitoring_scheduler_affinity_record_from_raw(
        "scheduler_affinity:v2:user-key-1:openai:responses:gpt-5.5:codex:sessionhash",
        &raw_value,
    )
    .expect("raw scheduler affinity should parse");

    assert_eq!(record.request_count, 0);
    assert!(record.request_count_known);
}
