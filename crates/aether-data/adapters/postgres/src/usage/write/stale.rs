use crate::error::SqlxResultExt;
use crate::usage::SqlxUsageReadRepository;
use aether_data_contracts::repository::usage::{
    usage_error_category_for_status_code, PendingUsageCleanupSummary,
};
use aether_data_contracts::DataLayerError;
use chrono::{DateTime, Utc};
use sqlx::Row;

pub(in crate::usage) const SELECT_STALE_PENDING_USAGE_BATCH_SQL: &str = r#"
SELECT
  usage.request_id,
  COALESCE(usage_settlement_snapshots.billing_status, usage.billing_status) AS billing_status
FROM usage
LEFT JOIN usage_settlement_snapshots
  ON usage_settlement_snapshots.request_id = usage.request_id
WHERE usage.status IN ('pending', 'streaming')
  AND usage.created_at < $1
ORDER BY usage.created_at ASC, usage.request_id ASC
LIMIT $2
FOR UPDATE OF usage SKIP LOCKED
"#;

const SELECT_COMPLETED_PENDING_REQUEST_IDS_SQL: &str = r#"
SELECT DISTINCT request_id
FROM request_candidates
WHERE request_id = ANY($1)
  AND (
    status = 'streaming'
    OR (
      status = 'success'
      AND COALESCE(extra_data->>'stream_completed', 'false') = 'true'
    )
  )
"#;

const UPDATE_RECOVERED_STALE_USAGE_SQL: &str = r#"
UPDATE usage
SET status = 'completed',
    status_code = 200,
    error_message = NULL,
    error_category = NULL
WHERE request_id = $1
"#;

pub(in crate::usage) const SELECT_LATEST_FAILED_CANDIDATE_FOR_STALE_REQUESTS_SQL: &str = r#"
SELECT DISTINCT ON (request_id)
  request_id,
  status_code
FROM request_candidates
WHERE request_id = ANY($1)
  AND status IN ('failed', 'cancelled')
ORDER BY request_id,
         COALESCE(finished_at, started_at, created_at) DESC,
         retry_index DESC,
         candidate_index DESC,
         created_at DESC
"#;

const UPDATE_FAILED_STALE_USAGE_SQL: &str = r#"
UPDATE usage
SET status = 'failed',
    status_code = $2,
    error_message = NULL,
    error_category = $3
WHERE request_id = $1
"#;

const UPDATE_FAILED_VOID_STALE_USAGE_SQL: &str = r#"
WITH updated_usage AS (
    UPDATE usage
    SET status = 'failed',
        status_code = $3,
        error_message = NULL,
        error_category = $4,
        billing_status = 'void',
        finalized_at = $2,
        total_cost_usd = 0,
        request_cost_usd = 0,
        actual_total_cost_usd = 0,
        actual_request_cost_usd = 0
    WHERE request_id = $1
    RETURNING request_id
)
INSERT INTO usage_settlement_snapshots (
    request_id,
    billing_status,
    finalized_at
)
SELECT request_id, 'void', $2
FROM updated_usage
ON CONFLICT (request_id)
DO UPDATE SET
    billing_status = EXCLUDED.billing_status,
    finalized_at = COALESCE(
        usage_settlement_snapshots.finalized_at,
        EXCLUDED.finalized_at
    ),
    updated_at = NOW()
"#;

const UPDATE_RECOVERED_STREAMING_CANDIDATES_SQL: &str = r#"
UPDATE request_candidates
SET status = 'success',
    finished_at = $2
WHERE request_id = $1
  AND status = 'streaming'
"#;

const UPDATE_FAILED_PENDING_CANDIDATES_SQL: &str = r#"
UPDATE request_candidates
SET status = 'failed',
    finished_at = $2,
    error_type = 'internal',
    error_message = NULL
WHERE request_id = $1
  AND status IN ('pending', 'streaming')
"#;

pub(in crate::usage) struct StalePendingUsageRow {
    pub(in crate::usage) request_id: String,
    pub(in crate::usage) billing_status: String,
}

pub(in crate::usage) struct FailedCandidateCleanupInfo {
    pub(in crate::usage) status_code: Option<u16>,
}

fn resolve_stale_pending_status_code(candidate: Option<&FailedCandidateCleanupInfo>) -> u16 {
    candidate
        .and_then(|info| info.status_code)
        .unwrap_or(if candidate.is_some() { 502 } else { 504 })
}

