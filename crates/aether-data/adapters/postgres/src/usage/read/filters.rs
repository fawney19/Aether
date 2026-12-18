use sqlx::{Postgres, QueryBuilder};

pub(in crate::usage) struct UsageAnalyticsDrilldown<'a> {
    pub(in crate::usage) provider_id: Option<&'a str>,
    pub(in crate::usage) api_key_id: Option<&'a str>,
    pub(in crate::usage) request_id: Option<&'a str>,
    pub(in crate::usage) attribution_kind: Option<&'a str>,
    pub(in crate::usage) actor_user_id: Option<&'a str>,
    pub(in crate::usage) endpoint_kind: Option<&'a str>,
    pub(in crate::usage) request_type: Option<&'a str>,
    pub(in crate::usage) slow_threshold_ms: Option<u64>,
    pub(in crate::usage) has_format_conversion: Option<bool>,
}

pub(in crate::usage) fn push_usage_analytics_drilldown(
    builder: &mut QueryBuilder<'_, Postgres>,
    has_where: &mut bool,
    filters: UsageAnalyticsDrilldown<'_>,
) {
    for (column, value) in [
        ("provider_id", filters.provider_id),
        ("api_key_id", filters.api_key_id),
        ("request_id", filters.request_id),
        ("endpoint_kind", filters.endpoint_kind),
        ("request_type", filters.request_type),
    ] {
        if let Some(value) = value {
            builder.push(if *has_where { " AND " } else { " WHERE " });
            *has_where = true;
            builder
                .push("\"usage\".")
                .push(column)
                .push(" = ")
                .push_bind(value.to_string());
        }
    }
    for (column, value) in [
        ("attribution_kind", filters.attribution_kind),
        ("actor_user_id", filters.actor_user_id),
    ] {
        if let Some(value) = value {
            builder.push(if *has_where { " AND " } else { " WHERE " });
            *has_where = true;
            builder.push("EXISTS(SELECT 1 FROM usage_analytics_facts_v1 f WHERE f.request_id=\"usage\".request_id AND f.").push(column).push(" = ").push_bind(value.to_string()).push(")");
        }
    }
    if let Some(value) = filters.slow_threshold_ms {
        builder.push(if *has_where { " AND " } else { " WHERE " });
        *has_where = true;
        builder
            .push("\"usage\".response_time_ms >= ")
            .push_bind(i64::try_from(value).unwrap_or(i64::MAX));
    }
    if let Some(value) = filters.has_format_conversion {
        builder.push(if *has_where { " AND " } else { " WHERE " });
        *has_where = true;
        builder
            .push("\"usage\".has_format_conversion = ")
            .push_bind(value);
    }
}

pub(in crate::usage) fn push_postgres_usage_excluded_status_codes(
    builder: &mut QueryBuilder<'_, Postgres>,
    has_where: &mut bool,
    status_codes: &[u16],
) {
    if status_codes.is_empty() {
        return;
    }
    builder.push(if *has_where { " AND " } else { " WHERE " });
    *has_where = true;
    builder.push("(\"usage\".status_code IS NULL OR \"usage\".status_code NOT IN (");
    let mut separated = builder.separated(", ");
    for status_code in status_codes {
        separated.push_bind(i32::from(*status_code));
    }
    separated.push_unseparated("))");
}

fn push_postgres_usage_where(builder: &mut QueryBuilder<'_, Postgres>, has_where: &mut bool) {
    builder.push(if *has_where { " AND " } else { " WHERE " });
    *has_where = true;
}

pub(in crate::usage) fn push_postgres_usage_client_family_filter(
    builder: &mut QueryBuilder<'_, Postgres>,
    has_where: &mut bool,
    client_family: Option<&str>,
) {
    let Some(client_family) = client_family
        .map(str::trim)
        .filter(|value| !value.is_empty())
    else {
        return;
    };

    push_postgres_usage_where(builder, has_where);
    builder
        .push("LOWER(COALESCE(NULLIF(BTRIM(\"usage\".request_metadata->'client_session_affinity'->>'client_family'), ''), NULLIF(BTRIM(\"usage\".request_metadata->>'client_family'), ''))) = ")
        .push_bind(client_family.to_ascii_lowercase());
}

pub(in crate::usage) fn push_postgres_usage_websocket_filter(
    builder: &mut QueryBuilder<'_, Postgres>,
    has_where: &mut bool,
    is_websocket: Option<bool>,
) {
    let Some(is_websocket) = is_websocket else {
        return;
    };

    push_postgres_usage_where(builder, has_where);
    builder
        .push("LOWER(COALESCE(\"usage\".request_metadata->>'websocket_mode', 'false')) = ")
        .push_bind(if is_websocket { "true" } else { "false" });
}

pub(in crate::usage) fn push_postgres_usage_exclude_unknown_filter(
    builder: &mut QueryBuilder<'_, Postgres>,
    has_where: &mut bool,
    exclude_unknown_model_or_provider: bool,
) {
    if !exclude_unknown_model_or_provider {
        return;
    }

    push_postgres_usage_where(builder, has_where);
    builder.push(
        "(lower(BTRIM(COALESCE(\"usage\".model, ''))) NOT IN ('unknown', 'unknow') \
AND lower(BTRIM(COALESCE(\"usage\".provider_name, ''))) NOT IN ('unknown', 'unknow'))",
    );
}

pub(in crate::usage) fn push_dashboard_eligibility_filter(
    builder: &mut QueryBuilder<'_, Postgres>,
    has_where: &mut bool,
    dashboard_only: bool,
) {
    if dashboard_only {
        push_postgres_usage_where(builder, has_where);
        builder.push(
            r#"("usage".status NOT IN ('pending', 'streaming')
                AND "usage".provider_name NOT IN ('unknown', 'pending'))"#,
        );
    }
}

pub(in crate::usage) fn push_usage_user_scope(
    builder: &mut QueryBuilder<'_, Postgres>,
    column: &str,
    user_id: Option<&str>,
    user_ids: Option<&[String]>,
) {
    if let Some(user_id) = user_id {
        builder
            .push(" AND ")
            .push(column)
            .push(" = ")
            .push_bind(user_id.to_string());
    }
    if let Some(user_ids) = user_ids {
        if user_ids.is_empty() {
            builder.push(" AND FALSE");
        } else {
            builder.push(" AND ").push(column).push(" IN (");
            let mut separated = builder.separated(", ");
            for user_id in user_ids {
                separated.push_bind(user_id.clone());
            }
            separated.push_unseparated(")");
        }
    }
}
