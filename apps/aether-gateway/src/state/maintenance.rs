use super::AppState;
use crate::error::GatewayError;
use crate::usage;
use tracing::warn;

const ADMIN_USAGE_AGGREGATE_INVALID_INPUT_DETAIL: &str =
    "usage aggregate import payload is invalid";

fn admin_usage_aggregate_import_error(detail: String) -> GatewayError {
    // Import validation errors can include source row IDs, table names, and
    // adapter-specific details. Keep those details in process memory only;
    // the public/admin response receives a stable client-safe message.
    warn!(
        event_name = "admin_usage_aggregate_import_rejected",
        error_length = detail.len(),
        "usage aggregate import input was rejected"
    );
    GatewayError::Client {
        status: http::StatusCode::BAD_REQUEST,
        message: ADMIN_USAGE_AGGREGATE_INVALID_INPUT_DETAIL.to_string(),
    }
}

impl AppState {
    pub async fn run_database_migrations(&self) -> Result<bool, sqlx::migrate::MigrateError> {
        self.data.run_database_migrations().await
    }

    pub async fn run_database_backfills(&self) -> Result<bool, sqlx::migrate::MigrateError> {
        self.data.run_database_backfills().await
    }

    pub async fn pending_database_migrations(
        &self,
    ) -> Result<
        Option<Vec<aether_data_runtime::lifecycle::migrate::PendingMigrationInfo>>,
        sqlx::migrate::MigrateError,
    > {
        self.data.pending_database_migrations().await
    }

    pub async fn prepare_database_for_startup(
        &self,
    ) -> Result<
        Option<Vec<aether_data_runtime::lifecycle::migrate::PendingMigrationInfo>>,
        sqlx::migrate::MigrateError,
    > {
        self.data.prepare_database_for_startup().await
    }

    pub async fn warm_database_pools(&self) -> Result<(), aether_data_runtime::DataLayerError> {
        self.data.warm_database_pool().await?;
        if self.background_data_isolated {
            self.background_data.warm_database_pool().await?;
        }
        Ok(())
    }

    pub async fn pending_database_backfills(
        &self,
    ) -> Result<
        Option<Vec<aether_data_runtime::lifecycle::backfill::PendingBackfillInfo>>,
        sqlx::migrate::MigrateError,
    > {
        self.data.pending_database_backfills().await
    }

    pub(crate) async fn read_admin_system_stats(
        &self,
    ) -> Result<aether_data_runtime::repository::system::AdminSystemStats, GatewayError> {
        self.data
            .read_admin_system_stats()
            .await
            .map_err(|err| GatewayError::Internal(err.to_string()))
    }

    pub(crate) async fn purge_admin_system_data(
        &self,
        target: aether_data_runtime::repository::system::AdminSystemPurgeTarget,
    ) -> Result<aether_data_runtime::repository::system::AdminSystemPurgeSummary, GatewayError>
    {
        let summary = self
            .data
            .purge_admin_system_data(target)
            .await
            .map_err(|err| GatewayError::Internal(err.to_string()))?;
        if matches!(
            target,
            aether_data_runtime::repository::system::AdminSystemPurgeTarget::Config
                | aether_data_runtime::repository::system::AdminSystemPurgeTarget::Users
                | aether_data_runtime::repository::system::AdminSystemPurgeTarget::Usage
                | aether_data_runtime::repository::system::AdminSystemPurgeTarget::Stats
        ) {
            self.system_config_cache.clear();
            self.invalidate_provider_routing_caches();
        }
        Ok(summary)
    }

    pub(crate) async fn export_admin_system_usage_aggregates(
        &self,
    ) -> Result<
        aether_data_runtime::repository::system::AdminSystemUsageAggregateSnapshot,
        GatewayError,
    > {
        self.data
            .export_admin_system_usage_aggregates()
            .await
            .map_err(|err| GatewayError::Internal(err.to_string()))
    }

    pub(crate) async fn import_admin_system_usage_aggregates(
        &self,
        snapshot: &aether_data_runtime::repository::system::AdminSystemUsageAggregateSnapshot,
        user_id_map: &std::collections::BTreeMap<String, String>,
        api_key_id_map: &std::collections::BTreeMap<String, String>,
        mode: aether_data_runtime::repository::system::AdminSystemUsageAggregateImportMode,
    ) -> Result<
        aether_data_runtime::repository::system::AdminSystemUsageAggregateImportSummary,
        GatewayError,
    > {
        self.data
            .import_admin_system_usage_aggregates(snapshot, user_id_map, api_key_id_map, mode)
            .await
            .map_err(|err| match err {
                aether_data_runtime::DataLayerError::InvalidInput(detail) => {
                    admin_usage_aggregate_import_error(detail)
                }
                other => GatewayError::Internal(other.to_string()),
            })
    }

    pub(crate) async fn run_admin_system_cleanup_once(
        &self,
    ) -> Result<crate::background::maintenance::AdminSystemCleanupSummary, GatewayError> {
        crate::background::maintenance::run_admin_system_cleanup_once(&self.data)
            .await
            .map_err(|err| GatewayError::Internal(err.to_string()))
    }

    pub(crate) async fn rebuild_admin_stats_once(
        &self,
    ) -> Result<crate::background::maintenance::AdminStatsRebuildSummary, GatewayError> {
        crate::background::maintenance::rebuild_admin_stats_once(&self.data)
            .await
            .map_err(|err| GatewayError::Internal(err.to_string()))
    }
}

#[cfg(test)]
mod tests;
