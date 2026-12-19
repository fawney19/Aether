use super::super::ADMIN_GEMINI_FILES_DATA_UNAVAILABLE_DETAIL;
use crate::api::handlers::admin::request::{AdminAppState, AdminRequestContext};
use crate::api::handlers::admin::shared::query_param_value;
use axum::http::StatusCode;

pub(super) fn upload_targets(
    state: &AdminAppState<'_>,
    request_context: &AdminRequestContext<'_>,
) -> Result<(usize, Vec<String>), (StatusCode, &'static str)> {
    if !state.has_gemini_file_mapping_data_writer() {
        return Err((
            StatusCode::SERVICE_UNAVAILABLE,
            ADMIN_GEMINI_FILES_DATA_UNAVAILABLE_DETAIL,
        ));
    }
    let mut key_ids = Vec::new();
    let mut seen = std::collections::BTreeSet::new();
    let mut submitted = 0;
    if let Some(raw) = query_param_value(request_context.query_string(), "key_ids") {
        for id in raw.split(',').map(str::trim).filter(|id| !id.is_empty()) {
            submitted += 1;
            if seen.insert(id) {
                key_ids.push(id.to_owned());
            }
        }
    }
    if key_ids.is_empty() {
        return Err((StatusCode::BAD_REQUEST, "key_ids 不能为空"));
    }
    Ok((submitted, key_ids))
}
