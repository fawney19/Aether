use super::super::cache_affinity::{
    clear_admin_monitoring_scheduler_affinity_entries,
    delete_admin_monitoring_cache_affinity_raw_keys,
};
use super::super::cache_identity::{
    admin_monitoring_find_user_summary_by_id, resolve_cache_target, CacheTarget,
};
use super::super::cache_route_helpers::{
    admin_monitoring_cache_users_not_found_response,
    admin_monitoring_cache_users_user_identifier_from_path,
};
use super::super::cache_store::list_admin_monitoring_cache_affinity_records_by_affinity_keys;
use crate::api::handlers::admin::request::{AdminAppState, AdminRequestContext};
use crate::GatewayError;
use aether_admin::observability::monitoring::{
    admin_monitoring_bad_request_response,
    build_admin_monitoring_cache_users_delete_api_key_success_response,
    build_admin_monitoring_cache_users_delete_user_success_response,
};
use axum::{body::Body, response::Response};

pub(in super::super) async fn build_admin_monitoring_cache_users_delete_response(
    state: &AdminAppState<'_>,
    request_context: &AdminRequestContext<'_>,
) -> Result<Response<Body>, GatewayError> {
    let Some(user_identifier) =
        admin_monitoring_cache_users_user_identifier_from_path(&request_context.request_path)
    else {
        return Ok(admin_monitoring_bad_request_response(
            "缺少 user_identifier",
        ));
    };

    let (target, keys) = resolve_cache_target(state, &user_identifier).await?;
    let Some(target) = target else {
        return Ok(admin_monitoring_cache_users_not_found_response(
            &user_identifier,
        ));
    };
    let response = match target {
        CacheTarget::ApiKey { user_id, name } => {
            let user = admin_monitoring_find_user_summary_by_id(state, &user_id).await?;
            build_admin_monitoring_cache_users_delete_api_key_success_response(
                user_id,
                user.as_ref().map(|item| item.username.clone()),
                user.and_then(|item| item.email),
                user_identifier,
                name,
            )
        }
        CacheTarget::User(user) => build_admin_monitoring_cache_users_delete_user_success_response(
            user.id,
            user.username,
            user.email,
        ),
    };
    let affinities =
        list_admin_monitoring_cache_affinity_records_by_affinity_keys(state, &keys).await?;
    let raw_keys = affinities
        .iter()
        .map(|item| item.raw_key.clone())
        .collect::<Vec<_>>();
    delete_admin_monitoring_cache_affinity_raw_keys(state, &raw_keys).await?;
    clear_admin_monitoring_scheduler_affinity_entries(state, &affinities);
    Ok(response)
}
