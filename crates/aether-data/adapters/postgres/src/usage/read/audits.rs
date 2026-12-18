use super::filters::{
    push_dashboard_eligibility_filter, push_postgres_usage_client_family_filter,
    push_postgres_usage_exclude_unknown_filter, push_postgres_usage_excluded_status_codes,
    push_postgres_usage_websocket_filter, push_usage_analytics_drilldown, UsageAnalyticsDrilldown,
};
use crate::error::SqlxResultExt;
use crate::usage::mapping::rows::map_usage_row;
use crate::usage::SqlxUsageReadRepository;
use aether_data_contracts::repository::usage::{
    StoredRequestUsageAudit, UsageAuditKeywordSearchQuery, UsageAuditListQuery,
};
use aether_data_contracts::DataLayerError;
use futures_util::TryStreamExt;
use sqlx::{Postgres, QueryBuilder, Row};

pub(in crate::usage) const LIST_USAGE_AUDITS_PREFIX: &str =
    include_str!("../queries/list_usage_audits_prefix.sql");

pub(in crate::usage) const LIST_RECENT_USAGE_AUDITS_PREFIX: &str =
    include_str!("../queries/list_recent_usage_audits_prefix.sql");

impl SqlxUsageReadRepository {
    pub async fn list_usage_audits(
        &self,
        query: &UsageAuditListQuery,
    ) -> Result<Vec<StoredRequestUsageAudit>, DataLayerError> {
        let mut builder = QueryBuilder::<Postgres>::new(LIST_USAGE_AUDITS_PREFIX);
        let mut has_where = false;

        if let Some(created_from_unix_secs) = query.created_from_unix_secs {
            builder.push(if has_where { " AND " } else { " WHERE " });
            has_where = true;
            builder
                .push("\"usage\".created_at >= TO_TIMESTAMP(")
                .push_bind(created_from_unix_secs as f64)
                .push("::double precision)");
        }
        if let Some(created_until_unix_secs) = query.created_until_unix_secs {
            builder.push(if has_where { " AND " } else { " WHERE " });
            has_where = true;
            builder
                .push("\"usage\".created_at < TO_TIMESTAMP(")
                .push_bind(created_until_unix_secs as f64)
                .push("::double precision)");
        }
        push_usage_analytics_drilldown(
            &mut builder,
            &mut has_where,
            UsageAnalyticsDrilldown {
                provider_id: query.provider_id.as_deref(),
                api_key_id: query.api_key_id.as_deref(),
                request_id: query.request_id.as_deref(),
                attribution_kind: query.attribution_kind.as_deref(),
                actor_user_id: query.actor_user_id.as_deref(),
                endpoint_kind: query.endpoint_kind.as_deref(),
                request_type: query.request_type.as_deref(),
                slow_threshold_ms: query.slow_threshold_ms,
                has_format_conversion: query.has_format_conversion,
            },
        );
        if let Some(user_id) = query.user_id.as_deref() {
            builder.push(if has_where { " AND " } else { " WHERE " });
            has_where = true;
            builder
                .push("\"usage\".user_id = ")
                .push_bind(user_id.to_string());
        }
        if let Some(provider_name) = query.provider_name.as_deref() {
            builder.push(if has_where { " AND " } else { " WHERE " });
            has_where = true;
            builder
                .push("\"usage\".provider_name = ")
                .push_bind(provider_name.to_string());
        }
        if let Some(model) = query.model.as_deref() {
            builder.push(if has_where { " AND " } else { " WHERE " });
            has_where = true;
            builder
                .push("\"usage\".model = ")
                .push_bind(model.to_string());
        }
        if let Some(api_format) = query.api_format.as_deref() {
            builder.push(if has_where { " AND " } else { " WHERE " });
            has_where = true;
            builder
                .push("\"usage\".api_format = ")
                .push_bind(api_format.to_string());
        }
        push_postgres_usage_client_family_filter(
            &mut builder,
            &mut has_where,
            query.client_family.as_deref(),
        );
        push_postgres_usage_exclude_unknown_filter(
            &mut builder,
            &mut has_where,
            query.exclude_unknown_model_or_provider,
        );
        if let Some(statuses) = query.statuses.as_deref() {
            if !statuses.is_empty() {
                builder.push(if has_where { " AND " } else { " WHERE " });
                has_where = true;
                builder.push("\"usage\".status IN (");
                let mut separated = builder.separated(", ");
                for status in statuses {
                    separated.push_bind(status.to_string());
                }
                separated.push_unseparated(")");
            }
        }
        push_postgres_usage_excluded_status_codes(
            &mut builder,
            &mut has_where,
            &query.exclude_status_codes,
        );
        if let Some(is_stream) = query.is_stream {
            builder.push(if has_where { " AND " } else { " WHERE " });
            has_where = true;
            builder.push("\"usage\".is_stream = ").push_bind(is_stream);
        }
        push_postgres_usage_websocket_filter(&mut builder, &mut has_where, query.is_websocket);
        if query.error_only {
            builder.push(if has_where { " AND " } else { " WHERE " });
            builder.push(
                "(\"usage\".status = 'failed' \
OR COALESCE(\"usage\".status_code, 0) >= 400 \
OR (\"usage\".error_message IS NOT NULL AND BTRIM(\"usage\".error_message) <> ''))",
            );
        }

        if query.newest_first {
            builder.push(" ORDER BY \"usage\".created_at DESC, \"usage\".id ASC");
        } else {
            builder.push(" ORDER BY \"usage\".created_at ASC, \"usage\".request_id ASC");
        }
        if let Some(limit) = query.limit {
            builder.push(" LIMIT ").push_bind(limit as i64);
        }
        if let Some(offset) = query.offset {
            builder.push(" OFFSET ").push_bind(offset as i64);
        }
        let query = builder.build();
        let mut rows = query.fetch(&self.pool);
        let mut items = Vec::new();
        while let Some(row) = rows.try_next().await.map_postgres_err()? {
            items.push(map_usage_row(&row, false)?);
        }
        Ok(items)
    }

