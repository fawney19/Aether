pub(in crate::usage) const APPLY_API_KEY_USAGE_DELTA_SQL: &str =
    include_str!("../queries/apply_api_key_usage_delta_sql.sql");

pub(in crate::usage) const APPLY_GLOBAL_MODEL_USAGE_DELTA_SQL: &str =
    include_str!("../queries/apply_global_model_usage_delta_sql.sql");

pub(in crate::usage) const RESET_API_KEY_USAGE_STATS_SQL: &str =
    include_str!("../queries/reset_api_key_usage_stats_sql.sql");

pub(in crate::usage) const REBUILD_API_KEY_USAGE_STATS_SQL: &str =
    include_str!("../queries/rebuild_api_key_usage_stats_sql.sql");

pub(in crate::usage) const APPLY_PROVIDER_API_KEY_USAGE_DELTA_SQL: &str =
    include_str!("../queries/apply_provider_api_key_usage_delta_sql.sql");

pub(in crate::usage) const INSERT_USAGE_COUNTER_DELTA_SQL: &str = r#"
INSERT INTO usage_counter_deltas (
  id,
  request_id,
  kind,
  target_id,
  target_tunnel_generation,
  request_count_delta,
  total_requests_delta,
  success_count_delta,
  error_count_delta,
  dns_failures_delta,
  stream_errors_delta,
  total_tokens_delta,
  total_cost_usd_delta,
  total_response_time_ms_delta,
  last_used_at_unix_secs,
  last_used_ip,
  candidate_last_used_at_unix_secs,
  removed_last_used_at_unix_secs,
  usage_created_at_unix_secs
) VALUES (
  $1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14, $15, $16, $17, $18, $19
)
"#;
pub(in crate::usage) const INSERT_USAGE_COUNTER_DELTAS_PREFIX_SQL: &str = r#"
INSERT INTO usage_counter_deltas (
  id,
  request_id,
  kind,
  target_id,
  target_tunnel_generation,
  request_count_delta,
  total_requests_delta,
  success_count_delta,
  error_count_delta,
  dns_failures_delta,
  stream_errors_delta,
  total_tokens_delta,
  total_cost_usd_delta,
  total_response_time_ms_delta,
  last_used_at_unix_secs,
  last_used_ip,
  candidate_last_used_at_unix_secs,
  removed_last_used_at_unix_secs,
  usage_created_at_unix_secs
) "#;
pub(in crate::usage) const USAGE_COUNTER_DELTA_INSERT_BINDS_PER_ROW: usize = 19;
pub(in crate::usage) const USAGE_COUNTER_DELTA_INSERT_BATCH_SIZE: usize =
    u16::MAX as usize / USAGE_COUNTER_DELTA_INSERT_BINDS_PER_ROW;

pub(in crate::usage) const CLAIM_USAGE_COUNTER_DELTAS_SQL: &str = r#"
WITH claimed AS (
  SELECT id
  FROM usage_counter_deltas
  WHERE processed_at IS NULL
  ORDER BY created_at ASC, id ASC
  LIMIT $1
  FOR UPDATE SKIP LOCKED
)
SELECT
  delta.id,
  delta.kind,
  delta.target_id,
  delta.target_tunnel_generation,
  delta.request_count_delta,
  delta.total_requests_delta,
  delta.success_count_delta,
  delta.error_count_delta,
  delta.dns_failures_delta,
  delta.stream_errors_delta,
  delta.total_tokens_delta,
  delta.total_cost_usd_delta,
  delta.total_response_time_ms_delta,
  delta.last_used_at_unix_secs,
  delta.last_used_ip,
  delta.candidate_last_used_at_unix_secs,
  delta.removed_last_used_at_unix_secs,
  delta.usage_created_at_unix_secs
FROM usage_counter_deltas AS delta
JOIN claimed ON claimed.id = delta.id
ORDER BY delta.created_at ASC, delta.id ASC
"#;

pub(in crate::usage) const READ_USAGE_COUNTER_HEALTH_SQL: &str = r#"
SELECT
  (
    SELECT COUNT(*)::BIGINT
    FROM usage_counter_deltas
    WHERE processed_at IS NULL
  ) AS pending_rows,
  (
    SELECT COUNT(*)::BIGINT
    FROM usage_counter_deltas
    WHERE processed_at IS NOT NULL
  ) AS processed_rows,
  (
    SELECT CAST(EXTRACT(EPOCH FROM MIN(created_at)) AS BIGINT)
    FROM usage_counter_deltas
    WHERE processed_at IS NULL
  ) AS oldest_pending_created_at_unix_secs,
  (
    SELECT CAST(EXTRACT(EPOCH FROM MAX(processed_at)) AS BIGINT)
    FROM usage_counter_deltas
    WHERE processed_at IS NOT NULL
  ) AS latest_processed_at_unix_secs
"#;

pub(in crate::usage) const READ_PENDING_USAGE_COUNTER_DELTAS_BY_KIND_SQL: &str = r#"
SELECT kind, COUNT(*)::BIGINT AS pending_rows
FROM usage_counter_deltas
WHERE processed_at IS NULL
GROUP BY kind
ORDER BY kind ASC
"#;

