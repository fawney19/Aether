use super::super::resolve_usage_user_group_scope;
use super::super::stats::resolve_usage_time_bounds;
use super::analytics::admin_usage_api_key_names;
use super::analytics::admin_usage_provider_key_names;
use crate::api::handlers::admin::request::{AdminAppState, AdminRequestContext};
use crate::api::handlers::admin::shared::query_param_value;
use crate::api::handlers::shared::console::Pagination;
use crate::api::handlers::shared::usage_attempts::{
    attempt_flags_for_item, attempt_status_filter, resolve_attempt_flags_by_usage_id,
    UsageAttemptFlags,
};
use crate::GatewayError;
use aether_admin::observability::usage::{
    admin_usage_bad_request_response, admin_usage_data_unavailable_response, admin_usage_is_failed,
    admin_usage_matches_search, admin_usage_matches_username, admin_usage_parse_ids,
    admin_usage_parse_limit, admin_usage_parse_offset, admin_usage_provider_key_name,
    admin_usage_record_json, build_admin_usage_active_requests_response,
    build_admin_usage_records_response, build_admin_usage_summary_stats_response_from_summary,
    ADMIN_USAGE_DATA_UNAVAILABLE_DETAIL,
};
use aether_data_contracts::repository::{
    candidates::{
        sanitize_request_candidate_extra_data, RequestCandidateStatus, StoredRequestCandidate,
    },
    usage::{
        StoredRequestUsageAudit, UsageAuditKeywordSearchQuery, UsageAuditListQuery,
        UsageAuditSummaryQuery,
    },
};
use aether_data_runtime::repository::users::StoredUserSummary;
use axum::{
    body::Body,
    http,
    response::{IntoResponse, Response},
    Json,
};
use serde_json::json;
use std::collections::{BTreeMap, BTreeSet};

const ADMIN_USAGE_ACTIVE_LIMIT: usize = 50;

pub(super) fn resolve_record_time_bounds(
    query: Option<&str>,
) -> Result<Option<(u64, u64)>, String> {
    resolve_usage_time_bounds(query)
}

async fn load_admin_usage_by_ids(
    state: &AdminAppState<'_>,
    requested_ids: &BTreeSet<String>,
) -> Result<Vec<StoredRequestUsageAudit>, GatewayError> {
    let usage_ids = requested_ids.iter().cloned().collect::<Vec<_>>();
    state.list_request_usage_by_ids(&usage_ids).await
}

fn sort_usage_newest_first(items: &mut [StoredRequestUsageAudit]) {
    items.sort_by(|left, right| {
        right
            .created_at_unix_ms
            .cmp(&left.created_at_unix_ms)
            .then_with(|| left.id.cmp(&right.id))
    });
}

fn apply_admin_usage_status_filter(query: &mut UsageAuditListQuery, status: Option<&str>) {
    let Some(status) = status
        .map(str::trim)
        .filter(|candidate| !candidate.is_empty())
        .map(str::to_ascii_lowercase)
    else {
        return;
    };

    match status.as_str() {
        "stream" => {
            query.is_stream = Some(true);
            query.is_websocket = Some(false);
        }
        "standard" => {
            query.is_stream = Some(false);
            query.is_websocket = Some(false);
        }
        "websocket" | "ws" => query.is_websocket = Some(true),
        "error" | "failed" => query.error_only = true,
        "success" => query.statuses = Some(vec!["completed".to_string()]),
        "active" => {
            query.statuses = Some(vec!["pending".to_string(), "streaming".to_string()]);
        }
        "pending" | "streaming" | "completed" | "cancelled" => {
            query.statuses = Some(vec![status]);
        }
        "has_fallback" | "has_retry" | "has_skipped_candidate" => {}
        _ => {}
    }
}

#[derive(Default)]
struct AdminUsageActiveCandidateState {
    image_progress_by_request_id: BTreeMap<String, serde_json::Value>,
    state_overrides_by_request_id: BTreeMap<String, serde_json::Value>,
}

