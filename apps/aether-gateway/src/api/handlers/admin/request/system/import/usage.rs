//! Build, validate, and persist imported usage snapshots.
use super::super::AdminAppState;
use super::user_fields::{
    imported_export_day_unix_secs, imported_object_field, imported_optional_string,
    imported_optional_u64, usage_aggregate_import_mode, validate_imported_decimal_storage,
    validate_imported_request_count, validate_imported_timestamp, validate_imported_u64_storage,
};
use crate::GatewayError;
use aether_admin::system::AdminImportMergeMode;
use aether_data_runtime::repository::system::{
    AdminSystemStatsUserDailyAggregate, AdminSystemUsageAggregateImportSummary,
    AdminSystemUsageAggregateSnapshot,
};
use axum::http;
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

pub(super) fn build_imported_user_usage_total_aggregates(
    users: &[Value],
    exported_at: Option<&Value>,
) -> Result<Vec<AdminSystemStatsUserDailyAggregate>, String> {
    let date_unix_secs = imported_export_day_unix_secs(exported_at);
    let mut rows = Vec::new();
    for (index, raw_user) in users.iter().enumerate() {
        let user = imported_object_field(raw_user, &format!("users[{index}]"))?;
        let Some(user_id) = imported_optional_string(user.get("id"))? else {
            continue;
        };
        let request_count = imported_optional_u64(user.get("request_count"), "request_count")?;
        let total_tokens = imported_optional_u64(user.get("total_tokens"), "total_tokens")?;
        if request_count.is_none() && total_tokens.is_none() {
            continue;
        }
        let total_requests = request_count.unwrap_or(0);
        let input_tokens = total_tokens.unwrap_or(0);
        if total_requests == 0 && input_tokens == 0 {
            continue;
        }
        rows.push(AdminSystemStatsUserDailyAggregate {
            user_id,
            username: imported_optional_string(user.get("username"))?,
            date_unix_secs,
            total_requests,
            success_requests: total_requests,
            error_requests: 0,
            input_tokens,
            output_tokens: 0,
            cache_creation_tokens: 0,
            cache_read_tokens: 0,
            total_cost: 0.0,
        });
    }
    Ok(rows)
}

pub(super) fn build_imported_usage_aggregate_snapshot(
    value: Option<&Value>,
    supplemental_user_daily: &[AdminSystemStatsUserDailyAggregate],
) -> Result<AdminSystemUsageAggregateSnapshot, String> {
    let mut snapshot = match value {
        Some(value) if !value.is_null() => {
            serde_json::from_value::<AdminSystemUsageAggregateSnapshot>(value.clone())
                .map_err(|err| format!("usage_aggregates 格式无效: {err}"))?
        }
        _ => AdminSystemUsageAggregateSnapshot::default(),
    };
    let mut existing_user_totals = BTreeMap::<String, (u64, u64)>::new();
    for row in &snapshot.stats_user_daily {
        let total_tokens = row
            .input_tokens
            .saturating_add(row.output_tokens)
            .saturating_add(row.cache_creation_tokens)
            .saturating_add(row.cache_read_tokens);
        let entry = existing_user_totals
            .entry(row.user_id.clone())
            .or_insert((0, 0));
        entry.0 = entry.0.saturating_add(row.total_requests);
        entry.1 = entry.1.saturating_add(total_tokens);
    }
    for row in supplemental_user_daily {
        let existing = existing_user_totals
            .get(&row.user_id)
            .copied()
            .unwrap_or_default();
        let request_delta = row.total_requests.saturating_sub(existing.0);
        let token_delta = row.input_tokens.saturating_sub(existing.1);
        if request_delta == 0 && token_delta == 0 {
            continue;
        }
        if let Some(existing_row) = snapshot
            .stats_user_daily
            .iter_mut()
            .rev()
            .find(|existing_row| existing_row.user_id == row.user_id)
        {
            existing_row.total_requests = existing_row.total_requests.saturating_add(request_delta);
            existing_row.success_requests =
                existing_row.success_requests.saturating_add(request_delta);
            existing_row.input_tokens = existing_row.input_tokens.saturating_add(token_delta);
        } else {
            let mut row = row.clone();
            row.total_requests = request_delta;
            row.success_requests = request_delta;
            row.input_tokens = token_delta;
            snapshot.stats_user_daily.push(row);
        }
    }
    Ok(snapshot)
}

