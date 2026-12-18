use super::*;
use async_trait::async_trait;
use serde_json::Value;

#[async_trait]
pub trait UsageReadRepository: Send + Sync {
    async fn daily_insights(
        &self,
        _query: &aether_analytics::DailyQuery,
    ) -> Result<aether_analytics::DailySnapshot, crate::DataLayerError> {
        Err(crate::DataLayerError::UnexpectedValue(
            "daily analytics unavailable".into(),
        ))
    }
    async fn channel_insights(
        &self,
        _calendar: &aether_analytics::Calendar,
    ) -> Result<aether_analytics::ChannelSnapshot, crate::DataLayerError> {
        Err(crate::DataLayerError::UnexpectedValue(
            "channel analytics unavailable".into(),
        ))
    }
    async fn query_dashboard_summary(
        &self,
        _query: &UsageDashboardAnalyticsQuery,
    ) -> Result<StoredDashboardSummary, crate::DataLayerError> {
        Err(crate::DataLayerError::UnexpectedValue(
            "dashboard summary repository unavailable".into(),
        ))
    }

    async fn query_dashboard_analytics(
        &self,
        _query: &UsageDashboardAnalyticsQuery,
    ) -> Result<StoredUsageDashboardAnalytics, crate::DataLayerError> {
        Err(crate::DataLayerError::UnexpectedValue(
            "dashboard analytics repository unavailable".into(),
        ))
    }

    async fn summarize_health_observations(
        &self,
        _query: &HealthObservationQuery,
    ) -> Result<HealthObservationSummary, crate::DataLayerError> {
        Err(crate::DataLayerError::UnexpectedValue(
            "health observations repository unavailable".into(),
        ))
    }

    async fn query_usage_analytics(
        &self,
        _query: &UsageAnalyticsQuery,
    ) -> Result<StoredUsageAnalytics, crate::DataLayerError> {
        Err(crate::DataLayerError::UnexpectedValue(
            "usage analytics repository unavailable".into(),
        ))
    }

    async fn find_by_id(
        &self,
        id: &str,
    ) -> Result<Option<StoredRequestUsageAudit>, crate::DataLayerError>;

    async fn list_by_ids(
        &self,
        ids: &[String],
    ) -> Result<Vec<StoredRequestUsageAudit>, crate::DataLayerError>;

    async fn find_by_request_id(
        &self,
        request_id: &str,
    ) -> Result<Option<StoredRequestUsageAudit>, crate::DataLayerError>;

    async fn find_by_request_id_shallow(
        &self,
        request_id: &str,
    ) -> Result<Option<StoredRequestUsageAudit>, crate::DataLayerError> {
        self.find_by_request_id(request_id).await
    }

    async fn resolve_body_ref(
        &self,
        body_ref: &str,
    ) -> Result<Option<Value>, crate::DataLayerError>;

    async fn read_body_payload(
        &self,
        body_ref: &str,
    ) -> Result<Option<StoredUsageBodyPayload>, crate::DataLayerError> {
        self.resolve_body_ref(body_ref)
            .await?
            .map(|value| {
                serde_json::to_vec(&value)
                    .map(StoredUsageBodyPayload::Json)
                    .map_err(|error| crate::DataLayerError::UnexpectedValue(error.to_string()))
            })
            .transpose()
    }

    async fn list_usage_audits(
        &self,
        query: &UsageAuditListQuery,
    ) -> Result<Vec<StoredRequestUsageAudit>, crate::DataLayerError>;

    async fn count_usage_audits(
        &self,
        query: &UsageAuditListQuery,
    ) -> Result<u64, crate::DataLayerError>;

    async fn list_usage_audits_by_keyword_search(
        &self,
        query: &UsageAuditKeywordSearchQuery,
    ) -> Result<Vec<StoredRequestUsageAudit>, crate::DataLayerError>;

    async fn count_usage_audits_by_keyword_search(
        &self,
        query: &UsageAuditKeywordSearchQuery,
    ) -> Result<u64, crate::DataLayerError>;

    async fn aggregate_usage_audits(
        &self,
        query: &UsageAuditAggregationQuery,
    ) -> Result<Vec<StoredUsageAuditAggregation>, crate::DataLayerError>;

    async fn summarize_usage_audits(
        &self,
        query: &UsageAuditSummaryQuery,
    ) -> Result<StoredUsageAuditSummary, crate::DataLayerError>;

    async fn summarize_usage_totals_by_user_ids(
        &self,
        user_ids: &[String],
    ) -> Result<Vec<StoredUsageUserTotals>, crate::DataLayerError>;

    async fn summarize_usage_cache_hit_summary(
        &self,
        query: &UsageCacheHitSummaryQuery,
    ) -> Result<StoredUsageCacheHitSummary, crate::DataLayerError>;

    async fn summarize_usage_settled_cost(
        &self,
        query: &UsageSettledCostSummaryQuery,
    ) -> Result<StoredUsageSettledCostSummary, crate::DataLayerError>;

    async fn summarize_usage_cache_affinity_hit_summary(
        &self,
        query: &UsageCacheAffinityHitSummaryQuery,
    ) -> Result<StoredUsageCacheAffinityHitSummary, crate::DataLayerError>;

    async fn list_usage_cache_affinity_intervals(
        &self,
        query: &UsageCacheAffinityIntervalQuery,
    ) -> Result<Vec<StoredUsageCacheAffinityIntervalRow>, crate::DataLayerError>;

    async fn summarize_dashboard_usage(
        &self,
        query: &UsageDashboardSummaryQuery,
    ) -> Result<StoredUsageDashboardSummary, crate::DataLayerError>;