async fn resolve_admin_usage_active_candidate_state(
    state: &AdminAppState<'_>,
    items: &[StoredRequestUsageAudit],
) -> Result<AdminUsageActiveCandidateState, GatewayError> {
    if !state.has_request_candidate_data_reader() || items.is_empty() {
        return Ok(AdminUsageActiveCandidateState::default());
    }

    let request_ids = items
        .iter()
        .map(|item| item.request_id.clone())
        .collect::<BTreeSet<_>>();
    let active_usage_by_request_id = items
        .iter()
        .filter(|item| matches!(item.status.as_str(), "pending" | "streaming"))
        .map(|item| (item.request_id.clone(), item))
        .collect::<BTreeMap<_, _>>();
    let mut candidate_state = AdminUsageActiveCandidateState::default();
    for request_id in request_ids {
        let candidates = state
            .app()
            .read_request_candidates_by_request_id(&request_id)
            .await?;
        if let Some(progress) = latest_admin_usage_image_progress(&candidates) {
            candidate_state
                .image_progress_by_request_id
                .insert(request_id.clone(), progress);
        }
        if active_usage_by_request_id.contains_key(&request_id) {
            if let Some(override_payload) =
                admin_usage_terminal_candidate_state_override(&candidates)
            {
                candidate_state
                    .state_overrides_by_request_id
                    .insert(request_id, override_payload);
            }
        }
    }
    Ok(candidate_state)
}

fn latest_admin_usage_image_progress(
    candidates: &[StoredRequestCandidate],
) -> Option<serde_json::Value> {
    candidates
        .iter()
        .filter_map(|candidate| {
            let progress = sanitize_request_candidate_extra_data(candidate.extra_data.clone())?
                .get("image_progress")?
                .clone();
            Some((
                candidate
                    .started_at_unix_ms
                    .unwrap_or(candidate.created_at_unix_ms),
                candidate.candidate_index,
                candidate.retry_index,
                progress,
            ))
        })
        .max_by_key(|(started_at, candidate_index, retry_index, _)| {
            (*started_at, *candidate_index, *retry_index)
        })
        .map(|(_, _, _, progress)| progress)
}

fn admin_usage_current_candidate(
    candidates: &[StoredRequestCandidate],
) -> Option<&StoredRequestCandidate> {
    candidates
        .iter()
        .filter(|candidate| {
            !matches!(
                candidate.status,
                RequestCandidateStatus::Available
                    | RequestCandidateStatus::Unused
                    | RequestCandidateStatus::Skipped
            )
        })
        .max_by_key(|candidate| {
            (
                candidate.candidate_index,
                candidate.retry_index,
                candidate
                    .started_at_unix_ms
                    .or(candidate.finished_at_unix_ms)
                    .unwrap_or(candidate.created_at_unix_ms),
            )
        })
}

fn admin_usage_unix_millis_to_rfc3339(unix_ms: u64) -> Option<String> {
    let secs = i64::try_from(unix_ms / 1_000).ok()?;
    let nanos = u32::try_from(unix_ms % 1_000)
        .ok()?
        .saturating_mul(1_000_000);
    chrono::DateTime::<chrono::Utc>::from_timestamp(secs, nanos)
        .map(|timestamp| timestamp.to_rfc3339())
}

pub(super) fn admin_usage_terminal_candidate_state_override(
    candidates: &[StoredRequestCandidate],
) -> Option<serde_json::Value> {
    let candidate = admin_usage_current_candidate(candidates)?;
    if admin_usage_candidate_failure_is_retryable_transition(candidate) {
        return None;
    }

    let status = match candidate.status {
        RequestCandidateStatus::Success => "completed",
        RequestCandidateStatus::Failed => "failed",
        RequestCandidateStatus::Cancelled => "cancelled",
        _ => return None,
    };
    let latency_ms = candidate.latency_ms.or_else(|| {
        Some(
            candidate
                .finished_at_unix_ms?
                .saturating_sub(candidate.started_at_unix_ms?),
        )
    });
    let mut payload = json!({ "status": status });
    if let Some(latency_ms) = latency_ms {
        payload["response_time_ms"] = json!(latency_ms);
        if let Some(response_time_updated_at) = candidate
            .finished_at_unix_ms
            .or_else(|| {
                candidate
                    .started_at_unix_ms
                    .map(|started_at| started_at.saturating_add(latency_ms))
            })
            .and_then(admin_usage_unix_millis_to_rfc3339)
        {
            payload["response_time_updated_at"] = json!(response_time_updated_at);
        }
    }
    if let Some(status_code) = candidate.status_code {
        payload["status_code"] = json!(status_code);
    }
    Some(payload)
}

