use super::*;
use aether_data_contracts::repository::usage::{StoredUsageAnalytics, UsageAnalyticsMetrics};

#[test]
fn recent_activity_reports_one_minute_rates_without_inventing_missing_tokens() {
    let mut snapshot = StoredUsageAnalytics {
        summary: UsageAnalyticsMetrics {
            request_count: 120,
            usage_available_count: 120,
            total_tokens: 4200,
            ..Default::default()
        },
        ..Default::default()
    };
    let value = recent_activity_data(&snapshot);
    assert_eq!(value["window_seconds"], 60);
    assert_eq!(value["requests_per_second"], 2.0);
    assert_eq!(value["requests_per_minute"], 120);
    assert_eq!(value["tokens_per_minute"], 4200);
    snapshot.summary.usage_available_count = 0;
    assert!(recent_activity_data(&snapshot)["tokens_per_minute"].is_null());
    snapshot.summary = UsageAnalyticsMetrics::default();
    assert_eq!(recent_activity_data(&snapshot)["tokens_per_minute"], 0);
}
