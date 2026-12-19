use super::cache_types::AdminMonitoringCacheAffinityRecord;
use crate::api::handlers::admin::request::AdminAppState;
use crate::GatewayError;
use aether_data_runtime::repository::users::StoredUserSummary;
use std::collections::BTreeSet;

// Cache identifiers also accept user UUIDs. Keep the login lookup restricted
// to a username or email and use the lightweight summary for a direct ID.
pub(super) async fn find_cache_user(
    state: &AdminAppState<'_>,
    identifier: &str,
) -> Result<Option<StoredUserSummary>, GatewayError> {
    if let Ok(id) = uuid::Uuid::parse_str(identifier) {
        if let Some(user) = admin_monitoring_find_user_summary_by_id(state, &id.to_string()).await?
        {
            return Ok(Some(user));
        }
    }
    state
        .find_user_auth_by_identifier(identifier)
        .await?
        .map(|user| user.to_summary())
        .transpose()
        .map_err(|err| GatewayError::Internal(err.to_string()))
}

pub(super) async fn user_affinity_keys(
    state: &AdminAppState<'_>,
    user: &StoredUserSummary,
) -> Result<BTreeSet<String>, GatewayError> {
    Ok(state
        .list_auth_api_key_export_records_by_user_ids(std::slice::from_ref(&user.id))
        .await?
        .into_iter()
        .map(|key| key.api_key_id)
        .collect())
}

pub(super) enum CacheTarget {
    ApiKey {
        user_id: String,
        name: Option<String>,
    },
    User(StoredUserSummary),
}

// Resolve the same identity before reading or removing entries. Only scan
// affinities once, after the full set of matching key IDs is known.
pub(super) async fn resolve_cache_target(
    state: &AdminAppState<'_>,
    identifier: &str,
) -> Result<(Option<CacheTarget>, BTreeSet<String>), GatewayError> {
    let key_ids = [identifier.to_owned()];
    let mut keys = admin_monitoring_list_export_api_key_records_by_ids(state, &key_ids).await?;
    if let Some(key) = keys.remove(identifier) {
        let target = CacheTarget::ApiKey {
            user_id: key.user_id,
            name: key.name,
        };
        return Ok((Some(target), key_ids.into()));
    }
    if let Some(user) = find_cache_user(state, identifier).await? {
        let ids = user_affinity_keys(state, &user).await?;
        return Ok((Some(CacheTarget::User(user)), ids));
    }
    // Old records may outlive their key. They can still be inspected by ID.
    Ok((None, key_ids.into()))
}

pub(super) async fn admin_monitoring_list_export_api_key_records_by_ids(
    state: &AdminAppState<'_>,
    api_key_ids: &[String],
) -> Result<
    std::collections::BTreeMap<
        String,
        aether_data_runtime::repository::auth::StoredAuthApiKeyExportRecord,
    >,
    GatewayError,
> {
    if api_key_ids.is_empty() {
        return Ok(std::collections::BTreeMap::new());
    }

    Ok(state
        .list_auth_api_key_export_records_by_ids(api_key_ids)
        .await?
        .into_iter()
        .map(|record| (record.api_key_id.clone(), record))
        .collect())
}

async fn admin_monitoring_list_user_summaries_by_ids(
    state: &AdminAppState<'_>,
    user_ids: &[String],
) -> Result<
    std::collections::BTreeMap<String, aether_data_runtime::repository::users::StoredUserSummary>,
    GatewayError,
> {
    if user_ids.is_empty() {
        return Ok(std::collections::BTreeMap::new());
    }

    Ok(state
        .list_users_by_ids(user_ids)
        .await?
        .into_iter()
        .map(|user| (user.id.clone(), user))
        .collect())
}

pub(super) async fn admin_monitoring_load_affinity_identity_maps(
    state: &AdminAppState<'_>,
    affinities: &[AdminMonitoringCacheAffinityRecord],
) -> Result<
    (
        std::collections::BTreeMap<
            String,
            aether_data_runtime::repository::auth::StoredAuthApiKeyExportRecord,
        >,
        std::collections::BTreeMap<
            String,
            aether_data_runtime::repository::users::StoredUserSummary,
        >,
    ),
    GatewayError,
> {
    let api_key_ids = affinities
        .iter()
        .map(|item| item.affinity_key.clone())
        .collect::<std::collections::BTreeSet<_>>()
        .into_iter()
        .collect::<Vec<_>>();
    let api_key_by_id =
        admin_monitoring_list_export_api_key_records_by_ids(state, &api_key_ids).await?;
    let user_ids = api_key_by_id
        .values()
        .map(|record| record.user_id.clone())
        .collect::<std::collections::BTreeSet<_>>()
        .into_iter()
        .collect::<Vec<_>>();
    let user_by_id = admin_monitoring_list_user_summaries_by_ids(state, &user_ids).await?;
    Ok((api_key_by_id, user_by_id))
}

pub(super) async fn admin_monitoring_find_user_summary_by_id(
    state: &AdminAppState<'_>,
    user_id: &str,
) -> Result<Option<aether_data_runtime::repository::users::StoredUserSummary>, GatewayError> {
    if user_id.trim().is_empty() {
        return Ok(None);
    }

    let user_ids = [user_id.to_string()];
    Ok(state.list_users_by_ids(&user_ids).await?.into_iter().next())
}
