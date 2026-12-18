use aether_data_contracts::repository::routing_profiles::{
    RoutingGroupBindingQuery, RoutingGroupBindingSubject, RoutingGroupLookupKey,
    RoutingGroupReadRepository, StoredRoutingGroup,
};
use thiserror::Error;

pub(crate) const ROUTING_GROUP_HEADER: &str = "x-aether-scheduler-group";

#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub(crate) enum GatewayRoutingSelectionError {
    #[error("no enabled routing strategy is configured for this request")]
    NoDefault,
    #[error("routing group was explicitly requested but was not found: {0}")]
    NotFound(String),
    #[error("routing group was explicitly requested but is not enabled: {0}")]
    Disabled(String),
    #[error("routing group was explicitly requested but is not allowed for this principal: {0}")]
    Forbidden(String),
    #[error("routing group repository lookup failed: {0}")]
    Repository(String),
}

#[derive(Debug, Clone, Default)]
pub(crate) struct GatewayRoutingSelectionInput<'a> {
    pub explicit_group: Option<&'a str>,
    /// A public group selected on the user's API key. Explicit request headers
    /// take precedence, while an unavailable saved choice must fail closed.
    pub preferred_group: Option<&'a str>,
    pub user_id: Option<&'a str>,
    pub api_key_id: Option<&'a str>,
    pub user_group_ids: &'a [String],
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct GatewayRoutingGroupSelection {
    pub group: Option<StoredRoutingGroup>,
    pub source: String,
}

pub(crate) async fn select_gateway_routing_group(
    repository: &(impl RoutingGroupReadRepository + ?Sized),
    input: GatewayRoutingSelectionInput<'_>,
) -> Result<GatewayRoutingGroupSelection, GatewayRoutingSelectionError> {
    if let Some(explicit) = input
        .explicit_group
        .map(str::trim)
        .filter(|value| !value.is_empty())
    {
        let group = repository
            .find_routing_group(RoutingGroupLookupKey::Id(explicit))
            .await
            .map_err(repository_selection_error)?;
        let group = match group {
            Some(group) => Some(group),
            None => repository
                .find_routing_group(RoutingGroupLookupKey::Name(explicit))
                .await
                .map_err(repository_selection_error)?,
        };
        let Some(group) = group else {
            return Err(GatewayRoutingSelectionError::NotFound(explicit.to_string()));
        };
        if !group.enabled {
            return Err(GatewayRoutingSelectionError::Disabled(group.id));
        }
        if !explicit_group_allowed(repository, &group, &input).await? {
            return Err(GatewayRoutingSelectionError::Forbidden(group.id));
        }
        return Ok(GatewayRoutingGroupSelection {
            group: Some(group),
            source: "explicit_header".to_string(),
        });
    }

    if let Some(preferred) = input
        .preferred_group
        .map(str::trim)
        .filter(|value| !value.is_empty())
    {
        let group = repository
            .find_routing_group(RoutingGroupLookupKey::Id(preferred))
            .await
            .map_err(repository_selection_error)?
            .ok_or_else(|| GatewayRoutingSelectionError::NotFound(preferred.to_string()))?;
        if !group.enabled {
            return Err(GatewayRoutingSelectionError::Disabled(group.id));
        }
        if !has_authenticated_principal(&input) || !routing_group_is_user_visible(&group) {
            return Err(GatewayRoutingSelectionError::Forbidden(group.id));
        }
        return Ok(GatewayRoutingGroupSelection {
            group: Some(group),
            source: "api_key_selection".to_string(),
        });
    }

    // When there are no bindings at all, no principal-specific lookup can
    // produce a group. The data-state repository answers this with a cached
    // existence query, so the common "routing configured but unused" case
    // does not materialize the binding table per API key/user.
    let has_bindings = repository
        .has_any_routing_group_binding()
        .await
        .map_err(repository_selection_error)?;
    if !has_bindings {
        let system_default = repository
            .find_routing_group(RoutingGroupLookupKey::SystemDefault)
            .await
            .map_err(repository_selection_error)?
            .filter(|group| group.enabled);
        return Ok(GatewayRoutingGroupSelection {
            group: system_default,
            source: "system_default".to_string(),
        });
    }

    for (subject_type, subject_id, source) in default_binding_candidates(&input) {
        let bindings = repository
            .list_routing_group_bindings(&RoutingGroupBindingQuery {
                group_id: None,
                subject_type: Some(subject_type),
                subject_id: Some(subject_id.to_string()),
            })
            .await
            .map_err(repository_selection_error)?;
        for binding in bindings.into_iter().filter(|binding| binding.is_default) {
            let group = repository
                .find_routing_group(RoutingGroupLookupKey::Id(&binding.group_id))
                .await
                .map_err(repository_selection_error)?;
            if let Some(group) = group.filter(|group| group.enabled) {
                return Ok(GatewayRoutingGroupSelection {
                    group: Some(group),
                    source: source.to_string(),
                });
            }
        }
    }

    let system_default = repository
        .find_routing_group(RoutingGroupLookupKey::SystemDefault)
        .await
        .map_err(repository_selection_error)?
        .filter(|group| group.enabled);
    Ok(GatewayRoutingGroupSelection {
        group: system_default,
        source: "system_default".to_string(),
    })
}