pub(super) fn validate_imported_usage_aggregate_storage(
    snapshot: &AdminSystemUsageAggregateSnapshot,
) -> Result<(), String> {
    macro_rules! validate_fields {
        ($row:expr, $prefix:expr, [$($field:ident),+ $(,)?]) => {
            $(validate_imported_u64_storage(
                $row.$field,
                &format!("{}.{}", $prefix, stringify!($field)),
            )?;)+
        };
    }

    for (index, row) in snapshot.stats_daily.iter().enumerate() {
        let prefix = format!("usage_aggregates.stats_daily[{index}]");
        validate_imported_timestamp(row.date_unix_secs, &format!("{prefix}.date_unix_secs"))?;
        validate_imported_request_count(row.total_requests, &format!("{prefix}.total_requests"))?;
        validate_imported_request_count(
            row.success_requests,
            &format!("{prefix}.success_requests"),
        )?;
        validate_imported_request_count(row.error_requests, &format!("{prefix}.error_requests"))?;
        validate_fields!(
            row,
            prefix,
            [
                input_tokens,
                output_tokens,
                cache_creation_tokens,
                cache_read_tokens,
            ]
        );
        if let Some(value) = row.aggregated_at_unix_secs {
            validate_imported_timestamp(value, &format!("{prefix}.aggregated_at_unix_secs"))?;
        }
        validate_imported_decimal_storage(row.total_cost, &format!("{prefix}.total_cost"))?;
        validate_imported_decimal_storage(
            row.actual_total_cost,
            &format!("{prefix}.actual_total_cost"),
        )?;
    }
    for (index, row) in snapshot.stats_user_daily.iter().enumerate() {
        let prefix = format!("usage_aggregates.stats_user_daily[{index}]");
        validate_imported_timestamp(row.date_unix_secs, &format!("{prefix}.date_unix_secs"))?;
        validate_imported_request_count(row.total_requests, &format!("{prefix}.total_requests"))?;
        validate_imported_request_count(
            row.success_requests,
            &format!("{prefix}.success_requests"),
        )?;
        validate_imported_request_count(row.error_requests, &format!("{prefix}.error_requests"))?;
        validate_fields!(
            row,
            prefix,
            [
                input_tokens,
                output_tokens,
                cache_creation_tokens,
                cache_read_tokens,
            ]
        );
        validate_imported_decimal_storage(row.total_cost, &format!("{prefix}.total_cost"))?;
    }
    for (index, row) in snapshot.stats_daily_api_key.iter().enumerate() {
        let prefix = format!("usage_aggregates.stats_daily_api_key[{index}]");
        validate_imported_timestamp(row.date_unix_secs, &format!("{prefix}.date_unix_secs"))?;
        validate_imported_request_count(row.total_requests, &format!("{prefix}.total_requests"))?;
        validate_imported_request_count(
            row.success_requests,
            &format!("{prefix}.success_requests"),
        )?;
        validate_imported_request_count(row.error_requests, &format!("{prefix}.error_requests"))?;
        validate_fields!(
            row,
            prefix,
            [
                input_tokens,
                output_tokens,
                cache_creation_tokens,
                cache_read_tokens,
            ]
        );
        validate_imported_decimal_storage(row.total_cost, &format!("{prefix}.total_cost"))?;
    }
    Ok(())
}

pub(super) fn validate_imported_usage_aggregate_dimensions(
    snapshot: &AdminSystemUsageAggregateSnapshot,
    user_id_map: &BTreeMap<String, String>,
    api_key_id_map: &BTreeMap<String, String>,
) -> Result<(), String> {
    let mut seen_daily = BTreeSet::new();
    for row in &snapshot.stats_daily {
        if !seen_daily.insert(row.date_unix_secs) {
            return Err(format!(
                "stats_daily aggregate already exists for date_unix_secs={}",
                row.date_unix_secs
            ));
        }
    }
    let mut seen_user_daily = BTreeSet::new();
    for row in &snapshot.stats_user_daily {
        let Some(target_user_id) = user_id_map.get(&row.user_id) else {
            continue;
        };
        if !seen_user_daily.insert((target_user_id.clone(), row.date_unix_secs)) {
            return Err(format!(
                "stats_user_daily aggregate already exists for date_unix_secs={}",
                row.date_unix_secs
            ));
        }
    }
    let mut seen_api_key_daily = BTreeSet::new();
    for row in &snapshot.stats_daily_api_key {
        let Some(target_api_key_id) = api_key_id_map.get(&row.api_key_id) else {
            continue;
        };
        if !seen_api_key_daily.insert((target_api_key_id.clone(), row.date_unix_secs)) {
            return Err(format!(
                "stats_daily_api_key aggregate already exists for date_unix_secs={}",
                row.date_unix_secs
            ));
        }
    }
    Ok(())
}

impl<'a> AdminAppState<'a> {
    pub(super) async fn import_admin_system_user_usage_aggregates(
        &self,
        value: Option<&Value>,
        supplemental_user_daily: &[AdminSystemStatsUserDailyAggregate],
        user_id_map: &BTreeMap<String, String>,
        api_key_id_map: &BTreeMap<String, String>,
        merge_mode: AdminImportMergeMode,
    ) -> Result<Option<AdminSystemUsageAggregateImportSummary>, GatewayError> {
        let snapshot = build_imported_usage_aggregate_snapshot(value, supplemental_user_daily)
            .map_err(|message| GatewayError::Client {
                status: http::StatusCode::BAD_REQUEST,
                message,
            })?;
        if snapshot.stats_daily.is_empty()
            && snapshot.stats_user_daily.is_empty()
            && snapshot.stats_daily_api_key.is_empty()
        {
            return Ok(None);
        }
        self.import_admin_system_usage_aggregates(
            &snapshot,
            user_id_map,
            api_key_id_map,
            usage_aggregate_import_mode(merge_mode),
        )
        .await
        .map(Some)
    }
}
