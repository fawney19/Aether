//! PostgreSQL usage repository and its trait implementations. Queries and persistence are grouped by responsibility.

mod analytics;
#[cfg(test)]
mod analytics_tests;
mod attribution;
pub mod cleanup;
mod dashboard;
mod dashboard_charts;
mod dashboard_history;
#[cfg(test)]
mod dashboard_history_tests;
mod dashboard_retention;
mod dashboard_summary;
#[cfg(test)]
mod dashboard_summary_tests;
mod health;
mod insights;
mod overview_buckets;
mod preparation;
mod projection_reader;

mod counters;
mod mapping;
mod read;
mod write;

#[cfg(test)]
mod tests;

use crate::PostgresTransactionRunner;
use aether_data_contracts::repository::usage::{
    ApiKeyLastUsedDelta, ManagementTokenCounterDelta, PendingUsageCleanupSummary,
    ProviderApiKeyWindowUsageRequest, ProxyNodeCounterDelta, StoredProviderApiKeyUsageSummary,
    StoredProviderApiKeyWindowUsageSummary, StoredProviderUsageSummary, StoredRequestUsageAudit,
    StoredUsageAuditAggregation, StoredUsageAuditSummary, StoredUsageBodyPayload,
    StoredUsageBreakdownSummaryRow, StoredUsageCacheAffinityHitSummary,
    StoredUsageCacheAffinityIntervalRow, StoredUsageCacheHitSummary, StoredUsageCostSavingsSummary,
    StoredUsageDailySummary, StoredUsageDashboardDailyBreakdownRow,
    StoredUsageDashboardProviderCount, StoredUsageDashboardStatsSummary,
    StoredUsageDashboardSummary, StoredUsageErrorDistributionRow, StoredUsageHealthTimelineRow,
    StoredUsageLeaderboardSummary, StoredUsagePerformancePercentilesRow,
    StoredUsageProviderPerformance, StoredUsageSettledCostSummary, StoredUsageTimeSeriesBucket,
    StoredUsageUserTotals, UpsertUsageRecord, UsageAuditAggregationQuery,
    UsageAuditKeywordSearchQuery, UsageAuditListQuery, UsageAuditSummaryQuery,
    UsageBreakdownSummaryQuery, UsageCacheAffinityHitSummaryQuery, UsageCacheAffinityIntervalQuery,
    UsageCacheHitSummaryQuery, UsageCleanupExecutionMode, UsageCleanupSummary, UsageCleanupTargets,
    UsageCleanupWindow, UsageCostSavingsSummaryQuery, UsageCounterFlushSummary,
    UsageCounterHealthSnapshot, UsageCounterPendingHealthSnapshot, UsageDailyHeatmapQuery,
    UsageDashboardDailyBreakdownQuery, UsageDashboardProviderCountsQuery,
    UsageDashboardSummaryQuery, UsageErrorDistributionQuery, UsageHealthTimelineQuery,
    UsageLeaderboardQuery, UsageMonitoringErrorCountQuery, UsageMonitoringErrorListQuery,
    UsagePerformancePercentilesQuery, UsageProviderPerformanceQuery, UsageReadRepository,
    UsageSettledCostSummaryQuery, UsageTimeSeriesQuery, UsageWriteRepository,
};
use aether_data_contracts::DataLayerError;
use async_trait::async_trait;
use serde_json::Value;
use sqlx::PgPool;

#[derive(Debug, Clone)]
pub struct SqlxUsageReadRepository {
    pool: PgPool,
    tx_runner: PostgresTransactionRunner,
    overview_projection_reads: bool,
}

impl SqlxUsageReadRepository {
    pub fn new(pool: PgPool) -> Self {
        let tx_runner = PostgresTransactionRunner::new(pool.clone());
        let overview_projection_reads = !std::env::var("AETHER_OVERVIEW_PROJECTION_READS")
            .is_ok_and(|value| {
                matches!(
                    value.trim().to_ascii_lowercase().as_str(),
                    "false" | "0" | "off"
                )
            });
        Self {
            pool,
            tx_runner,
            overview_projection_reads,
        }
    }