    pub async fn list_usage_audits_by_keyword_search(
        &self,
        query: &UsageAuditKeywordSearchQuery,
    ) -> Result<Vec<StoredRequestUsageAudit>, DataLayerError> {
        let mut builder = QueryBuilder::<Postgres>::new(LIST_USAGE_AUDITS_PREFIX);
        let mut has_where = false;

        if let Some(created_from_unix_secs) = query.created_from_unix_secs {
            builder.push(if has_where { " AND " } else { " WHERE " });
            has_where = true;
            builder
                .push("\"usage\".created_at >= TO_TIMESTAMP(")
                .push_bind(created_from_unix_secs as f64)
                .push("::double precision)");
        }
        if let Some(created_until_unix_secs) = query.created_until_unix_secs {
            builder.push(if has_where { " AND " } else { " WHERE " });
            has_where = true;
            builder
                .push("\"usage\".created_at < TO_TIMESTAMP(")
                .push_bind(created_until_unix_secs as f64)
                .push("::double precision)");
        }
        push_usage_analytics_drilldown(
            &mut builder,
            &mut has_where,
            UsageAnalyticsDrilldown {
                provider_id: query.provider_id.as_deref(),
                api_key_id: query.api_key_id.as_deref(),
                request_id: query.request_id.as_deref(),
                attribution_kind: query.attribution_kind.as_deref(),
                actor_user_id: query.actor_user_id.as_deref(),
                endpoint_kind: query.endpoint_kind.as_deref(),
                request_type: query.request_type.as_deref(),
                slow_threshold_ms: query.slow_threshold_ms,
                has_format_conversion: query.has_format_conversion,
            },
        );
        if let Some(user_id) = query.user_id.as_deref() {
            builder.push(if has_where { " AND " } else { " WHERE " });
            has_where = true;
            builder
                .push("\"usage\".user_id = ")
                .push_bind(user_id.to_string());
        }
        if let Some(provider_name) = query.provider_name.as_deref() {
            builder.push(if has_where { " AND " } else { " WHERE " });
            has_where = true;
            builder
                .push("\"usage\".provider_name = ")
                .push_bind(provider_name.to_string());
        }
        if let Some(model) = query.model.as_deref() {
            builder.push(if has_where { " AND " } else { " WHERE " });
            has_where = true;
            builder
                .push("\"usage\".model = ")
                .push_bind(model.to_string());
        }
        if let Some(api_format) = query.api_format.as_deref() {
            builder.push(if has_where { " AND " } else { " WHERE " });
            has_where = true;
            builder
                .push("\"usage\".api_format = ")
                .push_bind(api_format.to_string());
        }
        push_postgres_usage_client_family_filter(
            &mut builder,
            &mut has_where,
            query.client_family.as_deref(),
        );
        push_dashboard_eligibility_filter(&mut builder, &mut has_where, query.dashboard_only);
        push_postgres_usage_exclude_unknown_filter(
            &mut builder,
            &mut has_where,
            query.exclude_unknown_model_or_provider,
        );
        if let Some(statuses) = query.statuses.as_deref() {
            if !statuses.is_empty() {
                builder.push(if has_where { " AND " } else { " WHERE " });
                has_where = true;
                builder.push("\"usage\".status IN (");
                let mut separated = builder.separated(", ");
                for status in statuses {
                    separated.push_bind(status.to_string());
                }
                separated.push_unseparated(")");
            }
        }
        push_postgres_usage_excluded_status_codes(
            &mut builder,
            &mut has_where,
            &query.exclude_status_codes,
        );
        if let Some(is_stream) = query.is_stream {
            builder.push(if has_where { " AND " } else { " WHERE " });
            has_where = true;
            builder.push("\"usage\".is_stream = ").push_bind(is_stream);
        }
        push_postgres_usage_websocket_filter(&mut builder, &mut has_where, query.is_websocket);
        if query.error_only {
            builder.push(if has_where { " AND " } else { " WHERE " });
            has_where = true;
            builder.push(
                "(\"usage\".status = 'failed' \
OR COALESCE(\"usage\".status_code, 0) >= 400 \
OR (\"usage\".error_message IS NOT NULL AND BTRIM(\"usage\".error_message) <> ''))",
            );
        }
        for (index, keyword) in query.keywords.iter().enumerate() {
            let keyword = keyword.trim();
            if keyword.is_empty() {
                continue;
            }
            let pattern = format!("%{}%", keyword.to_ascii_lowercase());
            builder.push(if has_where { " AND " } else { " WHERE " });
            has_where = true;
            builder.push("(");
            builder
                .push("LOWER(COALESCE(\"usage\".model, '')) LIKE ")
                .push_bind(pattern.clone());
            builder
                .push(" OR LOWER(COALESCE(\"usage\".provider_name, '')) LIKE ")
                .push_bind(pattern.clone());
            if query.auth_user_reader_available {
                let matched_user_ids = query
                    .matched_user_ids_by_keyword
                    .get(index)
                    .cloned()
                    .unwrap_or_default();
                if !matched_user_ids.is_empty() {
                    builder.push(" OR \"usage\".user_id IN (");
                    let mut separated = builder.separated(", ");
                    for user_id in matched_user_ids {
                        separated.push_bind(user_id);
                    }
                    separated.push_unseparated(")");
                }
            } else {
                builder
                    .push(" OR LOWER(COALESCE(\"usage\".username, '')) LIKE ")
                    .push_bind(pattern.clone());
            }
            if query.auth_api_key_reader_available {
                let matched_ids = query
                    .matched_api_key_ids_by_keyword
                    .get(index)
                    .cloned()
                    .unwrap_or_default();
                if !matched_ids.is_empty() {
                    builder.push(" OR \"usage\".api_key_id IN (");
                    let mut separated = builder.separated(", ");
                    for api_key_id in matched_ids {
                        separated.push_bind(api_key_id);
                    }
                    separated.push_unseparated(")");
                }
            } else {
                builder
                    .push(" OR LOWER(COALESCE(\"usage\".api_key_name, '')) LIKE ")
                    .push_bind(pattern);
            }
            builder.push(")");
        }
        if let Some(username_keyword) = query
            .username_keyword
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
        {
            builder.push(if has_where { " AND " } else { " WHERE " });
            if query.auth_user_reader_available {
                if query.matched_user_ids_for_username.is_empty() {
                    builder.push("FALSE");
                } else {
                    builder.push("\"usage\".user_id IN (");
                    let mut separated = builder.separated(", ");
                    for user_id in &query.matched_user_ids_for_username {
                        separated.push_bind(user_id.clone());
                    }
                    separated.push_unseparated(")");
                }
            } else {
                builder
                    .push("LOWER(COALESCE(\"usage\".username, '')) LIKE ")
                    .push_bind(format!("%{}%", username_keyword.to_ascii_lowercase()));
            }
        }

        if query.newest_first {
            builder.push(" ORDER BY \"usage\".created_at DESC, \"usage\".id ASC");
        } else {
            builder.push(" ORDER BY \"usage\".created_at ASC, \"usage\".request_id ASC");
        }
        if let Some(limit) = query.limit {
            builder.push(" LIMIT ").push_bind(limit as i64);
        }
        if let Some(offset) = query.offset {
            builder.push(" OFFSET ").push_bind(offset as i64);
        }

        let mut rows = builder.build().fetch(&self.pool);
        let mut items = Vec::new();
        while let Some(row) = rows.try_next().await.map_postgres_err()? {
            items.push(map_usage_row(&row, false)?);
        }
        Ok(items)
    }

