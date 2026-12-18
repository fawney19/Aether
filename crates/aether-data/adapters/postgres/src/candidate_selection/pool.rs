//! PostgreSQL account-page access for the pool scheduler.
//! Keep active, provider, endpoint, model and format checks ahead of pagination.
//! All SQL fragments are fixed constants. Request inputs are bound parameters.
use aether_data_contracts::repository::candidate_selection::StoredPoolKeyCandidateOrder;
use std::sync::LazyLock;

use super::{
    api_format_aliases, api_format_permission_aliases, dedupe_candidate_selection_rows,
    map_candidate_selection_row, normalize_api_format, sql_match_aliases, DataLayerError,
    SqlxMinimalCandidateSelectionReadRepository, StoredMinimalCandidateSelectionRow,
    StoredPoolKeyCandidateRowsByKeyIdsQuery, StoredPoolKeyCandidateRowsQuery,
};

const GROUP_SQL: &str = r#"
SELECT
  p.id AS provider_id,
  p.name AS provider_name,
  p.provider_type AS provider_type,
  p.provider_priority AS provider_priority,
  p.is_active AS provider_is_active,
  pe.id AS endpoint_id,
  pe.api_format AS endpoint_api_format,
  pe.api_family AS endpoint_api_family,
  pe.endpoint_kind AS endpoint_kind,
  pe.is_active AS endpoint_is_active,
  pak.id AS key_id,
  pak.name AS key_name,
  pak.auth_type AS key_auth_type,
  pak.is_active AS key_is_active,
  pak.api_formats AS key_api_formats,
  pak.allowed_models AS key_allowed_models,
  pak.capabilities AS key_capabilities,
  pak.internal_priority AS key_internal_priority,
  pak.global_priority_by_format AS key_global_priority_by_format,
  m.id AS model_id,
  m.global_model_id AS global_model_id,
  gm.name AS global_model_name,
  CASE
    WHEN gm.config IS NOT NULL THEN gm.config -> 'model_mappings'
    ELSE NULL
  END AS global_model_mappings,
  CASE
    WHEN gm.config IS NOT NULL AND gm.config ? 'streaming'
      THEN (gm.config ->> 'streaming')::BOOLEAN
    ELSE NULL
  END AS global_model_supports_streaming,
  m.provider_model_name AS model_provider_model_name,
  m.provider_model_mappings AS model_provider_model_mappings,
  m.supports_streaming AS model_supports_streaming,
  m.is_active AS model_is_active,
  m.is_available AS model_is_available
FROM providers p
INNER JOIN provider_endpoints pe
  ON pe.provider_id = p.id
INNER JOIN models m
  ON m.provider_id = p.id
INNER JOIN global_models gm
  ON gm.id = m.global_model_id
INNER JOIN LATERAL (
{page}
) pak ON TRUE
WHERE p.is_active = TRUE
  AND pe.is_active = TRUE
  AND m.is_active = TRUE
  AND m.is_available = TRUE
  AND gm.is_active = TRUE
  AND LOWER(pe.api_format) = LOWER($1)
  AND p.id = $2
  AND pe.id = $3
  AND m.id = $4
"#;

// Only the fields needed by the scheduler are carried through the page.
pub(super) const ELIGIBLE_POOL_KEYS: &str = r#"
SELECT pak.id, pak.name, pak.auth_type, pak.is_active, pak.api_formats,
       pak.allowed_models, pak.capabilities, pak.internal_priority,
       pak.global_priority_by_format, pak.last_used_at
