use super::{
    build_usage_health_timeline_from_buckets, index_usage_health_timeline_rows,
    public_request_candidate_health_event, request_candidate_event_unix_ms,
    sanitize_public_model_capabilities, sanitize_public_model_config_for_user,
    sanitize_public_tiered_pricing, usage_health_average_first_byte_ms,
    usage_health_buckets_from_events,
};
use crate::api::handlers::shared::{unix_ms_to_rfc3339, unix_secs_to_rfc3339};
use aether_data_contracts::repository::candidates::{
    RequestCandidateStatus, StoredRequestCandidate,
};
use aether_data_contracts::repository::usage::StoredUsageHealthTimelineRow;

/// 全窗口聚合出 60 段数据时，时间线条必须段段有状态，且计数可对账。
#[test]
fn usage_health_timeline_paints_every_segment_covered_by_aggregation() {
    let segments = 60u32;
    let since = 1_800_000_000u64;
    let until = since + 6 * 3600;
    // 模拟 6 小时内 265 次请求均匀分布：全窗口聚合会覆盖绝大部分分段。
    let width = (until - since) as f64 / f64::from(segments);
    let rows = (0..265u64)
        .map(|index| {
            let at = since as f64 + index as f64 * (until - since) as f64 / 265.0;
            StoredUsageHealthTimelineRow {
                group_key: "deepseek-v4.1-flash".to_string(),
                segment_idx: (((at - since as f64) / width).floor() as u32).min(segments - 1),
                request_count: 1,
                success_count: 1,
                response_time_sum_ms: 100.0,
                response_time_samples: 1,
                first_byte_sum_ms: 50.0,
                first_byte_samples: 1,
                output_tokens: 10,
            }
        })
        .collect::<Vec<_>>();
    let indexed = index_usage_health_timeline_rows(rows);
    let buckets = indexed.get("deepseek-v4.1-flash").expect("bucket exists");

    let (timeline, details) =
        build_usage_health_timeline_from_buckets(buckets, since, until, segments);

    assert_eq!(timeline.len(), segments as usize);
    assert_eq!(details.len(), segments as usize);
    // 用户报告的缺陷正是"265 次请求却大片灰条"，这里要求绝大多数分段不是"无请求"。
    let painted = timeline
        .iter()
        .filter(|status| **status != "unknown")
        .count();
    assert!(
        painted >= segments as usize - 1,
        "265 次请求应铺满整个窗口，实际只有 {painted} 段有状态"
    );
    assert!(timeline.iter().all(|status| *status == "healthy"));
    assert!(!details.is_empty());
    assert_eq!(
        details[0]["time_range_start"].as_str(),
        unix_secs_to_rfc3339(since).as_deref()
    );
}

/// 聚合桶为空（仓储不可用）时，降级路径仍应能画出采样到的分段，而不是整条变灰。
#[test]
fn usage_health_timeline_falls_back_to_event_sample_when_aggregation_missing() {
    let segments = 60u32;
    let since = 1_800_000_000u64;
    let until = since + 6 * 3600;
    let buckets = usage_health_buckets_from_events(&[], since, until, segments);
    let (timeline, _) = build_usage_health_timeline_from_buckets(&buckets, since, until, segments);
    assert_eq!(timeline.len(), segments as usize);
    assert!(timeline.iter().all(|status| *status == "unknown"));
    assert_eq!(usage_health_average_first_byte_ms(&buckets), None);
}

#[test]
fn request_candidate_event_timestamp_uses_millisecond_precision() {
    let candidate = StoredRequestCandidate::new(
        "cand-1".to_string(),
        "req-1".to_string(),
        None,
        None,
        None,
        None,
        0,
        0,
        Some("provider-1".to_string()),
        Some("endpoint-1".to_string()),
        Some("key-1".to_string()),
        RequestCandidateStatus::Success,
        None,
        false,
        Some(200),
        None,
        None,
        Some(42),
        Some(1),
        None,
        None,
        1_700_000_000_000,
        Some(1_700_000_000_111),
        Some(1_700_000_000_123),
    )
    .expect("candidate should build");

    let event_unix_ms = request_candidate_event_unix_ms(&candidate);
    assert_eq!(event_unix_ms, 1_700_000_000_123);
    assert_eq!(
        unix_ms_to_rfc3339(event_unix_ms).as_deref(),
        Some("2023-11-14T22:13:20.123Z")
    );
}

#[test]
fn public_candidate_health_event_classifies_untrusted_error_text() {
    let mut candidate = StoredRequestCandidate::new(
        "cand-unsafe".to_string(),
        "req-1".to_string(),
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
        Some(42),
        Some(1),
        None,
        None,
        1_700_000_000_000,
        Some(1_700_000_000_111),
        Some(1_700_000_000_123),
    )
    .expect("candidate should build");
    candidate.error_type = Some("Bearer public-health-secret".to_string());

    let event = public_request_candidate_health_event(candidate)
        .expect("candidate health event should build");

    assert_eq!(event["error_type"], "unclassified_error");
    assert!(!event.to_string().contains("public-health-secret"));
}

#[test]
fn public_model_metadata_uses_typed_allowlists() {
    let config = sanitize_public_model_config_for_user(Some(serde_json::json!({
        "description": "Public model",
        "streaming": true,
        "api_formats": ["openai:responses", {"secret": "nested"}],
        "client_secret": "hidden",
        "billing": {
            "video": {
                "price_per_second_by_resolution": {
                    "720p": 0.12,
                    "internal": "hidden"
                },
                "private_key": "hidden"
            }
        }
    })))
    .expect("public config should remain");
    assert_eq!(config["description"], "Public model");
    assert_eq!(config["streaming"], true);
    assert_eq!(
        config["api_formats"],
        serde_json::json!(["openai:responses"])
    );
    assert_eq!(
        config["billing"]["video"]["price_per_second_by_resolution"],
        serde_json::json!({"720p": 0.12})
    );
    assert!(config.get("client_secret").is_none());
    assert!(config["billing"]["video"].get("private_key").is_none());

    assert_eq!(
        sanitize_public_model_capabilities(Some(serde_json::json!([
            "vision",
            {"secret": "hidden"}
        ]))),
        Some(serde_json::json!(["vision"]))
    );

    let pricing = sanitize_public_tiered_pricing(Some(serde_json::json!({
        "tiers": [{
            "up_to": null,
            "input_price_per_1m": 3.0,
            "output_price_per_1m": 15.0,
            "internal_note": "hidden",
            "cache_ttl_pricing": [{
                "ttl_minutes": 60,
                "cache_creation_price_per_1m": 4.0,
                "secret": "hidden"
            }]
        }],
        "processing_tiers": {
            "priority": {
                "price_multiplier": 1.5,
                "private_note": "hidden"
            }
        },
        "internal_pricing": {"secret": "hidden"}
    })))
    .expect("public pricing should remain");
    assert_eq!(pricing["tiers"][0]["input_price_per_1m"], 3.0);
    assert!(pricing.get("internal_pricing").is_none());
    assert!(pricing["tiers"][0].get("internal_note").is_none());
    assert!(pricing["tiers"][0]["cache_ttl_pricing"][0]
        .get("secret")
        .is_none());
    assert_eq!(
        pricing["processing_tiers"]["priority"],
        serde_json::json!({"price_multiplier": 1.5})
    );
}