    pub fn with_overview_projection_reads(mut self, enabled: bool) -> Self {
        self.overview_projection_reads = enabled;
        self
    }

    pub fn pool(&self) -> &PgPool {
        &self.pool
    }

    pub fn transaction_runner(&self) -> &PostgresTransactionRunner {
        &self.tx_runner
    }
}

#[async_trait]
impl UsageReadRepository for SqlxUsageReadRepository {
    async fn daily_insights(
        &self,
        query: &aether_analytics::DailyQuery,
    ) -> Result<aether_analytics::DailySnapshot, DataLayerError> {
        self.read_daily_insights(query).await
    }
    async fn channel_insights(
        &self,
        calendar: &aether_analytics::Calendar,
    ) -> Result<aether_analytics::ChannelSnapshot, DataLayerError> {
        self.read_channel_insights(calendar).await
    }
    async fn query_dashboard_summary(
        &self,
        query: &aether_data_contracts::repository::usage::UsageDashboardAnalyticsQuery,
    ) -> Result<aether_data_contracts::repository::usage::StoredDashboardSummary, DataLayerError>
    {
        Self::query_dashboard_summary(self, query).await
    }

    async fn query_dashboard_analytics(
        &self,
        query: &aether_data_contracts::repository::usage::UsageDashboardAnalyticsQuery,
    ) -> Result<
        aether_data_contracts::repository::usage::StoredUsageDashboardAnalytics,
        DataLayerError,
    > {
        Self::query_dashboard_analytics(self, query).await
    }

    async fn summarize_health_observations(
        &self,
        query: &aether_data_contracts::repository::usage::HealthObservationQuery,
    ) -> Result<aether_data_contracts::repository::usage::HealthObservationSummary, DataLayerError>
    {
        SqlxUsageReadRepository::summarize_health_observations(self, query).await
    }

    async fn query_usage_analytics(
        &self,
        query: &aether_data_contracts::repository::usage::UsageAnalyticsQuery,
    ) -> Result<aether_data_contracts::repository::usage::StoredUsageAnalytics, DataLayerError>
    {
        SqlxUsageReadRepository::query_usage_analytics(self, query).await
    }

    async fn find_by_id(
        &self,
        id: &str,
    ) -> Result<Option<StoredRequestUsageAudit>, DataLayerError> {
        Self::find_by_id(self, id).await
    }

    async fn list_by_ids(
        &self,
        ids: &[String],
    ) -> Result<Vec<StoredRequestUsageAudit>, DataLayerError> {
        Self::list_by_ids(self, ids).await
    }

    async fn find_by_request_id(
        &self,
        request_id: &str,
    ) -> Result<Option<StoredRequestUsageAudit>, DataLayerError> {
        Self::find_by_request_id(self, request_id).await
    }

    async fn find_by_request_id_shallow(
        &self,
        request_id: &str,
    ) -> Result<Option<StoredRequestUsageAudit>, DataLayerError> {
        Self::find_by_request_id_shallow(self, request_id).await
    }

    async fn resolve_body_ref(&self, body_ref: &str) -> Result<Option<Value>, DataLayerError> {
        Self::resolve_body_ref(self, body_ref).await
    }

    async fn read_body_payload(
        &self,
        body_ref: &str,
    ) -> Result<Option<StoredUsageBodyPayload>, DataLayerError> {
        Self::read_body_payload(self, body_ref).await
    }

    async fn list_usage_audits(
        &self,
        query: &UsageAuditListQuery,
    ) -> Result<Vec<StoredRequestUsageAudit>, DataLayerError> {
        Self::list_usage_audits(self, query).await
    }

    async fn count_usage_audits(&self, query: &UsageAuditListQuery) -> Result<u64, DataLayerError> {
        Self::count_usage_audits(self, query).await
    }

    async fn list_usage_audits_by_keyword_search(
        &self,
        query: &UsageAuditKeywordSearchQuery,
    ) -> Result<Vec<StoredRequestUsageAudit>, DataLayerError> {
        Self::list_usage_audits_by_keyword_search(self, query).await
    }

