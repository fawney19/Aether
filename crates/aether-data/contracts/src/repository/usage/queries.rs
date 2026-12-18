#[derive(Debug, Clone, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub struct UsageAuditListQuery {
    #[serde(default)]
    pub slow_threshold_ms: Option<u64>,
    #[serde(default)]
    pub endpoint_kind: Option<String>,
    #[serde(default)]
    pub request_type: Option<String>,
    #[serde(default)]
    pub has_format_conversion: Option<bool>,
    #[serde(default)]
    pub provider_id: Option<String>,
    #[serde(default)]
    pub api_key_id: Option<String>,
    #[serde(default)]
    pub request_id: Option<String>,
    #[serde(default)]
    pub attribution_kind: Option<String>,
    #[serde(default)]
    pub actor_user_id: Option<String>,
    pub created_from_unix_secs: Option<u64>,
    pub created_until_unix_secs: Option<u64>,
    pub user_id: Option<String>,
    pub provider_name: Option<String>,
    pub model: Option<String>,
    pub api_format: Option<String>,
    pub client_family: Option<String>,
    pub exclude_unknown_model_or_provider: bool,
    pub statuses: Option<Vec<String>>,
    pub exclude_status_codes: Vec<u16>,
    pub is_stream: Option<bool>,
    pub is_websocket: Option<bool>,
    pub error_only: bool,
    pub limit: Option<usize>,
    pub offset: Option<usize>,
    pub newest_first: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub struct UsageAuditKeywordSearchQuery {
    /// Match the population of the personal dashboard, before count and pagination.
    #[serde(default)]
    pub dashboard_only: bool,
    #[serde(default)]
    pub slow_threshold_ms: Option<u64>,
    #[serde(default)]
    pub endpoint_kind: Option<String>,
    #[serde(default)]
    pub request_type: Option<String>,
    #[serde(default)]
    pub has_format_conversion: Option<bool>,
    #[serde(default)]
    pub provider_id: Option<String>,
    #[serde(default)]
    pub api_key_id: Option<String>,
    #[serde(default)]
    pub request_id: Option<String>,
    #[serde(default)]
    pub attribution_kind: Option<String>,
    #[serde(default)]
    pub actor_user_id: Option<String>,
    pub created_from_unix_secs: Option<u64>,
    pub created_until_unix_secs: Option<u64>,
    pub user_id: Option<String>,
    pub provider_name: Option<String>,
    pub model: Option<String>,
    pub api_format: Option<String>,
    pub client_family: Option<String>,
    pub exclude_unknown_model_or_provider: bool,
    pub statuses: Option<Vec<String>>,
    pub exclude_status_codes: Vec<u16>,
    pub is_stream: Option<bool>,
    pub is_websocket: Option<bool>,
    pub error_only: bool,
    pub keywords: Vec<String>,
    pub matched_user_ids_by_keyword: Vec<Vec<String>>,
    pub auth_user_reader_available: bool,
    pub matched_api_key_ids_by_keyword: Vec<Vec<String>>,
    pub auth_api_key_reader_available: bool,
    pub username_keyword: Option<String>,
    pub matched_user_ids_for_username: Vec<String>,
    pub limit: Option<usize>,
    pub offset: Option<usize>,
    pub newest_first: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UsageAuditAggregationGroupBy {
    Model,
    Provider,
    ApiFormat,
    User,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct UsageAuditAggregationQuery {
    pub created_from_unix_secs: u64,
    pub created_until_unix_secs: u64,
    pub group_by: UsageAuditAggregationGroupBy,
    pub limit: usize,
    pub exclude_reserved_provider_labels: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub struct UsageAuditSummaryQuery {
    /// Optional provider-name allowlist, intersected with provider_name; empty matches nothing.
    #[serde(default)]
    pub provider_names: Option<Vec<String>>,
    pub created_from_unix_secs: u64,
    pub created_until_unix_secs: u64,
    pub user_id: Option<String>,
    /// Optional bulk user scope used by current user-group reporting.
    /// An empty list intentionally matches no usage rows.
    pub user_ids: Option<Vec<String>>,
    pub provider_name: Option<String>,
    pub model: Option<String>,
}

#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct StoredUsageAuditAggregation {
    pub group_key: String,
    pub display_name: Option<String>,
    pub secondary_name: Option<String>,
    pub request_count: u64,
    pub total_tokens: u64,
    pub output_tokens: u64,
    pub effective_input_tokens: u64,
    pub total_input_context: u64,
    pub cache_creation_tokens: u64,
    pub cache_creation_ephemeral_5m_tokens: u64,
    pub cache_creation_ephemeral_1h_tokens: u64,
    pub cache_read_tokens: u64,
    pub total_cost_usd: f64,
    pub actual_total_cost_usd: f64,
    pub avg_response_time_ms: Option<f64>,
    pub success_count: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Default, serde::Serialize, serde::Deserialize)]
pub struct StoredUsageAuditSummary {
    pub total_requests: u64,
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub recorded_total_tokens: u64,
    pub cache_creation_tokens: u64,
    pub cache_creation_ephemeral_5m_tokens: u64,
    pub cache_creation_ephemeral_1h_tokens: u64,
    pub cache_read_tokens: u64,
    pub total_cost_usd: f64,
    pub actual_total_cost_usd: f64,
    pub cache_creation_cost_usd: f64,
    pub cache_read_cost_usd: f64,
    pub total_response_time_ms: f64,
    pub error_requests: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub struct StoredUsageUserTotals {
    pub user_id: String,
    pub request_count: u64,
    pub total_tokens: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub struct UsageCacheHitSummaryQuery {
    pub created_from_unix_secs: u64,
    pub created_until_unix_secs: u64,
    pub user_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub struct StoredUsageCacheHitSummary {
    pub total_requests: u64,
    pub cache_hit_requests: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub struct UsageSettledCostSummaryQuery {
    pub created_from_unix_secs: u64,
    pub created_until_unix_secs: u64,
    pub user_id: Option<String>,
    pub api_key_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Default, serde::Serialize, serde::Deserialize)]
pub struct StoredUsageSettledCostSummary {
    pub total_cost_usd: f64,
    pub total_requests: u64,
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub cache_creation_tokens: u64,
    pub cache_read_tokens: u64,
    pub first_finalized_at_unix_secs: Option<u64>,
    pub last_finalized_at_unix_secs: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub struct UsageCacheAffinityHitSummaryQuery {
    pub created_from_unix_secs: u64,
    pub created_until_unix_secs: u64,
    pub user_id: Option<String>,
    pub api_key_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Default, serde::Serialize, serde::Deserialize)]
pub struct StoredUsageCacheAffinityHitSummary {
    pub total_requests: u64,
    pub requests_with_cache_hit: u64,
    pub input_tokens: u64,
    pub cache_read_tokens: u64,
    pub cache_creation_tokens: u64,
    pub total_input_context: u64,
    pub cache_read_cost_usd: f64,
    pub cache_creation_cost_usd: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UsageCacheAffinityIntervalGroupBy {
    #[default]
    User,
    ApiKey,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub struct UsageCacheAffinityIntervalQuery {
    pub created_from_unix_secs: u64,
    pub created_until_unix_secs: u64,
    pub group_by: UsageCacheAffinityIntervalGroupBy,
    pub user_id: Option<String>,
    pub api_key_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Default, serde::Serialize, serde::Deserialize)]
pub struct StoredUsageCacheAffinityIntervalRow {
    pub group_id: String,
    pub username: Option<String>,
    pub model: String,
    pub created_at_unix_secs: u64,
    pub interval_minutes: f64,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub struct UsageDashboardSummaryQuery {
    pub created_from_unix_secs: u64,
    pub created_until_unix_secs: u64,
    pub user_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Default, serde::Serialize, serde::Deserialize)]
pub struct StoredUsageDashboardSummary {
    pub total_requests: u64,
    pub input_tokens: u64,
    pub effective_input_tokens: u64,
    pub output_tokens: u64,
    pub total_tokens: u64,
    pub cache_creation_tokens: u64,
    pub cache_read_tokens: u64,
    pub total_input_context: u64,
    pub cache_creation_cost_usd: f64,
    pub cache_read_cost_usd: f64,
    pub total_cost_usd: f64,
    pub actual_total_cost_usd: f64,
    pub error_requests: u64,
    pub response_time_sum_ms: f64,
    pub response_time_samples: u64,
}

#[derive(Debug, Clone, PartialEq, Default, serde::Serialize, serde::Deserialize)]
pub struct StoredUsageDashboardStatsSummary {
    pub usage: StoredUsageDashboardSummary,
    pub cost_savings: StoredUsageCostSavingsSummary,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct UsageDashboardDailyBreakdownQuery {
    pub created_from_unix_secs: u64,
    pub created_until_unix_secs: u64,
    pub tz_offset_minutes: i32,
    pub user_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Default, serde::Serialize, serde::Deserialize)]
pub struct StoredUsageDashboardDailyBreakdownRow {
    pub date: String,
    pub model: String,
    pub provider: String,
    pub requests: u64,
    pub total_tokens: u64,
    pub total_cost_usd: f64,
    pub response_time_sum_ms: f64,
    pub response_time_samples: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct UsageDashboardProviderCountsQuery {
    pub created_from_unix_secs: u64,
    pub created_until_unix_secs: u64,
    pub user_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Default, serde::Serialize, serde::Deserialize)]
pub struct StoredUsageDashboardProviderCount {
    pub provider_name: String,
    pub request_count: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UsageBreakdownGroupBy {
    #[default]
    Model,
    Provider,
    ApiFormat,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub struct UsageBreakdownSummaryQuery {
    pub created_from_unix_secs: u64,
    pub created_until_unix_secs: u64,
    pub user_id: Option<String>,
    pub provider_name: Option<String>,
    pub model: Option<String>,
    pub api_format: Option<String>,
    pub exclude_status_codes: Vec<u16>,
    pub group_by: UsageBreakdownGroupBy,
}

#[derive(Debug, Clone, PartialEq, Default, serde::Serialize, serde::Deserialize)]
pub struct StoredUsageBreakdownSummaryRow {
    pub group_key: String,
    pub request_count: u64,
    pub input_tokens: u64,
    pub total_tokens: u64,
    pub output_tokens: u64,
    pub effective_input_tokens: u64,
    pub total_input_context: u64,
    pub cache_creation_tokens: u64,
    pub cache_creation_ephemeral_5m_tokens: u64,
    pub cache_creation_ephemeral_1h_tokens: u64,
    pub cache_read_tokens: u64,
    pub total_cost_usd: f64,
    pub actual_total_cost_usd: f64,
    pub success_count: u64,
    pub response_time_sum_ms: f64,
    pub response_time_samples: u64,
    pub overall_response_time_sum_ms: f64,
    pub overall_response_time_samples: u64,
}

/// 健康监控时间线条（History 状态条）的分组维度。
///
/// 与 `UsageBreakdownGroupBy` 分开，是因为时间线条只服务于健康监控卡片，
/// 且必须与模型/提供商卡片头部的全窗口统计口径保持一致。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UsageHealthTimelineGroupBy {
    #[default]
    Model,
    Provider,
    ApiFormat,
}

/// 按时间分桶聚合用量健康数据。
///
/// 关键点：这里必须在数据库侧完成分桶，不能改成"取最近 N 条事件再在内存里分桶"，
/// 否则高流量模型的时间线条会因为样本被截断而丢失历史时段（表现为大量"无请求"灰条）。
/// 过滤条件与 `UsageBreakdownSummaryQuery` 对齐：卡片头部的请求数来自该聚合，
/// 两者必须同源才能对账。
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct UsageHealthTimelineQuery {
    pub created_from_unix_secs: u64,
    pub created_until_unix_secs: u64,
    pub group_by: UsageHealthTimelineGroupBy,
    /// 需要统计的分组键（模型名、提供商名或 API 格式）。空列表表示不匹配任何记录。
    pub group_values: Vec<String>,
    /// 可选的范围过滤，用于"某提供商下的模型""某模型下的提供商"这类下钻视图。
    pub provider_name: Option<String>,
    pub model: Option<String>,
    pub api_format: Option<String>,
    pub segments: u32,
    pub exclude_status_codes: Vec<u16>,
}

/// 单个 (分组键, 时间分段) 桶的聚合结果。
#[derive(Debug, Clone, PartialEq, Default, serde::Serialize, serde::Deserialize)]
pub struct StoredUsageHealthTimelineRow {
    pub group_key: String,
    pub segment_idx: u32,
    pub request_count: u64,
    pub success_count: u64,
    /// 全部请求（不区分成功失败）的耗时之和与样本数。
    pub response_time_sum_ms: f64,
    pub response_time_samples: u64,
    pub first_byte_sum_ms: f64,
    pub first_byte_samples: u64,
    pub output_tokens: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub struct UsageMonitoringErrorCountQuery {
    pub created_from_unix_secs: u64,
    pub created_until_unix_secs: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub struct UsageMonitoringErrorListQuery {
    pub created_from_unix_secs: u64,
    pub created_until_unix_secs: u64,
    pub limit: Option<usize>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub struct UsageErrorDistributionQuery {
    pub created_from_unix_secs: u64,
    pub created_until_unix_secs: u64,
    pub tz_offset_minutes: i32,
}

#[derive(Debug, Clone, PartialEq, Default, serde::Serialize, serde::Deserialize)]
pub struct StoredUsageErrorDistributionRow {
    pub date: String,
    pub error_category: String,
    pub count: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub struct UsagePerformancePercentilesQuery {
    pub created_from_unix_secs: u64,
    pub created_until_unix_secs: u64,
    pub tz_offset_minutes: i32,
}

#[derive(Debug, Clone, PartialEq, Default, serde::Serialize, serde::Deserialize)]
pub struct StoredUsagePerformancePercentilesRow {
    pub date: String,
    pub p50_response_time_ms: Option<u64>,
    pub p90_response_time_ms: Option<u64>,
    pub p99_response_time_ms: Option<u64>,
    pub p50_first_byte_time_ms: Option<u64>,
    pub p90_first_byte_time_ms: Option<u64>,
    pub p99_first_byte_time_ms: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct UsageProviderPerformanceQuery {
    pub created_from_unix_secs: u64,
    pub created_until_unix_secs: u64,
    pub granularity: UsageTimeSeriesGranularity,
    pub tz_offset_minutes: i32,
    pub limit: usize,
    pub provider_id: Option<String>,
    pub model: Option<String>,
    pub api_format: Option<String>,
    pub endpoint_kind: Option<String>,
    pub is_stream: Option<bool>,
    pub has_format_conversion: Option<bool>,
    pub slow_threshold_ms: u64,
    #[serde(default = "default_usage_provider_performance_include_timeline")]
    pub include_timeline: bool,
}

fn default_usage_provider_performance_include_timeline() -> bool {
    true
}

#[derive(Debug, Clone, PartialEq, Default, serde::Serialize, serde::Deserialize)]
pub struct StoredUsageProviderPerformanceSummary {
    pub request_count: u64,
    pub success_count: u64,
    pub avg_output_tps: Option<f64>,
    pub avg_first_byte_time_ms: Option<f64>,
    pub avg_response_time_ms: Option<f64>,
    pub p90_response_time_ms: Option<u64>,
    pub p99_response_time_ms: Option<u64>,
    pub p90_first_byte_time_ms: Option<u64>,
    pub p99_first_byte_time_ms: Option<u64>,
    pub tps_sample_count: u64,
    pub response_time_sample_count: u64,
    pub first_byte_sample_count: u64,
    pub slow_request_count: u64,
}

#[derive(Debug, Clone, PartialEq, Default, serde::Serialize, serde::Deserialize)]
pub struct StoredUsageProviderPerformanceProviderRow {
    pub provider_id: String,
    pub provider: String,
    pub request_count: u64,
    pub success_count: u64,
    pub output_tokens: u64,
    pub avg_output_tps: Option<f64>,
    pub avg_first_byte_time_ms: Option<f64>,
    pub avg_response_time_ms: Option<f64>,
    pub p90_response_time_ms: Option<u64>,
    pub p99_response_time_ms: Option<u64>,
    pub p90_first_byte_time_ms: Option<u64>,
    pub p99_first_byte_time_ms: Option<u64>,
    pub tps_sample_count: u64,
    pub response_time_sample_count: u64,
    pub first_byte_sample_count: u64,
    pub slow_request_count: u64,
}

#[derive(Debug, Clone, PartialEq, Default, serde::Serialize, serde::Deserialize)]
pub struct StoredUsageProviderPerformanceTimelineRow {
    pub date: String,
    pub provider_id: String,
    pub provider: String,
    pub request_count: u64,
    pub success_count: u64,
    pub output_tokens: u64,
    pub avg_output_tps: Option<f64>,
    pub avg_first_byte_time_ms: Option<f64>,
    pub avg_response_time_ms: Option<f64>,
    pub slow_request_count: u64,
}

#[derive(Debug, Clone, PartialEq, Default, serde::Serialize, serde::Deserialize)]
pub struct StoredUsageProviderPerformance {
    pub summary: StoredUsageProviderPerformanceSummary,
    pub providers: Vec<StoredUsageProviderPerformanceProviderRow>,
    pub timeline: Vec<StoredUsageProviderPerformanceTimelineRow>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub struct UsageCostSavingsSummaryQuery {
    pub created_from_unix_secs: u64,
    pub created_until_unix_secs: u64,
    pub user_id: Option<String>,
    pub provider_name: Option<String>,
    pub model: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Default, serde::Serialize, serde::Deserialize)]
pub struct StoredUsageCostSavingsSummary {
    pub cache_read_tokens: u64,
    pub cache_read_cost_usd: f64,
    pub cache_creation_cost_usd: f64,
    pub estimated_full_cost_usd: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UsageTimeSeriesGranularity {
    Hour,
    Day,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct UsageTimeSeriesQuery {
    /// Optional provider-name allowlist, intersected with provider_name; empty matches nothing.
    #[serde(default)]
    pub provider_names: Option<Vec<String>>,
    pub created_from_unix_secs: u64,
    pub created_until_unix_secs: u64,
    pub granularity: UsageTimeSeriesGranularity,
    pub tz_offset_minutes: i32,
    pub user_id: Option<String>,
    /// Optional bulk user scope used by current user-group reporting.
    /// An empty list intentionally matches no usage rows.
    pub user_ids: Option<Vec<String>>,
    pub provider_name: Option<String>,
    pub model: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Default, serde::Serialize, serde::Deserialize)]
pub struct StoredUsageTimeSeriesBucket {
    pub bucket_key: String,
    pub total_requests: u64,
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub cache_creation_tokens: u64,
    pub cache_read_tokens: u64,
    pub total_cost_usd: f64,
    pub total_response_time_ms: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UsageLeaderboardGroupBy {
    Model,
    User,
    ApiKey,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct UsageLeaderboardQuery {
    /// Optional provider-name allowlist, intersected with provider_name; empty matches nothing.
    #[serde(default)]
    pub provider_names: Option<Vec<String>>,
    pub created_from_unix_secs: u64,
    pub created_until_unix_secs: u64,
    pub group_by: UsageLeaderboardGroupBy,
    pub user_id: Option<String>,
    /// Optional bulk user scope used by current user-group reporting.
    /// An empty list intentionally matches no usage rows.
    pub user_ids: Option<Vec<String>>,
    pub provider_name: Option<String>,
    pub model: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Default, serde::Serialize, serde::Deserialize)]
pub struct StoredUsageLeaderboardSummary {
    pub group_key: String,
    pub legacy_name: Option<String>,
    pub request_count: u64,
    pub total_tokens: u64,
    pub total_cost_usd: f64,
}

#[derive(Debug, Clone, PartialEq, Default, serde::Serialize, serde::Deserialize)]
pub struct UsageDailyHeatmapQuery {
    pub created_from_unix_secs: u64,
    pub user_id: Option<String>,
    /// Legacy flag used by admin and user heatmap callers.
    /// Both modes exclude non-finalized requests and placeholder providers; user callers also
    /// scope by `user_id` when provided.
    pub admin_mode: bool,
}

#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct StoredUsageDailySummary {
    /// Date as "YYYY-MM-DD"
    pub date: String,
    pub requests: u64,
    pub total_tokens: u64,
    pub total_cost_usd: f64,
    pub actual_total_cost_usd: f64,
}

#[cfg(test)]
mod tests {
    use super::UsageProviderPerformanceQuery;
    use serde_json::{json, Value};

    #[test]
    fn provider_performance_query_defaults_timeline_on_for_legacy_payloads() {
        let mut payload = json!({
            "created_from_unix_secs": 1,
            "created_until_unix_secs": 2,
            "granularity": "hour",
            "tz_offset_minutes": 0,
            "limit": 8,
            "provider_id": null,
            "model": null,
            "api_format": null,
            "endpoint_kind": null,
            "is_stream": null,
            "has_format_conversion": null,
            "slow_threshold_ms": 10000
        });

        let legacy: UsageProviderPerformanceQuery =
            serde_json::from_value(payload.clone()).expect("legacy query should deserialize");
        assert!(legacy.include_timeline);

        payload["include_timeline"] = Value::Bool(false);
        let without_timeline: UsageProviderPerformanceQuery = serde_json::from_value(payload)
            .expect("explicit timeline preference should deserialize");
        assert!(!without_timeline.include_timeline);
    }
}
