use super::{
    build_auth_error_response, build_auth_json_response, parse_bounded_u32, query_param_value,
    resolve_authenticated_local_user, unix_secs_to_rfc3339, AppState, GatewayPublicRequestContext,
};
use crate::api::handlers::shared::console::Pagination;
use aether_data_contracts::repository::video_tasks::{
    PersonalVideoTaskSummary, VideoTaskQueryFilter, VideoTaskStatus,
};
use axum::{body::Body, http, response::Response};
use serde_json::{json, Value};

struct TaskPage {
    filter: VideoTaskQueryFilter,
    page: usize,
    page_size: usize,
}

impl TaskPage {
    fn parse(user_id: String, query: Option<&str>) -> Result<Self, String> {
        let page = query_param_value(query, "page")
            .map(|v| parse_bounded_u32("page", &v, 1, 100_000))
            .transpose()?
            .unwrap_or(1) as usize;
        let page_size = query_param_value(query, "page_size")
            .map(|v| parse_bounded_u32("page_size", &v, 1, 100))
            .transpose()?
            .unwrap_or(20) as usize;
        let status = query_param_value(query, "status")
            .map(|v| VideoTaskStatus::from_database(&v).map_err(|_| "无效的任务状态"))
            .transpose()?;
        let model_substring = query_param_value(query, "model");
        if model_substring
            .as_ref()
            .is_some_and(|v| v.chars().count() > 128)
        {
            return Err("模型名称不能超过 128 个字符".to_owned());
        }
        Ok(Self {
            filter: VideoTaskQueryFilter {
                user_id: Some(user_id),
                status,
                model_substring,
                ..Default::default()
            },
            page,
            page_size,
        })
    }
}

// Never serialize a StoredVideoTask directly. Even a summary may carry provider
// IDs, upstream URLs and diagnostic information for the admin console.
fn task_summary(task: &PersonalVideoTaskSummary) -> Value {
    json!({
        "id": task.id,
        "model": task.model,
        "status": task.status.as_str(),
        "progress_percent": task.progress_percent.min(100),
        "duration_seconds": task.duration_seconds,
        "resolution": task.resolution,
        "aspect_ratio": task.aspect_ratio,
        "created_at": unix_secs_to_rfc3339(task.created_at_unix_secs),
        "updated_at": unix_secs_to_rfc3339(task.updated_at_unix_secs),
        "completed_at": task.completed_at_unix_secs.and_then(unix_secs_to_rfc3339),
    })
}

pub(super) async fn handle_users_me_tasks(
    state: &AppState,
    request_context: &GatewayPublicRequestContext,
    headers: &http::HeaderMap,
) -> Response<Body> {
    let auth = match resolve_authenticated_local_user(state, request_context, headers).await {
        Ok(auth) => auth,
        Err(response) => return response,
    };
    let request = match TaskPage::parse(
        auth.user.id,
        request_context.request_query_string.as_deref(),
    ) {
        Ok(page) => page,
        Err(message) => {
            return build_auth_error_response(http::StatusCode::BAD_REQUEST, message, false)
        }
    };
    let offset = (request.page - 1) * request.page_size;
    let rows = match state
        .list_personal_video_task_page(&request.filter, offset, request.page_size + 1)
        .await
    {
        Ok(rows) => rows,
        Err(err) => {
            tracing::warn!(error = ?err, "user task query failed");
            return build_auth_error_response(
                http::StatusCode::INTERNAL_SERVER_ERROR,
                "读取任务失败",
                false,
            );
        }
    };
    let items = rows
        .iter()
        .take(request.page_size)
        .map(task_summary)
        .collect::<Vec<_>>();
    build_auth_json_response(
        http::StatusCode::OK,
        json!({
            "items": items,
            "page": request.page,
            "page_size": request.page_size,
            "has_more": rows.len() > request.page_size,
            "pagination": Pagination::window(request.page_size, offset, rows.len() > request.page_size),
        }),
        None,
    )
}

pub(super) async fn handle_users_me_task_detail(
    state: &AppState,
    request_context: &GatewayPublicRequestContext,
    headers: &http::HeaderMap,
) -> Response<Body> {
    use crate::background::async_task::{
        stream_video_task_result, video_task_video_source_from_task,
    };
    let auth = match resolve_authenticated_local_user(state, request_context, headers).await {
        Ok(auth) => auth,
        Err(response) => return response,
    };
    let not_found =
        || build_auth_error_response(http::StatusCode::NOT_FOUND, "任务或视频不存在", false);
    let Some(path) = request_context
        .request_path
        .trim_end_matches('/')
        .strip_prefix("/api/users/me/tasks/")
    else {
        return not_found();
    };
    let video_id = path.strip_suffix("/video");
    let id = video_id.unwrap_or(path);
    if id.is_empty() || id.contains('/') {
        return not_found();
    }
    let task = match state
        .find_video_task_by_id_for_user(id, &auth.user.id)
        .await
    {
        Ok(Some(task)) => task,
        Ok(None) => return not_found(),
        Err(_) => {
            return build_auth_error_response(
                http::StatusCode::INTERNAL_SERVER_ERROR,
                "读取任务失败",
                false,
            )
        }
    };
    let has_video = task.status == VideoTaskStatus::Completed
        && task
            .video_url
            .as_deref()
            .is_some_and(|url| !url.trim().is_empty());
    if video_id.is_none() {
        let mut payload = task_summary(&PersonalVideoTaskSummary::from(&task));
        payload["request_id"] = json!(task.request_id);
        payload["prompt"] = json!(task.prompt);
        payload["has_video"] = json!(has_video);
        return build_auth_json_response(http::StatusCode::OK, payload, None);
    }
    if !has_video {
        return not_found();
    }
    // Resolve media from the owner-scoped record already loaded above.
    // Reuse the gateway's existing provider-specific delivery policy.
    let unavailable =
        || build_auth_error_response(http::StatusCode::BAD_GATEWAY, "视频暂时不可用", false);
    let source = match video_task_video_source_from_task(state, &task).await {
        Ok(Some(source)) => source,
        Ok(None) => return not_found(),
        Err(_) => return unavailable(),
    };
    stream_video_task_result(&task.id, source)
        .await
        .unwrap_or_else(|_| unavailable())
}
