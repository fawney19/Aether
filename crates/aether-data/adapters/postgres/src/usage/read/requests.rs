use crate::error::SqlxResultExt;
use crate::usage::mapping::bodies::{inflate_usage_json_value, usage_body_sql_columns};
use crate::usage::mapping::rows::{map_usage_row, shallow_usage_body_projection_sql};
use crate::usage::SqlxUsageReadRepository;
use aether_data_contracts::repository::usage::{
    canonical_usage_body_ref_for, parse_usage_body_ref, read_decompressed_usage_json,
    usage_body_ref, StoredRequestUsageAudit, StoredUsageBodyPayload, UsageBodyField,
};
use aether_data_contracts::DataLayerError;
use futures_util::TryStreamExt;
use serde_json::Value;
use sqlx::Row;

const FIND_USAGE_BODY_BLOB_BY_REF_SQL: &str = r#"SELECT CASE WHEN octet_length(payload_gzip) <= $4 THEN payload_gzip END AS payload_gzip FROM usage_body_blobs WHERE body_ref = $1 AND request_id = $2 AND body_field = $3 LIMIT 1"#;

static USAGE_BODY_DECODE_SLOTS: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(4);

pub(in crate::usage) async fn decode_usage_body_in_background(
    decode: impl FnOnce() -> Result<Option<Value>, DataLayerError> + Send + 'static,
) -> Result<Option<Value>, DataLayerError> {
    let permit = USAGE_BODY_DECODE_SLOTS.acquire().await.map_err(|error| {
        DataLayerError::UnexpectedValue(format!("usage body decoder unavailable: {error}"))
    })?;
    tokio::task::spawn_blocking(move || {
        let _permit = permit;
        decode()
    })
    .await
    .map_err(|error| {
        DataLayerError::UnexpectedValue(format!("usage body decoder failed: {error}"))
    })?
}

pub(in crate::usage) const FIND_BY_REQUEST_ID_SQL: &str =
    include_str!("../queries/find_by_request_id_sql.sql");

pub(in crate::usage) const FIND_BY_ID_SQL: &str = include_str!("../queries/find_by_id_sql.sql");

impl SqlxUsageReadRepository {
    pub async fn find_by_request_id(
        &self,
        request_id: &str,
    ) -> Result<Option<StoredRequestUsageAudit>, DataLayerError> {
        let row = sqlx::query(FIND_BY_REQUEST_ID_SQL)
            .bind(request_id)
            .fetch_optional(&self.pool)
            .await
            .map_postgres_err()?;
        let usage = row
            .as_ref()
            .map(|row| map_usage_row(row, true))
            .transpose()?;
        match usage {
            Some(usage) => self.hydrate_usage_body_refs(usage).await.map(Some),
            None => Ok(None),
        }
    }

    pub async fn find_by_request_id_shallow(
        &self,
        request_id: &str,
    ) -> Result<Option<StoredRequestUsageAudit>, DataLayerError> {
        let sql = shallow_usage_body_projection_sql(FIND_BY_REQUEST_ID_SQL);
        let row = sqlx::query(&sql)
            .bind(request_id)
            .fetch_optional(&self.pool)
            .await
            .map_postgres_err()?;
        row.as_ref()
            .map(|row| map_usage_row(row, false))
            .transpose()
    }

    pub async fn find_by_id(
        &self,
        id: &str,
    ) -> Result<Option<StoredRequestUsageAudit>, DataLayerError> {
        let row = sqlx::query(FIND_BY_ID_SQL)
            .bind(id)
            .fetch_optional(&self.pool)
            .await
            .map_postgres_err()?;
        row.as_ref()
            .map(|row| map_usage_row(row, false))
            .transpose()
    }

    pub async fn list_by_ids(
        &self,
        ids: &[String],
    ) -> Result<Vec<StoredRequestUsageAudit>, DataLayerError> {
        if ids.is_empty() {
            return Ok(Vec::new());
        }
        let sql = FIND_BY_ID_SQL.replacen(
            "WHERE \"usage\".id = $1\nLIMIT 1",
            "WHERE \"usage\".id = ANY($1::TEXT[])\nORDER BY \"usage\".created_at DESC, \"usage\".id ASC",
            1,
        );
        let mut rows = sqlx::query(&sql).bind(ids.to_vec()).fetch(&self.pool);
        let mut items = Vec::new();
        while let Some(row) = rows.try_next().await.map_postgres_err()? {
            items.push(map_usage_row(&row, false)?);
        }
        Ok(items)
    }

