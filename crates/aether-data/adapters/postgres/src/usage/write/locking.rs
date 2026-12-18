use super::pending::InsertedPendingUsage;
use crate::error::SqlxResultExt;
use crate::usage::mapping::rows::map_usage_row;
use crate::usage::read::requests::FIND_BY_REQUEST_ID_SQL;
use aether_data_contracts::repository::usage::{
    ProviderApiKeyUsageContribution, StoredRequestUsageAudit,
};
use aether_data_contracts::DataLayerError;
use sqlx::{Postgres, Row};
use std::collections::BTreeMap;

pub(in crate::usage) const LOCK_USAGE_REQUEST_ID_SQL: &str =
    include_str!("../queries/lock_usage_request_id_sql.sql");
pub(in crate::usage) const LOCK_USAGE_REQUEST_IDS_SQL: &str = r#"
SELECT pg_advisory_xact_lock(lock_id)
FROM (
  SELECT DISTINCT hashtext(request_id)::BIGINT AS lock_id
  FROM UNNEST($1::TEXT[]) AS request_ids(request_id)
) AS usage_locks
ORDER BY lock_id
"#;
pub(in crate::usage) const FIND_USAGE_PROVIDER_CONTRIBUTIONS_SQL: &str = r#"
SELECT
  u.request_id,
  u.provider_api_key_id,
  CAST(EXTRACT(EPOCH FROM u.created_at) AS BIGINT) AS created_at_unix_secs
FROM "usage" AS u
WHERE u.request_id = ANY($1)
"#;

pub(in crate::usage) async fn find_usage_by_request_id_in_tx(
    tx: &mut sqlx::Transaction<'_, Postgres>,
    request_id: &str,
) -> Result<Option<StoredRequestUsageAudit>, DataLayerError> {
    sqlx::query(FIND_BY_REQUEST_ID_SQL)
        .bind(request_id)
        .fetch_optional(&mut **tx)
        .await
        .map_postgres_err()?
        .map(|row| map_usage_row(&row, false))
        .transpose()
}

pub(in crate::usage) async fn lock_usage_request_id_in_tx(
    tx: &mut sqlx::Transaction<'_, Postgres>,
    request_id: &str,
) -> Result<(), DataLayerError> {
    sqlx::query(LOCK_USAGE_REQUEST_ID_SQL)
        .bind(request_id)
        .execute(&mut **tx)
        .await
        .map_postgres_err()?;
    Ok(())
}

pub(in crate::usage) async fn lock_usage_request_ids_in_tx(
    tx: &mut sqlx::Transaction<'_, Postgres>,
    request_ids: &[String],
) -> Result<(), DataLayerError> {
    if request_ids.is_empty() {
        return Ok(());
    }
    debug_assert!(request_ids.windows(2).all(|ids| ids[0] < ids[1]));
    sqlx::query(LOCK_USAGE_REQUEST_IDS_SQL)
        .bind(request_ids)
        .execute(&mut **tx)
        .await
        .map_postgres_err()?;
    Ok(())
}

pub(in crate::usage) async fn lock_and_find_usage_provider_contributions_in_tx(
    tx: &mut sqlx::Transaction<'_, Postgres>,
    request_ids: &[String],
) -> Result<BTreeMap<String, InsertedPendingUsage>, DataLayerError> {
    if request_ids.is_empty() {
        return Ok(BTreeMap::new());
    }
    // Keep locking and reading in separate statements. Under READ COMMITTED, a statement that
    // waits for an advisory lock retains its earlier snapshot and cannot safely read the row that
    // the lock holder just committed.
    lock_usage_request_ids_in_tx(tx, request_ids).await?;
    let rows = sqlx::query(FIND_USAGE_PROVIDER_CONTRIBUTIONS_SQL)
        .bind(request_ids)
        .fetch_all(&mut **tx)
        .await
        .map_postgres_err()?;
    let mut contributions = BTreeMap::new();
    for row in rows {
        let request_id = row.try_get::<String, _>("request_id").map_postgres_err()?;
        let created_at_unix_secs = row
            .try_get::<i64, _>("created_at_unix_secs")
            .map_postgres_err()?;
        contributions.insert(
            request_id.clone(),
            InsertedPendingUsage {
                request_id,
                provider_api_key_id: row.try_get("provider_api_key_id").map_postgres_err()?,
                created_at_unix_secs: u64::try_from(created_at_unix_secs).map_err(|_| {
                    DataLayerError::UnexpectedValue(format!(
                        "first-byte existing usage created_at is negative: {created_at_unix_secs}"
                    ))
                })?,
            },
        );
    }
    Ok(contributions)
}

pub(in crate::usage) fn pending_provider_api_key_contribution(
    usage: &InsertedPendingUsage,
) -> Option<ProviderApiKeyUsageContribution> {
    let key_id = usage
        .provider_api_key_id
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())?
        .to_string();
    Some(ProviderApiKeyUsageContribution {
        key_id,
        request_count: 1,
        success_count: 0,
        error_count: 0,
        total_tokens: 0,
        total_cost_usd: 0.0,
        total_response_time_ms: 0,
        last_used_at_unix_secs: Some(usage.created_at_unix_secs),
        usage_created_at_unix_secs: Some(usage.created_at_unix_secs),
    })
}