    async fn summarize_dashboard_stats(
        &self,
        query: &UsageDashboardSummaryQuery,
    ) -> Result<StoredUsageDashboardStatsSummary, crate::DataLayerError> {
        let usage = self.summarize_dashboard_usage(query).await?;
        let cost_savings = self
            .summarize_usage_cost_savings(&UsageCostSavingsSummaryQuery {
                created_from_unix_secs: query.created_from_unix_secs,
                created_until_unix_secs: query.created_until_unix_secs,
                user_id: query.user_id.clone(),
                provider_name: None,
                model: None,
            })
            .await?;
        Ok(StoredUsageDashboardStatsSummary {
            usage,
            cost_savings,
        })
    }

    async fn list_dashboard_daily_breakdown(
        &self,
        query: &UsageDashboardDailyBreakdownQuery,
    ) -> Result<Vec<StoredUsageDashboardDailyBreakdownRow>, crate::DataLayerError>;

    async fn summarize_dashboard_provider_counts(
        &self,
        query: &UsageDashboardProviderCountsQuery,
    ) -> Result<Vec<StoredUsageDashboardProviderCount>, crate::DataLayerError>;

    async fn summarize_usage_breakdown(
        &self,
        query: &UsageBreakdownSummaryQuery,
    ) -> Result<Vec<StoredUsageBreakdownSummaryRow>, crate::DataLayerError>;

    /// 按时间分段聚合健康监控时间线条。
    ///
    /// 默认实现返回"仓储不可用"，调用方需容忍降级为空时间线（全部显示为无请求）。
    async fn aggregate_usage_health_timeline(
        &self,
        _query: &UsageHealthTimelineQuery,
    ) -> Result<Vec<StoredUsageHealthTimelineRow>, crate::DataLayerError> {
        Err(crate::DataLayerError::UnexpectedValue(
            "usage health timeline repository unavailable".into(),
        ))
    }

    async fn count_monitoring_usage_errors(
        &self,
        query: &UsageMonitoringErrorCountQuery,
    ) -> Result<u64, crate::DataLayerError>;

    async fn list_monitoring_usage_errors(
        &self,
        query: &UsageMonitoringErrorListQuery,
    ) -> Result<Vec<StoredRequestUsageAudit>, crate::DataLayerError>;

    async fn summarize_usage_error_distribution(
        &self,
        query: &UsageErrorDistributionQuery,
    ) -> Result<Vec<StoredUsageErrorDistributionRow>, crate::DataLayerError>;

    async fn summarize_usage_performance_percentiles(
        &self,
        query: &UsagePerformancePercentilesQuery,
    ) -> Result<Vec<StoredUsagePerformancePercentilesRow>, crate::DataLayerError>;

    async fn summarize_usage_provider_performance(
        &self,
        query: &UsageProviderPerformanceQuery,
    ) -> Result<StoredUsageProviderPerformance, crate::DataLayerError>;

    async fn summarize_usage_cost_savings(
        &self,
        query: &UsageCostSavingsSummaryQuery,
    ) -> Result<StoredUsageCostSavingsSummary, crate::DataLayerError>;

    async fn summarize_usage_time_series(
        &self,
        query: &UsageTimeSeriesQuery,
    ) -> Result<Vec<StoredUsageTimeSeriesBucket>, crate::DataLayerError>;

    async fn summarize_usage_leaderboard(
        &self,
        query: &UsageLeaderboardQuery,
    ) -> Result<Vec<StoredUsageLeaderboardSummary>, crate::DataLayerError>;

    async fn list_recent_usage_audits(
        &self,
        user_id: Option<&str>,
        limit: usize,
    ) -> Result<Vec<StoredRequestUsageAudit>, crate::DataLayerError>;

    async fn summarize_total_tokens_by_api_key_ids(
        &self,
        api_key_ids: &[String],
    ) -> Result<std::collections::BTreeMap<String, u64>, crate::DataLayerError>;

    async fn summarize_usage_by_provider_api_key_ids(
        &self,
        provider_api_key_ids: &[String],
    ) -> Result<
        std::collections::BTreeMap<String, StoredProviderApiKeyUsageSummary>,
        crate::DataLayerError,
    >;

    async fn summarize_usage_by_provider_api_key_windows(
        &self,
        requests: &[ProviderApiKeyWindowUsageRequest],
    ) -> Result<Vec<StoredProviderApiKeyWindowUsageSummary>, crate::DataLayerError>;

    async fn summarize_provider_usage_since(
        &self,
        provider_id: &str,
        since_unix_secs: u64,
    ) -> Result<StoredProviderUsageSummary, crate::DataLayerError>;

    async fn summarize_usage_daily_heatmap(
        &self,
        query: &UsageDailyHeatmapQuery,
    ) -> Result<Vec<StoredUsageDailySummary>, crate::DataLayerError>;

    async fn read_usage_counter_health(
        &self,
    ) -> Result<UsageCounterHealthSnapshot, crate::DataLayerError> {
        Ok(UsageCounterHealthSnapshot::default())
    }

    /// Reads the exact pending portion of usage-counter health for frequent observability.
    ///
    /// Implementations should avoid deriving this snapshot from processed-row totals: the
    /// processed outbox can be arbitrarily large, while pending rows are bounded by active
    /// backlog. The full, exact administrative snapshot remains available through
    /// [`Self::read_usage_counter_health`].
    async fn read_usage_counter_pending_health(
        &self,
    ) -> Result<UsageCounterPendingHealthSnapshot, crate::DataLayerError> {
        let snapshot = self.read_usage_counter_health().await?;
        Ok(UsageCounterPendingHealthSnapshot {
            pending_rows: snapshot.pending_rows,
            oldest_pending_created_at_unix_secs: snapshot.oldest_pending_created_at_unix_secs,
            pending_by_kind: snapshot.pending_by_kind,
        })
    }
}