// Frequent metrics must not count the unbounded processed history. Grouping the pending partial
// index once provides exact per-kind counts; the repository derives the exact total and global
// oldest timestamp from those disjoint groups.
pub(in crate::usage) const READ_USAGE_COUNTER_PENDING_HEALTH_SQL: &str = r#"
SELECT
  kind,
  COUNT(*)::BIGINT AS pending_rows,
  CAST(EXTRACT(EPOCH FROM MIN(created_at)) AS BIGINT)
    AS oldest_pending_created_at_unix_secs
FROM usage_counter_deltas
WHERE processed_at IS NULL
GROUP BY kind
ORDER BY kind ASC
"#;

pub(in crate::usage) const MARK_USAGE_COUNTER_DELTAS_PROCESSED_SQL: &str = r#"
UPDATE usage_counter_deltas
SET processed_at = NOW()
WHERE id = ANY($1::TEXT[])
"#;
pub(in crate::usage) const DELETE_PROCESSED_USAGE_COUNTER_DELTAS_SQL: &str = r#"
WITH doomed AS (
  SELECT id
  FROM usage_counter_deltas
  WHERE processed_at IS NOT NULL
    AND processed_at < TO_TIMESTAMP($1::double precision)
  ORDER BY processed_at ASC, created_at ASC, id ASC
  LIMIT $2
)
DELETE FROM usage_counter_deltas AS delta
USING doomed
WHERE delta.id = doomed.id
"#;
pub(in crate::usage) const TRY_LOCK_USAGE_COUNTER_FLUSH_SQL: &str =
    "SELECT pg_try_advisory_xact_lock(hashtext('usage_counter_flush')::BIGINT) AS locked";

pub(in crate::usage) const USAGE_COUNTER_KIND_API_KEY: &str = "api_key";
pub(in crate::usage) const USAGE_COUNTER_KIND_PROVIDER_API_KEY: &str = "provider_api_key";
pub(in crate::usage) const USAGE_COUNTER_KIND_MODEL: &str = "model";
pub(in crate::usage) const USAGE_COUNTER_KIND_PROVIDER_MONTHLY: &str = "provider_monthly";
pub(in crate::usage) const USAGE_COUNTER_KIND_PROXY_NODE: &str = "proxy_node";
pub(in crate::usage) const USAGE_COUNTER_KIND_MANAGEMENT_TOKEN: &str = "management_token";
pub(in crate::usage) const USAGE_COUNTER_KIND_API_KEY_LAST_USED: &str = "api_key_last_used";

pub(in crate::usage) const APPLY_PROVIDER_MONTHLY_USAGE_DELTA_SQL: &str = r#"
UPDATE providers
SET
  monthly_used_usd = COALESCE(monthly_used_usd, 0) + $2,
  updated_at = NOW()
WHERE id = $1
"#;

pub(in crate::usage) const APPLY_PROXY_NODE_COUNTER_DELTA_SQL: &str = r#"
UPDATE proxy_nodes
SET
  total_requests = total_requests + GREATEST($2::bigint, 0),
  failed_requests = failed_requests + GREATEST($3::bigint, 0),
  dns_failures = dns_failures + GREATEST($4::bigint, 0),
  stream_errors = stream_errors + GREATEST($5::bigint, 0),
  updated_at = NOW()
WHERE id = $1
  AND tunnel_generation = $6
"#;

pub(in crate::usage) const APPLY_MANAGEMENT_TOKEN_COUNTER_DELTA_SQL: &str = r#"
UPDATE management_tokens
SET
  usage_count = COALESCE(usage_count, 0) + GREATEST($2::bigint, 0),
  last_used_at = CASE
    WHEN $3::double precision IS NULL THEN last_used_at
    ELSE GREATEST(COALESCE(last_used_at, TO_TIMESTAMP(0)), TO_TIMESTAMP($3::double precision))
  END,
  last_used_ip = COALESCE($4, last_used_ip),
  updated_at = NOW()
WHERE id = $1
"#;

pub(in crate::usage) const APPLY_API_KEY_LAST_USED_DELTA_SQL: &str = r#"
UPDATE api_keys
SET last_used_at = GREATEST(COALESCE(last_used_at, TO_TIMESTAMP(0)), TO_TIMESTAMP($2::double precision))
WHERE id = $1
"#;

pub(in crate::usage) const RESET_PROVIDER_API_KEY_USAGE_STATS_SQL: &str =
    include_str!("../queries/reset_provider_api_key_usage_stats_sql.sql");

pub(in crate::usage) const REBUILD_PROVIDER_API_KEY_USAGE_STATS_SQL: &str =
    include_str!("../queries/rebuild_provider_api_key_usage_stats_sql.sql");

pub(in crate::usage) const REBUILD_PROVIDER_API_KEY_CODEX_WINDOW_USAGE_STATS_SQL: &str =
    include_str!("../queries/rebuild_provider_api_key_codex_window_usage_stats_sql.sql");