    async fn count_usage_audits_by_keyword_search(
        &self,
        query: &UsageAuditKeywordSearchQuery,
    ) -> Result<u64, DataLayerError> {
        Self::count_usage_audits_by_keyword_search(self, query).await
    }

    async fn aggregate_usage_audits(
        &self,
        query: &UsageAuditAggregationQuery,
    ) -> Result<Vec<StoredUsageAuditAggregation>, DataLayerError> {
        Self::aggregate_usage_audits(self, query).await
    }

    async fn summarize_usage_audits(
        &self,
        query: &UsageAuditSummaryQuery,
    ) -> Result<StoredUsageAuditSummary, DataLayerError> {
        Self::summarize_usage_audits(self, query).await
    }

    async fn summarize_usage_cache_hit_summary(
        &self,
        query: &UsageCacheHitSummaryQuery,
    ) -> Result<StoredUsageCacheHitSummary, DataLayerError> {
        Self::summarize_usage_cache_hit_summary(self, query).await
    }

    async fn summarize_usage_settled_cost(
        &self,
        query: &UsageSettledCostSummaryQuery,
    ) -> Result<StoredUsageSettledCostSummary, DataLayerError> {
        Self::summarize_usage_settled_cost(self, query).await
    }

    async fn summarize_usage_cache_affinity_hit_summary(
        &self,
        query: &UsageCacheAffinityHitSummaryQuery,
    ) -> Result<StoredUsageCacheAffinityHitSummary, DataLayerError> {
        Self::summarize_usage_cache_affinity_hit_summary(self, query).await
    }

    async fn list_usage_cache_affinity_intervals(
        &self,
        query: &UsageCacheAffinityIntervalQuery,
    ) -> Result<Vec<StoredUsageCacheAffinityIntervalRow>, DataLayerError> {
        Self::list_usage_cache_affinity_intervals(self, query).await
    }

    async fn summarize_dashboard_usage(
        &self,
        query: &UsageDashboardSummaryQuery,
    ) -> Result<StoredUsageDashboardSummary, DataLayerError> {
        Self::summarize_dashboard_usage(self, query).await
    }

    async fn summarize_dashboard_stats(
        &self,
        query: &UsageDashboardSummaryQuery,
    ) -> Result<StoredUsageDashboardStatsSummary, DataLayerError> {
        Self::summarize_dashboard_stats(self, query).await
    }

    async fn list_dashboard_daily_breakdown(
        &self,
        query: &UsageDashboardDailyBreakdownQuery,
    ) -> Result<Vec<StoredUsageDashboardDailyBreakdownRow>, DataLayerError> {
        Self::list_dashboard_daily_breakdown(self, query).await
    }

    async fn summarize_dashboard_provider_counts(
        &self,
        query: &UsageDashboardProviderCountsQuery,
    ) -> Result<Vec<StoredUsageDashboardProviderCount>, DataLayerError> {
        Self::summarize_dashboard_provider_counts(self, query).await
    }

    async fn summarize_usage_breakdown(
        &self,
        query: &UsageBreakdownSummaryQuery,
    ) -> Result<Vec<StoredUsageBreakdownSummaryRow>, DataLayerError> {
        Self::summarize_usage_breakdown(self, query).await
    }

    async fn aggregate_usage_health_timeline(
        &self,
        query: &UsageHealthTimelineQuery,
    ) -> Result<Vec<StoredUsageHealthTimelineRow>, DataLayerError> {
        Self::aggregate_usage_health_timeline(self, query).await
    }

    async fn count_monitoring_usage_errors(
        &self,
        query: &UsageMonitoringErrorCountQuery,
    ) -> Result<u64, DataLayerError> {
        Self::count_monitoring_usage_errors(self, query).await
    }

    async fn list_monitoring_usage_errors(
        &self,
        query: &UsageMonitoringErrorListQuery,
    ) -> Result<Vec<StoredRequestUsageAudit>, DataLayerError> {
        Self::list_monitoring_usage_errors(self, query).await
    }

    async fn summarize_usage_error_distribution(
        &self,
        query: &UsageErrorDistributionQuery,
    ) -> Result<Vec<StoredUsageErrorDistributionRow>, DataLayerError> {
        Self::summarize_usage_error_distribution(self, query).await
    }