fn admin_usage_candidate_failure_is_retryable_transition(
    candidate: &StoredRequestCandidate,
) -> bool {
    if candidate.status != RequestCandidateStatus::Failed {
        return false;
    }
    let Some(error_flow) = candidate
        .extra_data
        .as_ref()
        .and_then(|value| value.get("error_flow"))
    else {
        return false;
    };
    let retryable = error_flow
        .get("retryable")
        .and_then(serde_json::Value::as_bool)
        .unwrap_or(false);
    let retry_next_candidate = error_flow
        .get("decision")
        .and_then(serde_json::Value::as_str)
        .is_some_and(|value| value == "retry_next_candidate");
    retryable && retry_next_candidate
}

pub(super) fn apply_admin_usage_state_override(
    item: &mut StoredRequestUsageAudit,
    override_payload: &serde_json::Value,
) {
    if !matches!(item.status.as_str(), "pending" | "streaming") {
        return;
    }

    let Some(object) = override_payload.as_object() else {
        return;
    };

    if let Some(status) = object
        .get("status")
        .and_then(serde_json::Value::as_str)
        .map(str::trim)
        .filter(|value| matches!(*value, "completed" | "failed" | "cancelled"))
    {
        item.status = status.to_string();
    }
    if let Some(status_code) = object
        .get("status_code")
        .and_then(serde_json::Value::as_u64)
        .and_then(|value| u16::try_from(value).ok())
    {
        item.status_code = Some(status_code);
    }
    if let Some(response_time_ms) = object
        .get("response_time_ms")
        .and_then(serde_json::Value::as_u64)
    {
        item.response_time_ms = Some(response_time_ms);
    }
    if let Some(error_message) = object
        .get("error_message")
        .and_then(serde_json::Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
    {
        item.error_message = Some(error_message.to_string());
    }
}

fn admin_usage_matches_attempt_status(
    item: &StoredRequestUsageAudit,
    status: &str,
    flags_by_usage_id: &BTreeMap<String, UsageAttemptFlags>,
    request_candidate_reader_available: bool,
) -> bool {
    let flags = attempt_flags_for_item(item, flags_by_usage_id, request_candidate_reader_available);
    flags.matches(status)
}

fn admin_usage_bool_query_param(query: Option<&str>, name: &str) -> bool {
    query_param_value(query, name)
        .as_deref()
        .map(str::trim)
        .map(|value| {
            value == "1"
                || value.eq_ignore_ascii_case("true")
                || value.eq_ignore_ascii_case("yes")
                || value.eq_ignore_ascii_case("on")
        })
        .unwrap_or(false)
}

fn admin_usage_include_total_query_param(query: Option<&str>) -> bool {
    query_param_value(query, "include_total")
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(|value| {
            !(value == "0"
                || value.eq_ignore_ascii_case("false")
                || value.eq_ignore_ascii_case("no")
                || value.eq_ignore_ascii_case("off"))
        })
        .unwrap_or(true)
}

fn admin_usage_fast_page_total(offset: usize, limit: usize, record_count: usize) -> usize {
    offset
        .saturating_add(record_count)
        .saturating_add(usize::from(limit > 0 && record_count == limit))
}

#[allow(clippy::too_many_arguments)]
fn build_admin_usage_records_response_with_attempt_flags(
    items: &[StoredRequestUsageAudit],
    users_by_id: &BTreeMap<String, StoredUserSummary>,
    api_key_names: &BTreeMap<String, String>,
    auth_user_reader_available: bool,
    auth_api_key_reader_available: bool,
    provider_key_names: &BTreeMap<String, String>,
    attempt_flags_by_usage_id: &BTreeMap<String, UsageAttemptFlags>,
    request_candidate_reader_available: bool,
    total: usize,
    limit: usize,
    offset: usize,
    total_is_estimated: bool,
) -> Response<Body> {
    let records: Vec<_> = items
        .iter()
        .map(|item| {
            let provider_key_name = admin_usage_provider_key_name(item, provider_key_names);
            let mut record = admin_usage_record_json(
                item,
                users_by_id,
                api_key_names,
                auth_user_reader_available,
                auth_api_key_reader_available,
                provider_key_name.as_deref(),
            );
            let flags = attempt_flags_for_item(
                item,
                attempt_flags_by_usage_id,
                request_candidate_reader_available,
            );
            record["has_fallback"] = json!(flags.has_fallback);
            record["has_retry"] = json!(flags.has_retry);
            // 被跳过的候选：前端据此提示"这次没用某个提供商，是因为它在调度阶段就被排除了"。
            record["has_skipped_candidate"] = json!(flags.has_skipped_candidate);
            record["skipped_candidate_reasons"] = json!(flags.skipped_candidate_reasons);
            record
        })
        .collect();

    Json(json!({
        "records": records,
        "total": total,
        "limit": limit,
        "offset": offset,
        "total_is_estimated": total_is_estimated,
        "pagination": Pagination::offset(total as u64, limit, offset).estimated(total_is_estimated),
    }))
    .into_response()
}

fn build_admin_usage_records_query(
    created_from_unix_secs: u64,
    created_until_unix_secs: u64,
    query: Option<&str>,
    limit: Option<usize>,
    offset: Option<usize>,
) -> Result<UsageAuditListQuery, String> {
    let boolean = |key| match query_param_value(query, key).as_deref() {
        None => Ok(None),
        Some("true" | "1") => Ok(Some(true)),
        Some("false" | "0") => Ok(Some(false)),
        Some(_) => Err(format!("invalid {key}: expected true or false")),
    };
    let slow_threshold_ms = query_param_value(query, "slow_threshold_ms")
        .map(|value| {
            value
                .parse::<u64>()
                .ok()
                .filter(|value| (1..=86_400_000).contains(value))
                .ok_or_else(|| "slow_threshold_ms must be between 1 and 86400000".to_string())
        })
        .transpose()?;
    let mut list_query = UsageAuditListQuery {
        created_from_unix_secs: Some(created_from_unix_secs),
        created_until_unix_secs: Some(created_until_unix_secs),
        user_id: query_param_value(query, "user_id"),
        provider_name: query_param_value(query, "provider"),
        provider_id: query_param_value(query, "provider_id"),
        api_key_id: query_param_value(query, "api_key_id"),
        request_id: query_param_value(query, "request_id"),
        attribution_kind: query_param_value(query, "attribution_kind"),
        actor_user_id: query_param_value(query, "actor_user_id"),
        slow_threshold_ms,
        endpoint_kind: query_param_value(query, "endpoint_kind"),
        request_type: query_param_value(query, "request_type"),
        has_format_conversion: boolean("has_format_conversion")?,
        is_stream: boolean("is_stream")?,
        model: query_param_value(query, "model"),
        api_format: query_param_value(query, "api_format"),
        limit,
        offset,
        newest_first: true,
        ..Default::default()
    };
    if list_query
        .attribution_kind
        .as_deref()
        .is_some_and(|kind| !matches!(kind, "employee" | "standalone" | "unknown"))
    {
        return Err("invalid attribution_kind".into());
    }
    if list_query.attribution_kind.as_deref() == Some("employee")
        && list_query.actor_user_id.is_none()
    {
        list_query.actor_user_id = list_query.user_id.take();
    }
    apply_admin_usage_status_filter(
        &mut list_query,
        query_param_value(query, "status").as_deref(),
    );
    Ok(list_query)
}

fn parse_admin_usage_search_keywords(search: &str) -> Vec<String> {
    search
        .split_whitespace()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(|value| value.to_ascii_lowercase())
        .collect()
}

#[derive(Default)]
struct AdminUsageSearchContext {
    matched_user_ids_by_keyword: Vec<Vec<String>>,
    matched_api_key_ids_by_keyword: Vec<Vec<String>>,
    matched_user_ids_for_username: Vec<String>,
}

async fn resolve_admin_usage_search_context(
    state: &AdminAppState<'_>,
    keywords: &[String],
    username_filter: Option<&str>,
) -> Result<AdminUsageSearchContext, GatewayError> {
    let auth_user_reader_available = state.has_auth_user_data_reader();
    let auth_api_key_reader_available = state.has_auth_api_key_data_reader();
    let username_filter = username_filter
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(|value| value.to_ascii_lowercase());
    let mut matched_user_ids_cache = BTreeMap::<String, Vec<String>>::new();
    let mut matched_api_key_ids_cache = BTreeMap::<String, Vec<String>>::new();

    if auth_user_reader_available {
        for keyword in keywords {
            matched_user_ids_cache.entry(keyword.clone()).or_insert(
                state
                    .search_auth_user_summaries_by_username(keyword)
                    .await?
                    .into_iter()
                    .map(|user| user.id)
                    .collect(),
            );
        }
        if let Some(username_keyword) = username_filter.as_ref() {
            matched_user_ids_cache
                .entry(username_keyword.clone())
                .or_insert(
                    state
                        .search_auth_user_summaries_by_username(username_keyword)
                        .await?
                        .into_iter()
                        .map(|user| user.id)
                        .collect(),
                );
        }
    }

    if auth_api_key_reader_available {
        for keyword in keywords {
            matched_api_key_ids_cache.entry(keyword.clone()).or_insert(
                state
                    .list_auth_api_key_export_records_by_name_search(keyword)
                    .await?
                    .into_iter()
                    .map(|record| record.api_key_id)
                    .collect(),
            );
        }
    }

    Ok(AdminUsageSearchContext {
        matched_user_ids_by_keyword: keywords
            .iter()
            .map(|keyword| {
                matched_user_ids_cache
                    .get(keyword)
                    .cloned()
                    .unwrap_or_default()
            })
            .collect(),
        matched_api_key_ids_by_keyword: keywords
            .iter()
            .map(|keyword| {
                matched_api_key_ids_cache
                    .get(keyword)
                    .cloned()
                    .unwrap_or_default()
            })
            .collect(),
        matched_user_ids_for_username: username_filter
            .as_ref()
            .and_then(|keyword| matched_user_ids_cache.get(keyword))
            .cloned()
            .unwrap_or_default(),
    })
}

fn build_admin_usage_keyword_search_query(
    base_query: &UsageAuditListQuery,
    keywords: Vec<String>,
    username_keyword: Option<String>,
    search_context: AdminUsageSearchContext,
    auth_user_reader_available: bool,
    auth_api_key_reader_available: bool,
    limit: Option<usize>,
    offset: Option<usize>,
) -> UsageAuditKeywordSearchQuery {
    UsageAuditKeywordSearchQuery {
        dashboard_only: false,
        created_from_unix_secs: base_query.created_from_unix_secs,
        created_until_unix_secs: base_query.created_until_unix_secs,
        user_id: base_query.user_id.clone(),
        provider_name: base_query.provider_name.clone(),
        provider_id: base_query.provider_id.clone(),
        api_key_id: base_query.api_key_id.clone(),
        request_id: base_query.request_id.clone(),
        attribution_kind: base_query.attribution_kind.clone(),
        actor_user_id: base_query.actor_user_id.clone(),
        slow_threshold_ms: base_query.slow_threshold_ms,
        endpoint_kind: base_query.endpoint_kind.clone(),
        request_type: base_query.request_type.clone(),
        has_format_conversion: base_query.has_format_conversion,
        model: base_query.model.clone(),
        api_format: base_query.api_format.clone(),
        client_family: base_query.client_family.clone(),
        exclude_unknown_model_or_provider: base_query.exclude_unknown_model_or_provider,
        statuses: base_query.statuses.clone(),
        exclude_status_codes: base_query.exclude_status_codes.clone(),
        is_stream: base_query.is_stream,
        is_websocket: base_query.is_websocket,
        error_only: base_query.error_only,
        keywords,
        matched_user_ids_by_keyword: search_context.matched_user_ids_by_keyword,
        auth_user_reader_available,
        matched_api_key_ids_by_keyword: search_context.matched_api_key_ids_by_keyword,
        auth_api_key_reader_available,
        username_keyword,
        matched_user_ids_for_username: search_context.matched_user_ids_for_username,
        limit,
        offset,
        newest_first: true,
    }
}

pub(super) async fn maybe_build_local_admin_usage_summary_response(
    state: &AdminAppState<'_>,
    request_context: &AdminRequestContext<'_>,
) -> Result<Option<Response<Body>>, GatewayError> {
    let route_kind = request_context
        .control_decision
        .as_ref()
        .and_then(|decision| decision.route_kind.as_deref());

    match route_kind {
        Some("stats")
            if request_context.request_method == http::Method::GET
                && matches!(
                    request_context.request_path.as_str(),
                    "/api/admin/usage/stats" | "/api/admin/usage/stats/"
                ) =>
        {
            if !state.has_usage_data_reader() {
                return Ok(Some(admin_usage_data_unavailable_response(
                    ADMIN_USAGE_DATA_UNAVAILABLE_DETAIL,
                )));
            }

            let query = request_context.request_query_string.as_deref();
            let time_bounds = match resolve_record_time_bounds(query) {
                Ok(value) => value,
                Err(detail) => return Ok(Some(admin_usage_bad_request_response(detail))),
            };
            let Some((created_from_unix_secs, created_until_unix_secs)) = time_bounds else {
                return Ok(Some(build_admin_usage_summary_stats_response_from_summary(
                    &Default::default(),
                )));
            };
            let user_ids = match resolve_usage_user_group_scope(state, query, false, false).await? {
                Ok(value) => value,
                Err(detail) => return Ok(Some(admin_usage_bad_request_response(detail))),
            };
            let summary = state
                .summarize_usage_audits(&UsageAuditSummaryQuery {
                    provider_names: super::super::resolve_usage_group_provider_names(state, query)
                        .await?,
                    created_from_unix_secs,
                    created_until_unix_secs,
                    user_id: query_param_value(query, "user_id"),
                    user_ids,
                    provider_name: query_param_value(query, "provider"),
                    model: query_param_value(query, "model"),
                })
                .await?;
            return Ok(Some(build_admin_usage_summary_stats_response_from_summary(
                &summary,
            )));
        }
        Some("active")
            if request_context.request_method == http::Method::GET
                && matches!(
                    request_context.request_path.as_str(),
                    "/api/admin/usage/active" | "/api/admin/usage/active/"
                ) =>
        {
            if !state.has_usage_data_reader() {
                return Ok(Some(admin_usage_data_unavailable_response(
                    ADMIN_USAGE_DATA_UNAVAILABLE_DETAIL,
                )));
            }

            let query = request_context.request_query_string.as_deref();
            let requested_ids = admin_usage_parse_ids(query);
            let items = if let Some(requested_ids) = requested_ids.as_ref() {
                let mut items = load_admin_usage_by_ids(state, requested_ids).await?;
                sort_usage_newest_first(&mut items);
                items
            } else {
                let time_bounds = match resolve_record_time_bounds(query) {
                    Ok(value) => value,
                    Err(detail) => return Ok(Some(admin_usage_bad_request_response(detail))),
                };
                let Some((created_from_unix_secs, created_until_unix_secs)) = time_bounds else {
                    return Ok(Some(build_admin_usage_active_requests_response(
                        &[],
                        &BTreeMap::new(),
                        state.has_auth_api_key_data_reader(),
                        &BTreeMap::new(),
                        &BTreeMap::new(),
                        &BTreeMap::new(),
                    )));
                };
                state
                    .list_usage_audits(&UsageAuditListQuery {
                        created_from_unix_secs: Some(created_from_unix_secs),
                        created_until_unix_secs: Some(created_until_unix_secs),
                        statuses: Some(vec!["pending".to_string(), "streaming".to_string()]),
                        limit: Some(ADMIN_USAGE_ACTIVE_LIMIT),
                        newest_first: true,
                        ..Default::default()
                    })
                    .await?
            };
            let items = if requested_ids.is_some() {
                items
            } else {
                items
                    .into_iter()
                    .filter(|item| !admin_usage_is_failed(item))
                    .collect::<Vec<_>>()
            };
            let api_key_names = admin_usage_api_key_names(state, &items).await?;
            let provider_key_names = admin_usage_provider_key_names(state, &items).await?;
            let active_candidate_state =
                resolve_admin_usage_active_candidate_state(state, &items).await?;

            return Ok(Some(build_admin_usage_active_requests_response(
                &items,
                &api_key_names,
                state.has_auth_api_key_data_reader(),
                &provider_key_names,
                &active_candidate_state.image_progress_by_request_id,
                &active_candidate_state.state_overrides_by_request_id,
            )));
        }
        Some("records")
            if request_context.request_method == http::Method::GET
                && matches!(
                    request_context.request_path.as_str(),
                    "/api/admin/usage/records" | "/api/admin/usage/records/"
                ) =>
        {
            if !state.has_usage_data_reader() {
                return Ok(Some(admin_usage_data_unavailable_response(
                    ADMIN_USAGE_DATA_UNAVAILABLE_DETAIL,
                )));
            }

            let query = request_context.request_query_string.as_deref();
            let time_bounds = match resolve_record_time_bounds(query) {
                Ok(value) => value,
                Err(detail) => return Ok(Some(admin_usage_bad_request_response(detail))),
            };
            let attempt_status_filter =
                attempt_status_filter(query_param_value(query, "status").as_deref());
            let search = query_param_value(query, "search");
            let username_filter = query_param_value(query, "username");
            let client_family_filter = query_param_value(query, "client_family");
            let hide_unknown_records = admin_usage_bool_query_param(query, "hide_unknown")
                || admin_usage_bool_query_param(query, "hide_unknown_records");
            let include_total = admin_usage_include_total_query_param(query);
            let total_only = admin_usage_bool_query_param(query, "total_only");
            let limit = match admin_usage_parse_limit(query) {
                Ok(value) => value,
                Err(detail) => return Ok(Some(admin_usage_bad_request_response(detail))),
            };
            let offset = match admin_usage_parse_offset(query) {
                Ok(value) => value,
                Err(detail) => return Ok(Some(admin_usage_bad_request_response(detail))),
            };
            let Some((created_from_unix_secs, created_until_unix_secs)) = time_bounds else {
                return Ok(Some(build_admin_usage_records_response(
                    &[],
                    &BTreeMap::new(),
                    &BTreeMap::new(),
                    state.has_auth_user_data_reader(),
                    state.has_auth_api_key_data_reader(),
                    &BTreeMap::new(),
                    0,
                    limit,
                    offset,
                )));
            };
            let active_search = search.as_deref().filter(|value| !value.trim().is_empty());
            let active_username_filter = username_filter
                .as_deref()
                .filter(|value| !value.trim().is_empty());
            let active_client_family_filter = client_family_filter
                .as_deref()
                .filter(|value| !value.trim().is_empty());
            let mut base_query = match build_admin_usage_records_query(
                created_from_unix_secs,
                created_until_unix_secs,
                query,
                None,
                None,
            ) {
                Ok(value) => value,
                Err(detail) => return Ok(Some(admin_usage_bad_request_response(detail))),
            };
            base_query.client_family = active_client_family_filter.map(str::to_owned);
            base_query.exclude_unknown_model_or_provider = hide_unknown_records;
            let (usage, total, total_is_estimated) = if attempt_status_filter.is_some() {
                let mut usage = state.list_usage_audits(&base_query).await?;
                let user_ids: Vec<String> = usage
                    .iter()
                    .filter_map(|item| item.user_id.clone())
                    .collect::<BTreeSet<_>>()
                    .into_iter()
                    .collect();
                let users_by_id: BTreeMap<
                    String,
                    aether_data_runtime::repository::users::StoredUserSummary,
                > = state.resolve_auth_user_summaries_by_ids(&user_ids).await?;
                let api_key_names = admin_usage_api_key_names(state, &usage).await?;
                let attempt_flags_by_usage_id =
                    resolve_attempt_flags_by_usage_id(state.app(), &usage).await?;
                let request_candidate_reader_available = state.has_request_candidate_data_reader();

                usage.retain(|item| {
                    admin_usage_matches_search(
                        item,
                        active_search,
                        &users_by_id,
                        &api_key_names,
                        state.has_auth_user_data_reader(),
                        state.has_auth_api_key_data_reader(),
                    ) && admin_usage_matches_username(
                        item,
                        active_username_filter,
                        &users_by_id,
                        state.has_auth_user_data_reader(),
                    ) && attempt_status_filter.is_none_or(|attempt_status| {
                        admin_usage_matches_attempt_status(
                            item,
                            attempt_status,
                            &attempt_flags_by_usage_id,
                            request_candidate_reader_available,
                        )
                    })
                });
                sort_usage_newest_first(&mut usage);
                let total = usage.len();
                let records = if total_only {
                    Vec::new()
                } else {
                    usage
                        .into_iter()
                        .skip(offset)
                        .take(limit)
                        .collect::<Vec<_>>()
                };
                (records, total, false)
            } else if active_search.is_some() || active_username_filter.is_some() {
                let keywords = active_search
                    .map(parse_admin_usage_search_keywords)
                    .unwrap_or_default();
                let auth_user_reader_available = state.has_auth_user_data_reader();
                let auth_api_key_reader_available = state.has_auth_api_key_data_reader();
                let search_context =
                    resolve_admin_usage_search_context(state, &keywords, active_username_filter)
                        .await?;
                let keyword_query = build_admin_usage_keyword_search_query(
                    &base_query,
                    keywords,
                    active_username_filter.map(str::to_owned),
                    search_context,
                    auth_user_reader_available,
                    auth_api_key_reader_available,
                    None,
                    None,
                );
                if total_only {
                    let total = usize::try_from(
                        state
                            .count_usage_audits_by_keyword_search(&keyword_query)
                            .await?,
                    )
                    .unwrap_or(usize::MAX);
                    (Vec::new(), total, false)
                } else {
                    let paged_query = UsageAuditKeywordSearchQuery {
                        limit: Some(limit),
                        offset: Some(offset),
                        ..keyword_query.clone()
                    };
                    let records = state
                        .list_usage_audits_by_keyword_search(&paged_query)
                        .await?;
                    let total = if include_total {
                        usize::try_from(
                            state
                                .count_usage_audits_by_keyword_search(&keyword_query)
                                .await?,
                        )
                        .unwrap_or(usize::MAX)
                    } else {
                        admin_usage_fast_page_total(offset, limit, records.len())
                    };
                    (records, total, !include_total)
                }
            } else {
                if total_only {
                    let total = usize::try_from(state.count_usage_audits(&base_query).await?)
                        .unwrap_or(usize::MAX);
                    (Vec::new(), total, false)
                } else {
                    let mut paged_query = base_query.clone();
                    paged_query.limit = Some(limit);
                    paged_query.offset = Some(offset);
                    let records = state.list_usage_audits(&paged_query).await?;
                    let total = if include_total {
                        usize::try_from(state.count_usage_audits(&base_query).await?)
                            .unwrap_or(usize::MAX)
                    } else {
                        admin_usage_fast_page_total(offset, limit, records.len())
                    };
                    (records, total, !include_total)
                }
            };

            let active_candidate_state =
                resolve_admin_usage_active_candidate_state(state, &usage).await?;
            let usage = usage
                .into_iter()
                .map(|mut item| {
                    if let Some(override_payload) = active_candidate_state
                        .state_overrides_by_request_id
                        .get(&item.request_id)
                    {
                        apply_admin_usage_state_override(&mut item, override_payload);
                    }
                    item
                })
                .collect::<Vec<_>>();

            let user_ids: Vec<String> = usage
                .iter()
                .filter_map(|item| item.user_id.clone())
                .collect::<BTreeSet<_>>()
                .into_iter()
                .collect();
            let users_by_id: BTreeMap<
                String,
                aether_data_runtime::repository::users::StoredUserSummary,
            > = state.resolve_auth_user_summaries_by_ids(&user_ids).await?;
            let api_key_names = admin_usage_api_key_names(state, &usage).await?;
            let provider_key_names = admin_usage_provider_key_names(state, &usage).await?;
            let attempt_flags_by_usage_id =
                resolve_attempt_flags_by_usage_id(state.app(), &usage).await?;

            return Ok(Some(build_admin_usage_records_response_with_attempt_flags(
                &usage,
                &users_by_id,
                &api_key_names,
                state.has_auth_user_data_reader(),
                state.has_auth_api_key_data_reader(),
                &provider_key_names,
                &attempt_flags_by_usage_id,
                state.has_request_candidate_data_reader(),
                total,
                limit,
                offset,
                total_is_estimated,
            )));
        }
        _ => {}
    }

    Ok(None)
}

#[cfg(test)]
mod tests;
