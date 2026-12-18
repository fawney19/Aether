use super::*;
use async_trait::async_trait;

#[async_trait]
pub trait UsageWriteRepository: Send + Sync {
    async fn set_reporting_budget(
        &self,
        _change: &aether_analytics::BudgetChange,
    ) -> Result<(), crate::DataLayerError> {
        Err(crate::DataLayerError::UnexpectedValue(
            "reporting budgets unavailable".into(),
        ))
    }
    async fn assign_reporting_key(
        &self,
        _change: &aether_analytics::Assignment,
    ) -> Result<(), crate::DataLayerError> {
        Err(crate::DataLayerError::UnexpectedValue(
            "project assignment unavailable".into(),
        ))
    }
    /// Whether lightweight first-byte upserts avoid backend-wide counter rebuilds.
    fn supports_first_byte_usage_fast_path(&self) -> bool {
        false
    }

    /// Whether this backend can persist several first-byte transitions in one statement.
    ///
    /// The default deliberately remains disabled so adapters that do not implement a native
    /// batch write retain the existing single-row behavior through `upsert_first_byte_many`.
    fn supports_first_byte_usage_batch(&self) -> bool {
        false
    }

    /// Whether this backend can persist new pending lifecycle rows and their auxiliary snapshots
    /// in native batches.
    ///
    /// Implementations must preserve the full [`Self::upsert`] persistence contract. In
    /// particular, opting into this capability must not drop HTTP audit/body data, routing or
    /// settlement snapshots, counter deltas, or the non-regression rules for existing rows.
    fn supports_pending_usage_batch(&self) -> bool {
        false
    }

    async fn upsert(
        &self,
        usage: UpsertUsageRecord,
    ) -> Result<StoredRequestUsageAudit, crate::DataLayerError>;

    async fn upsert_first_byte(
        &self,
        usage: UpsertUsageRecord,
    ) -> Result<(), crate::DataLayerError> {
        self.upsert(usage).await.map(|_| ())
    }

    async fn upsert_first_byte_many(
        &self,
        usages: Vec<UpsertUsageRecord>,
    ) -> Result<(), crate::DataLayerError> {
        for usage in usages {
            self.upsert_first_byte(usage).await?;
        }
        Ok(())
    }

    async fn upsert_pending_many(
        &self,
        usages: Vec<UpsertUsageRecord>,
    ) -> Result<(), crate::DataLayerError> {
        for usage in usages {
            self.upsert(usage).await?;
        }
        Ok(())
    }

    async fn rebuild_api_key_usage_stats(&self) -> Result<u64, crate::DataLayerError>;

    async fn rebuild_provider_api_key_usage_stats(&self) -> Result<u64, crate::DataLayerError>;

    async fn cleanup_stale_pending_requests(
        &self,
        cutoff_unix_secs: u64,
        now_unix_secs: u64,
        timeout_minutes: u64,
        batch_size: usize,
    ) -> Result<PendingUsageCleanupSummary, crate::DataLayerError> {
        let _ = (cutoff_unix_secs, now_unix_secs, timeout_minutes, batch_size);
        Ok(PendingUsageCleanupSummary::default())
    }

    async fn flush_usage_counter_deltas(
        &self,
        batch_size: usize,
    ) -> Result<UsageCounterFlushSummary, crate::DataLayerError> {
        let _ = batch_size;
        Ok(UsageCounterFlushSummary::default())
    }

    async fn enqueue_proxy_node_counter_delta(
        &self,
        delta: ProxyNodeCounterDelta,
    ) -> Result<bool, crate::DataLayerError> {
        let _ = delta;
        Ok(false)
    }

    async fn enqueue_management_token_counter_delta(
        &self,
        delta: ManagementTokenCounterDelta,
    ) -> Result<bool, crate::DataLayerError> {
        let _ = delta;
        Ok(false)
    }

    async fn enqueue_api_key_last_used_delta(
        &self,
        delta: ApiKeyLastUsedDelta,
    ) -> Result<bool, crate::DataLayerError> {
        let _ = delta;
        Ok(false)
    }

    async fn cleanup_processed_usage_counter_deltas(
        &self,
        cutoff_unix_secs: u64,
        batch_size: usize,
    ) -> Result<usize, crate::DataLayerError> {
        let _ = (cutoff_unix_secs, batch_size);
        Ok(0)
    }

    async fn cleanup_usage(
        &self,
        window: &UsageCleanupWindow,
        batch_size: usize,
        auto_delete_expired_keys: bool,
        targets: UsageCleanupTargets,
        mode: UsageCleanupExecutionMode,
    ) -> Result<UsageCleanupSummary, crate::DataLayerError> {
        let _ = (window, batch_size, auto_delete_expired_keys, targets, mode);
        Ok(UsageCleanupSummary::default())
    }

    async fn preview_usage_cleanup(
        &self,
        window: &UsageCleanupWindow,
        targets: UsageCleanupTargets,
        mode: UsageCleanupExecutionMode,
    ) -> Result<UsageCleanupPreviewCounts, crate::DataLayerError> {
        let _ = (window, targets, mode);
        Ok(UsageCleanupPreviewCounts::default())
    }
}

pub trait UsageRepository: UsageReadRepository + UsageWriteRepository + Send + Sync {}

impl<T> UsageRepository for T where T: UsageReadRepository + UsageWriteRepository + Send + Sync {}