FROM provider_api_keys pak
WHERE pak.provider_id = p.id
  AND pak.is_active IS TRUE
  -- Reject unsupported formats before evaluating the provider rules.
  -- Most restricted keys name a single format, so avoid a set-returning scan.
  AND CASE WHEN
    CASE
      WHEN pak.api_formats IS NULL THEN TRUE
      WHEN json_array_length(pak.api_formats) = 1
        THEN LOWER(BTRIM(pak.api_formats ->> 0)) = ANY($5::text[])
      ELSE EXISTS (
        SELECT 1
        FROM json_array_elements_text(pak.api_formats) AS fmt(value)
        WHERE LOWER(BTRIM(fmt.value)) = ANY($5::text[])
      )
    END
  THEN (
    (
      LOWER(BTRIM(p.provider_type)) = 'codex'
      AND LOWER(BTRIM(pak.auth_type)) = 'oauth'
      AND LOWER($6) IN ('openai:responses', 'openai:responses:compact', 'openai:search', 'openai:image', 'codex:live')
    )
    OR (
      LOWER(BTRIM(p.provider_type)) = 'chatgpt_web'
      AND LOWER(BTRIM(pak.auth_type)) IN ('oauth', 'bearer')
      AND LOWER($6) = 'openai:image'
    )
    OR (
      LOWER(BTRIM(p.provider_type)) = 'claude_code'
      AND LOWER(BTRIM(pak.auth_type)) = 'oauth'
      AND LOWER($6) = 'claude:messages'
    )
    OR (
      LOWER(BTRIM(p.provider_type)) = 'kiro'
      AND LOWER($6) = 'claude:messages'
      AND (
        LOWER(BTRIM(pak.auth_type)) = 'oauth'
        OR (
          LOWER(BTRIM(pak.auth_type)) = 'bearer'
          AND pak.auth_config IS NOT NULL
          AND BTRIM(pak.auth_config) <> ''
        )
      )
    )
      OR (
        LOWER(BTRIM(p.provider_type)) = 'grok'
        AND LOWER(BTRIM(pak.auth_type)) = 'oauth'
        AND LOWER($6) IN ('openai:chat', 'openai:responses', 'claude:messages', 'openai:image')
      )
      OR (
        LOWER(BTRIM(p.provider_type)) = 'xai'
        AND LOWER(BTRIM(pak.auth_type)) IN ('oauth', 'bearer', 'api_key')
        AND LOWER($6) IN ('openai:responses', 'openai:responses:compact', 'openai:image', 'openai:video')
      )
    OR (
      LOWER(BTRIM(p.provider_type)) IN ('gemini_cli', 'antigravity')
      AND LOWER(BTRIM(pak.auth_type)) = 'oauth'
      AND LOWER($6) = 'gemini:generate_content'
    )
    OR (
      LOWER(BTRIM(p.provider_type)) = 'windsurf'
      AND LOWER(BTRIM(pak.auth_type)) IN ('oauth', 'api_key', 'bearer')
      AND LOWER($6) = 'openai:chat'
    )
    OR (
      LOWER(BTRIM(p.provider_type)) = 'vertex_ai'
      AND LOWER(BTRIM(pak.auth_type)) IN ('api_key', 'service_account', 'vertex_ai')
      AND LOWER($6) IN ('gemini:generate_content', 'gemini:embedding')
    )
    OR (
      LOWER(BTRIM(p.provider_type)) NOT IN (
        'chatgpt_web',
        'claude_code',
        'codex',
        'gemini_cli',
        'grok',
        'vertex_ai',
        'antigravity',
        'kiro',
        'windsurf',
        'xai'
      )
      AND LOWER(BTRIM(pak.auth_type)) <> 'oauth'
    )
  ) ELSE FALSE END
"#;

fn ordered_page(order: &str) -> String {
    let page = format!("{ELIGIBLE_POOL_KEYS} ORDER BY {order} LIMIT $7 OFFSET $8");
    // Specify output order as well. The outer sort is at most one page.
    format!("{}ORDER BY {order}", GROUP_SQL.replace("{page}", &page))
}

fn balanced_page(continuation: bool) -> String {
    // A continuation can start on either side of the ring. The range floor
    // is a constant for the statement, so even a generic plan can seek into
    // the index. An empty digest sorts before every hex MD5 value.
    let (tail, head) = if continuation {
        (
            r#"md5($10::text) COLLATE "C" >= md5($9::text)
    AND (md5(pak.id::text) COLLATE "C", pak.id) > (md5($10::text), $10::text)"#,
            r#"AND (md5(pak.id::text) COLLATE "C", pak.id) > (
       CASE WHEN md5($10::text) COLLATE "C" < md5($9::text)
            THEN md5($10::text) ELSE '' END, $10::text)"#,
        )
    } else {
        (r#"md5(pak.id::text) COLLATE "C" >= md5($9::text)"#, "")
    };
    // The expression and collation match ix_pool_key_hash. Probe from the
    // request's start position, then visit only the missing prefix. The two
    // ranges partition the IDs, including when the seed equals a key ID.
    // Reusing the same seed across offsets yields one stable traversal.
    let page = format!(
        r#"
WITH after_seed AS MATERIALIZED (
  {ELIGIBLE_POOL_KEYS}
    AND {tail}
  ORDER BY md5(pak.id::text) COLLATE "C", pak.id
  LIMIT ($7::bigint + $8::bigint)
), before_seed AS (
  {ELIGIBLE_POOL_KEYS}
    AND md5(pak.id::text) COLLATE "C" < md5($9::text)
    {head}
  ORDER BY md5(pak.id::text) COLLATE "C", pak.id
  LIMIT ($7::bigint + $8::bigint - (SELECT count(*) FROM after_seed))
)
SELECT * FROM (
  SELECT 0 AS segment, * FROM after_seed
  UNION ALL
  SELECT 1 AS segment, * FROM before_seed
) parts
ORDER BY segment, md5(id::text) COLLATE "C", id
LIMIT $7 OFFSET $8
"#
    );
    format!(
        r#"{}ORDER BY pak.segment, md5(pak.id::text) COLLATE "C", pak.id"#,
        GROUP_SQL.replace("{page}", &page)
    )
}

