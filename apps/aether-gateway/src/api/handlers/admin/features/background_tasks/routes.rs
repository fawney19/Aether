use crate::api::handlers::admin::request::{AdminAppState, AdminRequestContext};
use crate::api::handlers::admin::shared::{
    attach_admin_audit_response, mark_sensitive_admin_response_no_store, query_param_value,
    unix_secs_to_rfc3339,
};
use crate::api::handlers::shared::console::Pagination;
use crate::background::task_runtime::{
    self, set_cancel_signal, TASK_KEY_PROVIDER_DELETE, TASK_KEY_PROVIDER_OAUTH_BATCH_IMPORT,
};
use crate::GatewayError;
use aether_data_contracts::repository::background_tasks::{
    BackgroundTaskKind, BackgroundTaskListItem, BackgroundTaskListQuery, BackgroundTaskStatus,
    BackgroundTaskSummary,
};
use axum::{
    body::{Body, Bytes},
    http,
    response::{IntoResponse, Response},
    Json,
};
use serde_json::json;

const DEFAULT_PAGE_SIZE: usize = 20;
const MAX_PAGE_SIZE: usize = 100;
const DEFAULT_EVENTS_PAGE_SIZE: usize = 50;

fn task_bad_request(detail: &'static str) -> Response<Body> {
    (
        http::StatusCode::BAD_REQUEST,
        Json(json!({ "detail": detail })),
    )
        .into_response()
}

fn task_pagination(
    query: Option<&str>,
    default_size: usize,
) -> Result<(usize, usize, usize), &'static str> {
    let parse = |key, default| {
        query_param_value(query, key)
            .map(|value| value.parse::<usize>())
            .transpose()
            .map(|value| value.unwrap_or(default).max(1))
            .map_err(|_| "Invalid task pagination")
    };
    let page = parse("page", 1)?;
    let page_size = parse("page_size", default_size)?.min(MAX_PAGE_SIZE);
    let offset = (page - 1)
        .checked_mul(page_size)
        .filter(|offset| i64::try_from(*offset).is_ok())
        .ok_or("Task page is out of range")?;
    Ok((page, page_size, offset))
}

fn task_list_filter(query: Option<&str>) -> Result<(usize, BackgroundTaskListQuery), &'static str> {
    let (page, limit, offset) = task_pagination(query, DEFAULT_PAGE_SIZE)?;
    let kind = query_param_value(query, "kind")
        .map(|value| BackgroundTaskKind::from_database(&value))
        .transpose()
        .map_err(|_| "Invalid task kind")?;
    let status = query_param_value(query, "status")
        .map(|value| BackgroundTaskStatus::from_database(&value))
        .transpose()
        .map_err(|_| "Invalid task status")?;
    Ok((
        page,
        BackgroundTaskListQuery {
            task_key_substring: query_param_value(query, "task_key"),
            kind,
            status,
            trigger: query_param_value(query, "trigger"),
            offset,
            limit,
        },
    ))
}

fn task_stats_payload(stats: BackgroundTaskSummary) -> serde_json::Value {
    json!({
        "total": stats.total,
        "running_count": stats.running_count,
        "by_status": stats.by_status,
        "by_kind": stats.by_kind,
        "registered_tasks": task_runtime::task_definitions().len(),
    })
}

fn build_background_task_list_item(run: &BackgroundTaskListItem) -> serde_json::Value {
    json!({
        "id": run.id,
        "task_key": run.task_key,
        "kind": run.kind.as_database(),
        "trigger": run.trigger,
        "status": run.status.as_database(),
        "attempt": run.attempt,
        "max_attempts": run.max_attempts,
        "owner_instance": null,
        "progress_percent": run.progress_percent,
        "progress_message": null,
        "has_payload": run.has_payload,
        "has_result": run.has_result,
        "has_error": run.has_error,
        "cancel_requested": run.cancel_requested,
        "created_by": run.created_by,
        "created_at": unix_secs_to_rfc3339(run.created_at_unix_secs),
        "started_at": run.started_at_unix_secs.and_then(unix_secs_to_rfc3339),
        "finished_at": run.finished_at_unix_secs.and_then(unix_secs_to_rfc3339),
        "updated_at": unix_secs_to_rfc3339(run.updated_at_unix_secs),
    })
}