    async fn summarize_usage_performance_percentiles(
        &self,
        query: &UsagePerformancePercentilesQuery,
    ) -> Result<Vec<StoredUsagePerformancePercentilesRow>, DataLayerError> {
        Self::summarize_usage_performance_percentiles(self, query).await
    }

    async fn summarize_usage_provider_performance(
        &self,
        query: &UsageProviderPerformanceQuery,
    ) -> Result<StoredUsageProviderPerformance, DataLayerError> {
        Self::summarize_usage_provider_performance(self, query).await
    }

    async fn summarize_usage_cost_savings(
        &self,
        query: &UsageCostSavingsSummaryQuery,
    ) -> Result<StoredUsageCostSavingsSummary, DataLayerError> {
        Self::summarize_usage_cost_savings(self, query).await
    }

    async fn summarize_usage_time_series(
        &self,
        query: &UsageTimeSeriesQuery,
    ) -> Result<Vec<StoredUsageTimeSeriesBucket>, DataLayerError> {
        Self::summarize_usage_time_series(self, query).await
    }

    async fn summarize_usage_leaderboard(
        &self,
        query: &UsageLeaderboardQuery,
    ) -> Result<Vec<StoredUsageLeaderboardSummary>, DataLayerError> {
        Self::summarize_usage_leaderboard(self, query).await
    }

    async fn list_recent_usage_audits(
        &self,
        user_id: Option<&str>,
        limit: usize,
    ) -> Result<Vec<StoredRequestUsageAudit>, DataLayerError> {
        Self::list_recent_usage_audits(self, user_id, limit).await
    }

    async fn summarize_total_tokens_by_api_key_ids(
        &self,
        api_key_ids: &[String],
    ) -> Result<std::collections::BTreeMap<String, u64>, DataLayerError> {
        Self::summarize_total_tokens_by_api_key_ids(self, api_key_ids).await
    }

    async fn summarize_usage_totals_by_user_ids(
        &self,
        user_ids: &[String],
    ) -> Result<Vec<StoredUsageUserTotals>, DataLayerError> {
        Self::summarize_usage_totals_by_user_ids(self, user_ids).await
    }

    async fn summarize_usage_by_provider_api_key_ids(
        &self,
        provider_api_key_ids: &[String],
    ) -> Result<std::collections::BTreeMap<String, StoredProviderApiKeyUsageSummary>, DataLayerError>
    {
        Self::summarize_usage_by_provider_api_key_ids(self, provider_api_key_ids).await
    }

    async fn summarize_usage_by_provider_api_key_windows(
        &self,
        requests: &[ProviderApiKeyWindowUsageRequest],
    ) -> Result<Vec<StoredProviderApiKeyWindowUsageSummary>, DataLayerError> {
        Self::summarize_usage_by_provider_api_key_windows(self, requests).await
    }

    async fn summarize_provider_usage_since(
        &self,
        provider_id: &str,
        since_unix_secs: u64,
    ) -> Result<StoredProviderUsageSummary, DataLayerError> {
        Self::summarize_provider_usage_since(self, provider_id, since_unix_secs).await
    }

    async fn summarize_usage_daily_heatmap(
        &self,
        query: &UsageDailyHeatmapQuery,
    ) -> Result<Vec<StoredUsageDailySummary>, DataLayerError> {
        Self::summarize_usage_daily_heatmap(self, query).await
    }

    async fn read_usage_counter_health(
        &self,
    ) -> Result<UsageCounterHealthSnapshot, DataLayerError> {
        Self::read_usage_counter_health(self).await
    }

    async fn read_usage_counter_pending_health(
        &self,
    ) -> Result<UsageCounterPendingHealthSnapshot, DataLayerError> {
        Self::read_usage_counter_pending_health(self).await
    }
}

#[async_trait]
impl UsageWriteRepository for SqlxUsageReadRepository {
    async fn set_reporting_budget(
        &self,
        change: &aether_analytics::BudgetChange,
    ) -> Result<(), DataLayerError> {
        self.write_reporting_budget(change).await
    }
    async fn assign_reporting_key(
        &self,
        change: &aether_analytics::Assignment,
    ) -> Result<(), DataLayerError> {
        self.write_reporting_assignment(change).await
    }
    fn supports_first_byte_usage_fast_path(&self) -> bool {
        true
    }