    pub async fn count_usage_audits(
        &self,
        query: &UsageAuditListQuery,
    ) -> Result<u64, DataLayerError> {
        let mut builder =
            QueryBuilder::<Postgres>::new(r#"SELECT COUNT(*)::BIGINT AS total FROM "usage""#);
        let mut has_where = false;

        if let Some(created_from_unix_secs) = query.created_from_unix_secs {
            builder.push(if has_where { " AND " } else { " WHERE " });
            has_where = true;
            builder
                .push("\"usage\".created_at >= TO_TIMESTAMP(")
                .push_bind(created_from_unix_secs as f64)
                .push("::double precision)");
        }
        if let Some(created_until_unix_secs) = query.created_until_unix_secs {
            builder.push(if has_where { " AND " } else { " WHERE " });
            has_where = true;
            builder
                .push("\"usage\".created_at < TO_TIMESTAMP(")
                .push_bind(created_until_unix_secs as f64)
                .push("::double precision)");
        }
        push_usage_analytics_drilldown(
            &mut builder,
            &mut has_where,
            UsageAnalyticsDrilldown {
                provider_id: query.provider_id.as_deref(),
                api_key_id: query.api_key_id.as_deref(),
                request_id: query.request_id.as_deref(),
                attribution_kind: query.attribution_kind.as_deref(),
                actor_user_id: query.actor_user_id.as_deref(),
                endpoint_kind: query.endpoint_kind.as_deref(),
                request_type: query.request_type.as_deref(),
                slow_threshold_ms: query.slow_threshold_ms,
                has_format_conversion: query.has_format_conversion,
            },
        );
        if let Some(user_id) = query.user_id.as_deref() {
            builder.push(if has_where { " AND " } else { " WHERE " });
            has_where = true;
            builder
                .push("\"usage\".user_id = ")
                .push_bind(user_id.to_string());
        }
        if let Some(provider_name) = query.provider_name.as_deref() {
            builder.push(if has_where { " AND " } else { " WHERE " });
            has_where = true;
            builder
                .push("\"usage\".provider_name = ")
                .push_bind(provider_name.to_string());
        }
        if let Some(model) = query.model.as_deref() {
            builder.push(if has_where { " AND " } else { " WHERE " });
            has_where = true;
            builder
                .push("\"usage\".model = ")
                .push_bind(model.to_string());
        }
        if let Some(api_format) = query.api_format.as_deref() {
            builder.push(if has_where { " AND " } else { " WHERE " });
            has_where = true;
            builder
                .push("\"usage\".api_format = ")
                .push_bind(api_format.to_string());
        }
        push_postgres_usage_client_family_filter(
            &mut builder,
            &mut has_where,
            query.client_family.as_deref(),
        );
        push_postgres_usage_exclude_unknown_filter(
            &mut builder,
            &mut has_where,
            query.exclude_unknown_model_or_provider,
        );
        if let Some(statuses) = query.statuses.as_deref() {
            if !statuses.is_empty() {
                builder.push(if has_where { " AND " } else { " WHERE " });
                has_where = true;
                builder.push("\"usage\".status IN (");
                let mut separated = builder.separated(", ");
                for status in statuses {
                    separated.push_bind(status.to_string());
                }
                separated.push_unseparated(")");
            }
        }
        push_postgres_usage_excluded_status_codes(
            &mut builder,
            &mut has_where,
            &query.exclude_status_codes,
        );
        if let Some(is_stream) = query.is_stream {
            builder.push(if has_where { " AND " } else { " WHERE " });
            has_where = true;
            builder.push("\"usage\".is_stream = ").push_bind(is_stream);
        }
        push_postgres_usage_websocket_filter(&mut builder, &mut has_where, query.is_websocket);
        if query.error_only {
            builder.push(if has_where { " AND " } else { " WHERE " });
            builder.push(
                "(\"usage\".status = 'failed' \
OR COALESCE(\"usage\".status_code, 0) >= 400 \
OR (\"usage\".error_message IS NOT NULL AND BTRIM(\"usage\".error_message) <> ''))",
            );
        }

        let row = builder
            .build()
            .fetch_one(&self.pool)
            .await
            .map_postgres_err()?;
        Ok(row.try_get::<i64, _>("total").map_postgres_err()?.max(0) as u64)
    }

    pub async fn count_usage_audits_by_keyword_search(
        &self,
        query: &UsageAuditKeywordSearchQuery,
    ) -> Result<u64, DataLayerError> {
        let mut builder =
            QueryBuilder::<Postgres>::new(r#"SELECT COUNT(*)::BIGINT AS total FROM "usage""#);
        let mut has_where = false;

        if let Some(created_from_unix_secs) = query.created_from_unix_secs {
            builder.push(if has_where { " AND " } else { " WHERE " });
            has_where = true;
            builder
                .push("\"usage\".created_at >= TO_TIMESTAMP(")
                .push_bind(created_from_unix_secs as f64)
                .push("::double precision)");
        }
        if let Some(created_until_unix_secs) = query.created_until_unix_secs {
            builder.push(if has_where { " AND " } else { " WHERE " });
            has_where = true;
            builder
                .push("\"usage\".created_at < TO_TIMESTAMP(")
                .push_bind(created_until_unix_secs as f64)
                .push("::double precision)");
        }
        push_usage_analytics_drilldown(
            &mut builder,
            &mut has_where,
            UsageAnalyticsDrilldown {
                provider_id: query.provider_id.as_deref(),
                api_key_id: query.api_key_id.as_deref(),
                request_id: query.request_id.as_deref(),
                attribution_kind: query.attribution_kind.as_deref(),
                actor_user_id: query.actor_user_id.as_deref(),
                endpoint_kind: query.endpoint_kind.as_deref(),
                request_type: query.request_type.as_deref(),
                slow_threshold_ms: query.slow_threshold_ms,
                has_format_conversion: query.has_format_conversion,
            },
        );
        if let Some(user_id) = query.user_id.as_deref() {
            builder.push(if has_where { " AND " } else { " WHERE " });
            has_where = true;
            builder
                .push("\"usage\".user_id = ")
                .push_bind(user_id.to_string());
        }
        if let Some(provider_name) = query.provider_name.as_deref() {
            builder.push(if has_where { " AND " } else { " WHERE " });
            has_where = true;
            builder
                .push("\"usage\".provider_name = ")
                .push_bind(provider_name.to_string());
        }
        if let Some(model) = query.model.as_deref() {
            builder.push(if has_where { " AND " } else { " WHERE " });
            has_where = true;
            builder
                .push("\"usage\".model = ")
                .push_bind(model.to_string());
        }
        if let Some(api_format) = query.api_format.as_deref() {
            builder.push(if has_where { " AND " } else { " WHERE " });
            has_where = true;
            builder
                .push("\"usage\".api_format = ")
                .push_bind(api_format.to_string());
        }
        push_postgres_usage_client_family_filter(
            &mut builder,
            &mut has_where,
            query.client_family.as_deref(),
        );
        push_dashboard_eligibility_filter(&mut builder, &mut has_where, query.dashboard_only);
        push_postgres_usage_exclude_unknown_filter(
            &mut builder,
            &mut has_where,
            query.exclude_unknown_model_or_provider,
        );
        if let Some(statuses) = query.statuses.as_deref() {
            if !statuses.is_empty() {
                builder.push(if has_where { " AND " } else { " WHERE " });
                has_where = true;
                builder.push("\"usage\".status IN (");
                let mut separated = builder.separated(", ");
                for status in statuses {
                    separated.push_bind(status.to_string());
                }
                separated.push_unseparated(")");
            }
        }
        push_postgres_usage_excluded_status_codes(
            &mut builder,
            &mut has_where,
            &query.exclude_status_codes,
        );
        if let Some(is_stream) = query.is_stream {
            builder.push(if has_where { " AND " } else { " WHERE " });
            has_where = true;
            builder.push("\"usage\".is_stream = ").push_bind(is_stream);
        }
        push_postgres_usage_websocket_filter(&mut builder, &mut has_where, query.is_websocket);
        if query.error_only {
            builder.push(if has_where { " AND " } else { " WHERE " });
            has_where = true;
            builder.push(
                "(\"usage\".status = 'failed' \
OR COALESCE(\"usage\".status_code, 0) >= 400 \
OR (\"usage\".error_message IS NOT NULL AND BTRIM(\"usage\".error_message) <> ''))",
            );
        }
        for (index, keyword) in query.keywords.iter().enumerate() {
            let keyword = keyword.trim();
            if keyword.is_empty() {
                continue;
            }
            let pattern = format!("%{}%", keyword.to_ascii_lowercase());
            builder.push(if has_where { " AND " } else { " WHERE " });
            has_where = true;
            builder.push("(");
            builder
                .push("LOWER(COALESCE(\"usage\".model, '')) LIKE ")
                .push_bind(pattern.clone());
            builder
                .push(" OR LOWER(COALESCE(\"usage\".provider_name, '')) LIKE ")
                .push_bind(pattern.clone());
            if query.auth_user_reader_available {
                let matched_user_ids = query
                    .matched_user_ids_by_keyword
                    .get(index)
                    .cloned()
                    .unwrap_or_default();
                if !matched_user_ids.is_empty() {
                    builder.push(" OR \"usage\".user_id IN (");
                    let mut separated = builder.separated(", ");
                    for user_id in matched_user_ids {
                        separated.push_bind(user_id);
                    }
                    separated.push_unseparated(")");
                }
            } else {
                builder
                    .push(" OR LOWER(COALESCE(\"usage\".username, '')) LIKE ")
                    .push_bind(pattern.clone());
            }
            if query.auth_api_key_reader_available {
                let matched_ids = query
                    .matched_api_key_ids_by_keyword
                    .get(index)
                    .cloned()
                    .unwrap_or_default();
                if !matched_ids.is_empty() {
                    builder.push(" OR \"usage\".api_key_id IN (");
                    let mut separated = builder.separated(", ");
                    for api_key_id in matched_ids {
                        separated.push_bind(api_key_id);
                    }
                    separated.push_unseparated(")");
                }
            } else {
                builder
                    .push(" OR LOWER(COALESCE(\"usage\".api_key_name, '')) LIKE ")
                    .push_bind(pattern);
            }
            builder.push(")");
        }
        if let Some(username_keyword) = query
            .username_keyword
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
        {
            builder.push(if has_where { " AND " } else { " WHERE " });
            if query.auth_user_reader_available {
                if query.matched_user_ids_for_username.is_empty() {
                    builder.push("FALSE");
                } else {
                    builder.push("\"usage\".user_id IN (");
                    let mut separated = builder.separated(", ");
                    for user_id in &query.matched_user_ids_for_username {
                        separated.push_bind(user_id.clone());
                    }
                    separated.push_unseparated(")");
                }
            } else {
                builder
                    .push("LOWER(COALESCE(\"usage\".username, '')) LIKE ")
                    .push_bind(format!("%{}%", username_keyword.to_ascii_lowercase()));
            }
        }

        let row = builder
            .build()
            .fetch_one(&self.pool)
            .await
            .map_postgres_err()?;
        Ok(row.try_get::<i64, _>("total").map_postgres_err()?.max(0) as u64)
    }

    pub async fn list_recent_usage_audits(
        &self,
        user_id: Option<&str>,
        limit: usize,
    ) -> Result<Vec<StoredRequestUsageAudit>, DataLayerError> {
        let mut builder = QueryBuilder::<Postgres>::new(LIST_RECENT_USAGE_AUDITS_PREFIX);
        if let Some(user_id) = user_id {
            builder
                .push(" WHERE \"usage\".user_id = ")
                .push_bind(user_id.to_string());
        }
        builder
            .push(" ORDER BY \"usage\".created_at DESC, \"usage\".id ASC LIMIT ")
            .push_bind(i64::try_from(limit).map_err(|_| {
                DataLayerError::InvalidInput(format!("invalid recent usage limit: {limit}"))
            })?);
        let query = builder.build();
        let mut rows = query.fetch(&self.pool);
        let mut items = Vec::new();
        while let Some(row) = rows.try_next().await.map_postgres_err()? {
            items.push(map_usage_row(&row, false)?);
        }
        Ok(items)
    }
}