async fn explicit_group_allowed(
    repository: &(impl RoutingGroupReadRepository + ?Sized),
    group: &StoredRoutingGroup,
    input: &GatewayRoutingSelectionInput<'_>,
) -> Result<bool, GatewayRoutingSelectionError> {
    // Public selection is opt-in. Turning it off does not revoke existing
    // administrator-granted bindings or the system-default compatibility path.
    if has_authenticated_principal(input) && routing_group_is_user_visible(group) {
        return Ok(true);
    }
    if group.is_system_default {
        return Ok(true);
    }
    for (subject_type, subject_id, _) in default_binding_candidates(input) {
        let bindings = repository
            .list_routing_group_bindings(&RoutingGroupBindingQuery {
                group_id: Some(group.id.clone()),
                subject_type: Some(subject_type),
                subject_id: Some(subject_id.to_string()),
            })
            .await
            .map_err(repository_selection_error)?;
        if bindings.iter().any(|binding| binding.allow_explicit_select) {
            return Ok(true);
        }
    }
    Ok(false)
}

pub(crate) fn routing_group_is_user_visible(group: &StoredRoutingGroup) -> bool {
    group
        .config_json
        .get("user_visible")
        .and_then(serde_json::Value::as_bool)
        == Some(true)
}

fn has_authenticated_principal(input: &GatewayRoutingSelectionInput<'_>) -> bool {
    input
        .user_id
        .into_iter()
        .chain(input.api_key_id)
        .any(|id| !id.trim().is_empty())
}

fn repository_selection_error(error: impl std::fmt::Display) -> GatewayRoutingSelectionError {
    GatewayRoutingSelectionError::Repository(error.to_string())
}

fn default_binding_candidates<'a>(
    input: &'a GatewayRoutingSelectionInput<'a>,
) -> Vec<(RoutingGroupBindingSubject, &'a str, &'static str)> {
    let mut candidates = Vec::new();
    if let Some(api_key_id) = input.api_key_id {
        candidates.push((
            RoutingGroupBindingSubject::ApiKey,
            api_key_id,
            "api_key_default",
        ));
    }
    if let Some(user_id) = input.user_id {
        candidates.push((RoutingGroupBindingSubject::User, user_id, "user_default"));
    }
    for group_id in input.user_group_ids {
        candidates.push((
            RoutingGroupBindingSubject::UserGroup,
            group_id.as_str(),
            "user_group_default",
        ));
    }
    candidates
}

#[cfg(test)]
mod tests;