pub(super) async fn maybe_build_local_admin_background_tasks_response(
    state: &AdminAppState<'_>,
    request_context: &AdminRequestContext<'_>,
    request_body: Option<&Bytes>,
) -> Result<Option<Response<Body>>, GatewayError> {
    if request_context.route_family() != Some("tasks_manage") {
        return Ok(None);
    }

    match request_context.route_kind() {
        Some("list_tasks") if request_context.method() == http::Method::GET => {
            let query = request_context.query_string();
            let (page, filter) = match task_list_filter(query) {
                Ok(params) => params,
                Err(error) => return Ok(Some(task_bad_request(error))),
            };
            let include_stats =
                query_param_value(query, "include_stats").as_deref() == Some("true");
            let (response, stats) =
                tokio::join!(state.list_background_task_summaries(&filter), async {
                    if include_stats {
                        Some(state.summarize_background_task_runs().await)
                    } else {
                        None
                    }
                },);
            let response = response?;
            let mut body = json!({
                "items": response.items.iter().map(build_background_task_list_item).collect::<Vec<_>>(),
                "total": response.total,
                "page": page,
                "page_size": filter.limit,
                "pagination": Pagination::offset(response.total as u64, filter.limit, filter.offset),
                "pages": response.total.div_ceil(filter.limit),
            });
            if query_param_value(query, "include_definitions").as_deref() != Some("false") {
                let definitions = task_runtime::task_definitions()
                    .iter()
                    .map(|definition| {
                        json!({
                            "task_key": definition.key,
                            "kind": definition.kind.as_str(),
                            "trigger": definition.trigger,
                            "max_attempts": definition.retry_policy.max_attempts,
                            "singleton": definition.singleton,
                            "persist_history": definition.persist_history,
                        })
                    })
                    .collect::<Vec<_>>();
                body["definitions"] = definitions.into();
            }
            if let Some(Ok(stats)) = stats {
                body["stats"] = task_stats_payload(stats);
            }
            return Ok(Some(Json(body).into_response()));
        }
        Some("stats") if request_context.method() == http::Method::GET => {
            let stats = state.summarize_background_task_runs().await?;
            return Ok(Some(Json(task_stats_payload(stats)).into_response()));
        }
        Some("detail") if request_context.method() == http::Method::GET => {
            let Some(run_id) = task_path_segment(request_context.path(), "") else {
                return Ok(Some(
                    (
                        http::StatusCode::NOT_FOUND,
                        Json(json!({"detail":"Task not found"})),
                    )
                        .into_response(),
                ));
            };
            let run_id = run_id.as_ref();
            let Some(run) = state.find_background_task_run(run_id).await? else {
                return Ok(Some(
                    (
                        http::StatusCode::NOT_FOUND,
                        Json(json!({"detail":"Task not found"})),
                    )
                        .into_response(),
                ));
            };
            return Ok(Some(mark_sensitive_admin_response_no_store(
                attach_admin_audit_response(
                    Json(json!({
                    "id": run.id,
                    "task_key": run.task_key,
                    "kind": run.kind.as_database(),
                    "trigger": run.trigger,
                    "status": run.status.as_database(),
                    "attempt": run.attempt,
                    "max_attempts": run.max_attempts,
                    "owner_instance": run.owner_instance,
                    "progress_percent": run.progress_percent,
                    "progress_message": run.progress_message,
                    "payload": run.payload_json,
                    "result": run.result_json,
                    "error_message": run.error_message,
                    "cancel_requested": run.cancel_requested,
                    "created_by": run.created_by,
                    "created_at": unix_secs_to_rfc3339(run.created_at_unix_secs),
                    "started_at": run.started_at_unix_secs.and_then(unix_secs_to_rfc3339),
                    "finished_at": run.finished_at_unix_secs.and_then(unix_secs_to_rfc3339),
                    "updated_at": unix_secs_to_rfc3339(run.updated_at_unix_secs),
                    }))
                    .into_response(),
                    "admin_task_detail_viewed",
                    "view_task_detail",
                    "background_task",
                    run_id,
                ),
            )));
        }
        Some("events") if request_context.method() == http::Method::GET => {
            let Some(run_id) = task_path_segment(request_context.path(), "/events") else {
                return Ok(Some(
                    (
                        http::StatusCode::NOT_FOUND,
                        Json(json!({"detail":"Task not found"})),
                    )
                        .into_response(),
                ));
            };
            let run_id = run_id.as_ref();
            let query = request_context.query_string();
            let (page, page_size, offset) = match task_pagination(query, DEFAULT_EVENTS_PAGE_SIZE) {
                Ok(params) => params,
                Err(error) => return Ok(Some(task_bad_request(error))),
            };
            let include_payload = match query_param_value(query, "include_payload").as_deref() {
                None | Some("true") => true,
                Some("false") => false,
                _ => return Ok(Some(task_bad_request("Invalid include_payload"))),
            };
            let mut events = state
                .list_background_task_events(run_id, offset, page_size + 1, include_payload)
                .await?;
            let has_more = events.len() > page_size;
            events.truncate(page_size);
            let items = events
                .into_iter()
                .map(|event| {
                    let mut item = json!({
                        "id": event.id,
                        "run_id": event.run_id,
                        "event_type": event.event_type,
                        "message": event.message,
                        "created_at": unix_secs_to_rfc3339(event.created_at_unix_secs),
                    });
                    if include_payload {
                        item["payload"] = event.payload_json.unwrap_or_default();
                    }
                    item
                })
                .collect();
            let mut body = json!({
                "page": page,
                "page_size": page_size,
                "pagination": Pagination::window(page_size, offset, has_more),
            });
            body["items"] = serde_json::Value::Array(items);
            return Ok(Some(mark_sensitive_admin_response_no_store(
                Json(body).into_response(),
            )));
        }
        Some("cancel") if request_context.method() == http::Method::POST => {
            let Some(run_id) = task_path_segment(request_context.path(), "/cancel") else {
                return Ok(Some(
                    (
                        http::StatusCode::NOT_FOUND,
                        Json(json!({"detail":"Task not found"})),
                    )
                        .into_response(),
                ));
            };
            let run_id = run_id.as_ref();
            let now = task_runtime::now_unix_secs();
            if state
                .request_cancel_background_task_run(run_id, now)
                .await?
            {
                let _ = set_cancel_signal(state.app(), run_id).await;
                task_runtime::append_event_with_logging(
                    state.app(),
                    run_id,
                    "cancel_requested",
                    "cancel requested by admin",
                    None,
                )
                .await;
            } else {
                // A repeated request needs no second signal or event. A
                // completion racing the click must not mutate the finished run.
                let Some(run) = state.find_background_task_run(run_id).await? else {
                    return Ok(Some(
                        (
                            http::StatusCode::NOT_FOUND,
                            Json(json!({ "detail": "Task not found" })),
                        )
                            .into_response(),
                    ));
                };
                if !run.cancel_requested {
                    return Ok(Some(
                        (
                            http::StatusCode::CONFLICT,
                            Json(json!({ "detail": "Task is no longer cancellable" })),
                        )
                            .into_response(),
                    ));
                }
            }
            return Ok(Some(attach_admin_audit_response(
                Json(json!({
                    "id": run_id,
                    "status": "cancel_requested",
                    "message": "Task cancellation requested",
                }))
                .into_response(),
                "admin_task_cancel_requested",
                "cancel_task",
                "background_task",
                run_id,
            )));
        }
        Some("trigger") if request_context.method() == http::Method::POST => {
            let Some(task_key) = task_path_segment(request_context.path(), "/trigger") else {
                return Ok(Some(
                    (
                        http::StatusCode::NOT_FOUND,
                        Json(json!({"detail":"Task not found"})),
                    )
                        .into_response(),
                ));
            };
            let task_key = task_key.as_ref();
            let payload = match parse_json_payload(request_body) {
                Ok(payload) => payload,
                Err(_) => return Ok(Some(task_bad_request("Invalid JSON body"))),
            };
            if task_key == TASK_KEY_PROVIDER_DELETE {
                let Some(provider_id) = payload
                    .get("provider_id")
                    .and_then(serde_json::Value::as_str)
                    .map(str::trim)
                    .filter(|value| !value.is_empty())
                else {
                    return Ok(Some(task_bad_request("provider_id is required")));
                };
                let Some(run_id) =
                    task_runtime::submit_provider_delete_task(state, provider_id, Some("admin"))
                        .await?
                else {
                    return Ok(Some(
                        (
                            http::StatusCode::NOT_FOUND,
                            Json(json!({"detail":"Provider 不存在"})),
                        )
                            .into_response(),
                    ));
                };
                return Ok(Some(attach_admin_audit_response(
                    Json(json!({
                        "task_key": task_key,
                        "run_id": run_id,
                        "status": "queued",
                    }))
                    .into_response(),
                    "admin_task_triggered",
                    "trigger_task",
                    "background_task",
                    task_key,
                )));
            }
            if task_key == TASK_KEY_PROVIDER_OAUTH_BATCH_IMPORT {
                return Ok(Some(
                    (
                        http::StatusCode::BAD_REQUEST,
                        Json(json!({
                            "detail": "请使用 provider oauth batch import 专用接口触发该任务",
                        })),
                    )
                        .into_response(),
                ));
            }
            return Ok(Some(
                (
                    http::StatusCode::BAD_REQUEST,
                    Json(json!({
                        "detail": format!("Unsupported task_key: {task_key}"),
                    })),
                )
                    .into_response(),
            ));
        }
        _ => {}
    }

    Ok(None)
}

fn task_path_segment<'a>(request_path: &'a str, suffix: &str) -> Option<std::borrow::Cow<'a, str>> {
    let segment = request_path
        .strip_prefix("/api/admin/tasks/")?
        .strip_suffix(suffix)?;
    let id = percent_encoding::percent_decode_str(segment)
        .decode_utf8()
        .ok()?;
    if matches!(id.as_ref(), "" | "." | "..")
        || (suffix.is_empty() && id == "stats")
        || id.contains(['/', '\\'])
        || id.chars().any(char::is_control)
    {
        return None;
    }
    Some(id)
}

fn parse_json_payload(
    request_body: Option<&Bytes>,
) -> Result<serde_json::Value, serde_json::Error> {
    let Some(body) = request_body else {
        return Ok(json!({}));
    };
    if body.is_empty() {
        return Ok(json!({}));
    }
    serde_json::from_slice(body)
}

#[cfg(test)]
mod tests;