pub(super) fn pool_key_candidate_selection_sql(
    order: &StoredPoolKeyCandidateOrder,
) -> &'static str {
    static PRIORITY: LazyLock<String> =
        LazyLock::new(|| ordered_page("pak.internal_priority ASC, pak.id ASC"));
    static LRU: LazyLock<String> = LazyLock::new(|| {
        ordered_page("pak.last_used_at ASC NULLS FIRST, pak.internal_priority ASC, pak.id ASC")
    });
    static AFFINITY: LazyLock<String> = LazyLock::new(|| {
        ordered_page("pak.last_used_at DESC NULLS LAST, pak.internal_priority ASC, pak.id ASC")
    });
    static SINGLE: LazyLock<String> = LazyLock::new(|| {
        ordered_page("pak.internal_priority ASC, pak.last_used_at DESC NULLS LAST, pak.id ASC")
    });
    static BALANCE: LazyLock<String> = LazyLock::new(|| balanced_page(false));
    static BALANCE_AFTER: LazyLock<String> = LazyLock::new(|| balanced_page(true));
    match order {
        StoredPoolKeyCandidateOrder::InternalPriority => &PRIORITY,
        StoredPoolKeyCandidateOrder::Lru => &LRU,
        StoredPoolKeyCandidateOrder::CacheAffinity => &AFFINITY,
        StoredPoolKeyCandidateOrder::SingleAccount => &SINGLE,
        StoredPoolKeyCandidateOrder::LoadBalance { .. } => &BALANCE,
        StoredPoolKeyCandidateOrder::LoadBalanceAfter { .. } => &BALANCE_AFTER,
    }
}

// Ranked IDs already have an explicit order. Sort once after merging format aliases.
static BY_IDS: LazyLock<String> = LazyLock::new(|| {
    GROUP_SQL.replace(
        "{page}",
        &format!("{ELIGIBLE_POOL_KEYS} AND pak.id = ANY($7::text[])"),
    )
});

impl SqlxMinimalCandidateSelectionReadRepository {
    pub async fn list_pool_key_rows_for_group(
        &self,
        query: &StoredPoolKeyCandidateRowsQuery,
    ) -> Result<Vec<StoredMinimalCandidateSelectionRow>, DataLayerError> {
        let mut rows = Vec::new();
        let canonical_api_format = normalize_api_format(&query.api_format);
        let storage_aliases = api_format_aliases(&canonical_api_format);
        let sql_match_aliases =
            sql_match_aliases(&api_format_permission_aliases(&canonical_api_format));
        let limit = i64::from(query.limit.max(1));
        let offset = i64::from(query.offset);
        let sql = pool_key_candidate_selection_sql(&query.order);
        for api_format in storage_aliases {
            let mut query_builder = sqlx::query(sql)
                .bind(api_format)
                .bind(query.provider_id.as_str())
                .bind(query.endpoint_id.as_str())
                .bind(query.model_id.as_str())
                .bind(&sql_match_aliases)
                .bind(&canonical_api_format)
                .bind(limit)
                .bind(offset);
            query_builder = match &query.order {
                StoredPoolKeyCandidateOrder::LoadBalance { seed } => {
                    query_builder.bind(seed.as_str())
                }
                StoredPoolKeyCandidateOrder::LoadBalanceAfter { seed, after_key_id } => {
                    query_builder
                        .bind(seed.as_str())
                        .bind(after_key_id.as_str())
                }
                _ => query_builder,
            };
            rows.extend(
                Self::collect_query_rows(
                    query_builder.fetch(&self.pool),
                    map_candidate_selection_row,
                )
                .await?,
            );
        }
        Ok(dedupe_candidate_selection_rows(rows))
    }

    pub async fn list_pool_key_rows_for_group_key_ids(
        &self,
        query: &StoredPoolKeyCandidateRowsByKeyIdsQuery,
    ) -> Result<Vec<StoredMinimalCandidateSelectionRow>, DataLayerError> {
        if query.key_ids.is_empty() {
            return Ok(Vec::new());
        }
        let mut rows = Vec::new();
        let canonical_api_format = normalize_api_format(&query.api_format);
        let storage_aliases = api_format_aliases(&canonical_api_format);
        let sql_match_aliases =
            sql_match_aliases(&api_format_permission_aliases(&canonical_api_format));
        let sql = BY_IDS.as_str();
        for api_format in storage_aliases {
            rows.extend(
                Self::collect_query_rows(
                    sqlx::query(sql)
                        .bind(api_format)
                        .bind(query.provider_id.as_str())
                        .bind(query.endpoint_id.as_str())
                        .bind(query.model_id.as_str())
                        .bind(&sql_match_aliases)
                        .bind(&canonical_api_format)
                        .bind(&query.key_ids)
                        .fetch(&self.pool),
                    map_candidate_selection_row,
                )
                .await?,
            );
        }
        let key_order = query
            .key_ids
            .iter()
            .enumerate()
            .map(|(index, key_id)| (key_id.as_str(), index))
            .collect::<std::collections::BTreeMap<_, _>>();
        let mut rows = dedupe_candidate_selection_rows(rows);
        rows.sort_by(|left, right| {
            key_order
                .get(left.key_id.as_str())
                .cmp(&key_order.get(right.key_id.as_str()))
                .then(left.key_id.cmp(&right.key_id))
        });
        Ok(rows)
    }
}