    pub async fn read_body_payload(
        &self,
        body_ref: &str,
    ) -> Result<Option<StoredUsageBodyPayload>, DataLayerError> {
        let json_limit =
            aether_data_contracts::repository::usage::MAX_DECOMPRESSED_USAGE_JSON_BYTES as i64;
        let encoded_limit = json_limit + 1024 * 1024;
        let Some((request_id, field)) = parse_usage_body_ref(body_ref) else {
            return Ok(None);
        };
        let canonical_ref = usage_body_ref(&request_id, field);
        let row = sqlx::query(FIND_USAGE_BODY_BLOB_BY_REF_SQL)
            .bind(&canonical_ref)
            .bind(&request_id)
            .bind(field.as_storage_field())
            .bind(encoded_limit)
            .fetch_optional(&self.pool)
            .await
            .map_postgres_err()?;
        if let Some(row) = row {
            return row
                .try_get::<Option<Vec<u8>>, _>("payload_gzip")
                .map_postgres_err()?
                .map(|bytes| Some(StoredUsageBodyPayload::Gzip(bytes)))
                .ok_or_else(|| {
                    DataLayerError::UnexpectedValue(format!(
                        "encoded usage json exceeds {encoded_limit} bytes"
                    ))
                });
        }
        let (inline_column, compressed_column) = usage_body_sql_columns(field);
        let row = sqlx::query(&format!(
            "SELECT CASE WHEN octet_length({inline_column}::text) <= $2 THEN {inline_column}::text END AS inline_body, CASE WHEN octet_length({compressed_column}) <= $3 THEN {compressed_column} END AS compressed_body, (COALESCE(octet_length({inline_column}::text) > $2, false) OR ({inline_column} IS NULL AND COALESCE(octet_length({compressed_column}) > $3, false))) AS too_large FROM \"usage\" WHERE request_id = $1 LIMIT 1"
        ))
        .bind(request_id)
        .bind(json_limit)
        .bind(encoded_limit)
        .fetch_optional(&self.pool)
        .await
        .map_postgres_err()?;
        let Some(row) = row else {
            return Ok(None);
        };
        if row.try_get::<bool, _>("too_large").map_postgres_err()? {
            return Err(DataLayerError::UnexpectedValue(
                "encoded usage json exceeds preview limit".to_string(),
            ));
        }
        if let Some(body) = row
            .try_get::<Option<String>, _>("inline_body")
            .map_postgres_err()?
        {
            return Ok(Some(StoredUsageBodyPayload::Json(body.into_bytes())));
        }
        Ok(row
            .try_get::<Option<Vec<u8>>, _>("compressed_body")
            .map_postgres_err()?
            .map(StoredUsageBodyPayload::Gzip))
    }

    pub async fn resolve_body_ref(&self, body_ref: &str) -> Result<Option<Value>, DataLayerError> {
        let Some(payload) = self.read_body_payload(body_ref).await? else {
            return Ok(None);
        };
        decode_usage_body_in_background(move || match payload {
            StoredUsageBodyPayload::Gzip(bytes) => inflate_usage_json_value(&bytes).map(Some),
            StoredUsageBodyPayload::Json(bytes) => {
                let bytes = read_decompressed_usage_json(std::io::Cursor::new(bytes))?;
                serde_json::from_slice(&bytes).map(Some).map_err(|error| {
                    DataLayerError::UnexpectedValue(format!(
                        "failed to parse decompressed usage json: {error}"
                    ))
                })
            }
        })
        .await
    }

    async fn hydrate_usage_body_refs(
        &self,
        mut usage: StoredRequestUsageAudit,
    ) -> Result<StoredRequestUsageAudit, DataLayerError> {
        if usage.request_body.is_none() {
            usage.request_body = self
                .resolve_usage_body_ref(&usage, UsageBodyField::RequestBody)
                .await?;
        }
        if usage.provider_request_body.is_none() {
            usage.provider_request_body = self
                .resolve_usage_body_ref(&usage, UsageBodyField::ProviderRequestBody)
                .await?;
        }
        if usage.response_body.is_none() {
            usage.response_body = self
                .resolve_usage_body_ref(&usage, UsageBodyField::ResponseBody)
                .await?;
        }
        if usage.client_response_body.is_none() {
            usage.client_response_body = self
                .resolve_usage_body_ref(&usage, UsageBodyField::ClientResponseBody)
                .await?;
        }
        Ok(usage)
    }

    async fn resolve_usage_body_ref(
        &self,
        usage: &StoredRequestUsageAudit,
        field: UsageBodyField,
    ) -> Result<Option<Value>, DataLayerError> {
        let body_ref = usage
            .body_ref(field)
            .and_then(|body_ref| canonical_usage_body_ref_for(body_ref, &usage.request_id, field));
        match body_ref.as_deref() {
            Some(body_ref) => self.resolve_body_ref(body_ref).await,
            None => Ok(None),
        }
    }
}