    fn supports_first_byte_usage_batch(&self) -> bool {
        true
    }

    fn supports_pending_usage_batch(&self) -> bool {
        true
    }

    async fn upsert(
        &self,
        usage: UpsertUsageRecord,
    ) -> Result<StoredRequestUsageAudit, DataLayerError> {
        Self::upsert(self, usage).await
    }

    async fn upsert_first_byte(&self, usage: UpsertUsageRecord) -> Result<(), DataLayerError> {
        Self::upsert_first_byte(self, usage).await
    }

    async fn upsert_first_byte_many(
        &self,
        usages: Vec<UpsertUsageRecord>,
    ) -> Result<(), DataLayerError> {
        Self::upsert_first_byte_many(self, usages).await
    }

    async fn upsert_pending_many(
        &self,
        usages: Vec<UpsertUsageRecord>,
    ) -> Result<(), DataLayerError> {
        Self::upsert_pending_many(self, usages).await
    }

    async fn rebuild_api_key_usage_stats(&self) -> Result<u64, DataLayerError> {
        Self::rebuild_api_key_usage_stats(self).await
    }

    async fn rebuild_provider_api_key_usage_stats(&self) -> Result<u64, DataLayerError> {
        Self::rebuild_provider_api_key_usage_stats(self).await
    }

    async fn cleanup_stale_pending_requests(
        &self,
        cutoff_unix_secs: u64,
        now_unix_secs: u64,
        timeout_minutes: u64,
        batch_size: usize,
    ) -> Result<PendingUsageCleanupSummary, DataLayerError> {
        Self::cleanup_stale_pending_requests(
            self,
            cutoff_unix_secs,
            now_unix_secs,
            timeout_minutes,
            batch_size,
        )
        .await
    }

    async fn flush_usage_counter_deltas(
        &self,
        batch_size: usize,
    ) -> Result<UsageCounterFlushSummary, DataLayerError> {
        Self::flush_usage_counter_deltas(self, batch_size).await
    }

    async fn enqueue_proxy_node_counter_delta(
        &self,
        delta: ProxyNodeCounterDelta,
    ) -> Result<bool, DataLayerError> {
        Self::enqueue_proxy_node_counter_delta(self, delta).await
    }

    async fn enqueue_management_token_counter_delta(
        &self,
        delta: ManagementTokenCounterDelta,
    ) -> Result<bool, DataLayerError> {
        Self::enqueue_management_token_counter_delta(self, delta).await
    }

    async fn enqueue_api_key_last_used_delta(
        &self,
        delta: ApiKeyLastUsedDelta,
    ) -> Result<bool, DataLayerError> {
        Self::enqueue_api_key_last_used_delta(self, delta).await
    }

    async fn cleanup_processed_usage_counter_deltas(
        &self,
        cutoff_unix_secs: u64,
        batch_size: usize,
    ) -> Result<usize, DataLayerError> {
        Self::cleanup_processed_usage_counter_deltas(self, cutoff_unix_secs, batch_size).await
    }

    async fn cleanup_usage(
        &self,
        window: &UsageCleanupWindow,
        batch_size: usize,
        auto_delete_expired_keys: bool,
        targets: UsageCleanupTargets,
        mode: UsageCleanupExecutionMode,
    ) -> Result<UsageCleanupSummary, DataLayerError> {
        Self::cleanup_usage(
            self,
            window,
            batch_size,
            auto_delete_expired_keys,
            targets,
            mode,
        )
        .await
    }

    async fn preview_usage_cleanup(
        &self,
        window: &UsageCleanupWindow,
        targets: UsageCleanupTargets,
        mode: UsageCleanupExecutionMode,
    ) -> Result<aether_data_contracts::repository::usage::UsageCleanupPreviewCounts, DataLayerError>
    {
        cleanup::preview_usage_cleanup(&self.pool, window, targets, mode).await
    }
}