impl SqlxUsageReadRepository {
    pub async fn cleanup_stale_pending_requests(
        &self,
        cutoff_unix_secs: u64,
        now_unix_secs: u64,
        _timeout_minutes: u64,
        batch_size: usize,
    ) -> Result<PendingUsageCleanupSummary, DataLayerError> {
        if batch_size == 0 {
            return Ok(PendingUsageCleanupSummary::default());
        }

        let cutoff_timestamp = i64::try_from(cutoff_unix_secs).map_err(|_| {
            DataLayerError::InvalidInput(format!(
                "invalid stale pending usage cutoff: {cutoff_unix_secs}"
            ))
        })?;
        let now_timestamp = i64::try_from(now_unix_secs).map_err(|_| {
            DataLayerError::InvalidInput(format!(
                "invalid stale pending usage timestamp: {now_unix_secs}"
            ))
        })?;
        let cutoff = DateTime::<Utc>::from_timestamp(cutoff_timestamp, 0).ok_or_else(|| {
            DataLayerError::InvalidInput(format!(
                "invalid stale pending usage cutoff: {cutoff_unix_secs}"
            ))
        })?;
        let now = DateTime::<Utc>::from_timestamp(now_timestamp, 0).ok_or_else(|| {
            DataLayerError::InvalidInput(format!(
                "invalid stale pending usage timestamp: {now_unix_secs}"
            ))
        })?;
        let mut summary = PendingUsageCleanupSummary::default();
        let batch_size_i64 = i64::try_from(batch_size).map_err(|_| {
            DataLayerError::InvalidInput(format!(
                "invalid stale pending usage batch size: {batch_size}"
            ))
        })?;

        loop {
            let mut tx = self.pool.begin().await.map_postgres_err()?;
            let stale_rows = sqlx::query(SELECT_STALE_PENDING_USAGE_BATCH_SQL)
                .bind(cutoff)
                .bind(batch_size_i64)
                .fetch_all(&mut *tx)
                .await
                .map_postgres_err()?;

            if stale_rows.is_empty() {
                tx.rollback().await.map_postgres_err()?;
                break;
            }

            let stale_rows = stale_rows
                .iter()
                .map(|row| {
                    Ok(StalePendingUsageRow {
                        request_id: row.try_get("request_id").map_postgres_err()?,
                        billing_status: row.try_get("billing_status").map_postgres_err()?,
                    })
                })
                .collect::<Result<Vec<_>, DataLayerError>>()?;
            let request_ids = stale_rows
                .iter()
                .map(|row| row.request_id.clone())
                .collect::<Vec<_>>();
            let (completed_request_ids, failed_candidate_info) = if request_ids.is_empty() {
                (Vec::new(), std::collections::HashMap::new())
            } else {
                let completed = sqlx::query(SELECT_COMPLETED_PENDING_REQUEST_IDS_SQL)
                    .bind(&request_ids)
                    .fetch_all(&mut *tx)
                    .await
                    .map_postgres_err()?
                    .iter()
                    .map(|row| row.try_get("request_id").map_postgres_err())
                    .collect::<Result<Vec<String>, DataLayerError>>()?;
                let failed_rows =
                    sqlx::query(SELECT_LATEST_FAILED_CANDIDATE_FOR_STALE_REQUESTS_SQL)
                        .bind(&request_ids)
                        .fetch_all(&mut *tx)
                        .await
                        .map_postgres_err()?;
                let mut failed_map = std::collections::HashMap::new();
                for row in failed_rows {
                    let request_id: String = row.try_get("request_id").map_postgres_err()?;
                    let status_code = row
                        .try_get::<Option<i32>, _>("status_code")
                        .map_postgres_err()?
                        .and_then(|value| u16::try_from(value).ok());
                    failed_map.insert(request_id, FailedCandidateCleanupInfo { status_code });
                }
                (completed, failed_map)
            };

            for row in stale_rows {
                if completed_request_ids.contains(&row.request_id) {
                    sqlx::query(UPDATE_RECOVERED_STALE_USAGE_SQL)
                        .bind(&row.request_id)
                        .execute(&mut *tx)
                        .await
                        .map_postgres_err()?;
                    sqlx::query(UPDATE_RECOVERED_STREAMING_CANDIDATES_SQL)
                        .bind(&row.request_id)
                        .bind(now)
                        .execute(&mut *tx)
                        .await
                        .map_postgres_err()?;
                    summary.recovered += 1;
                    continue;
                }

                let candidate_info = failed_candidate_info.get(&row.request_id);
                let status_code = resolve_stale_pending_status_code(candidate_info);
                let error_category = usage_error_category_for_status_code(status_code);
                let status_code_i32 = i32::from(status_code);
                if row.billing_status == "pending" {
                    sqlx::query(UPDATE_FAILED_VOID_STALE_USAGE_SQL)
                        .bind(&row.request_id)
                        .bind(now)
                        .bind(status_code_i32)
                        .bind(error_category)
                        .execute(&mut *tx)
                        .await
                        .map_postgres_err()?;
                } else {
                    sqlx::query(UPDATE_FAILED_STALE_USAGE_SQL)
                        .bind(&row.request_id)
                        .bind(status_code_i32)
                        .bind(error_category)
                        .execute(&mut *tx)
                        .await
                        .map_postgres_err()?;
                }
                sqlx::query(UPDATE_FAILED_PENDING_CANDIDATES_SQL)
                    .bind(&row.request_id)
                    .bind(now)
                    .execute(&mut *tx)
                    .await
                    .map_postgres_err()?;
                summary.failed += 1;
            }

            tx.commit().await.map_postgres_err()?;
        }

        Ok(summary)
    }
}
