use axum::body::Bytes;
use axum::http::Uri;
use std::collections::BTreeMap;

use super::credentials::{contains_string, extract_requested_model};
use crate::api::control::GatewayControlDecision;
use crate::{AppState, GatewayError};

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum GatewayLocalAuthRejection {
    InvalidApiKey,
    LockedApiKey,
    WalletUnavailable,
    BalanceDenied { remaining: Option<f64> },
    ProviderNotAllowed { provider: String },
    ApiFormatNotAllowed { api_format: String },
    ModelNotAllowed { model: String },
    IpNotAllowed { remote_ip: String },
}

pub(crate) fn trusted_auth_local_rejection(
    decision: Option<&GatewayControlDecision>,
    _headers: &http::HeaderMap,
) -> Option<GatewayLocalAuthRejection> {
    let decision = decision?;
    if decision.route_class.as_deref() != Some("ai_public") {
        return None;
    }

    decision
        .local_auth_rejection
        .clone()
        .or_else(|| decision.auth_context.as_ref()?.local_rejection.clone())
}

pub(crate) fn should_buffer_request_for_local_auth(
    decision: Option<&GatewayControlDecision>,
    headers: &http::HeaderMap,
) -> bool {
    let Some(decision) = decision else {
        return false;
    };
    decision.route_class.as_deref() == Some("ai_public")
        && decision.route_kind.as_deref() != Some("files")
        && crate::api::headers::is_json_request(headers)
}

pub(crate) async fn request_model_local_rejection(
    state: &AppState,
    decision: Option<&GatewayControlDecision>,
    uri: &Uri,
    headers: &http::HeaderMap,
    body: &Bytes,
) -> Result<Option<GatewayLocalAuthRejection>, GatewayError> {
    let Some(decision) = decision else {
        return Ok(None);
    };
    if decision.route_class.as_deref() != Some("ai_public") {
        return Ok(None);
    }
    let Some(auth_context) = decision.auth_context.as_ref() else {
        return Ok(None);
    };
    let requested_model = extract_requested_model(decision, uri, headers, body);
    if let (Some(allowed_models), Some(requested_model)) = (
        auth_context.allowed_models.as_deref(),
        requested_model.as_deref(),
    ) {
        if !contains_string(allowed_models, requested_model)
            && !model_directive_base_model_is_allowed_for_request(
                decision,
                requested_model,
                allowed_models,
            )
            && !request_model_resolves_to_allowed_model(
                state,
                decision,
                requested_model,
                allowed_models,
            )
            .await?
        {
            return Ok(Some(GatewayLocalAuthRejection::ModelNotAllowed {
                model: requested_model.to_string(),
            }));
        }
    }

    Ok(None)
}

fn model_directive_base_model_is_allowed_for_request(
    decision: &GatewayControlDecision,
    requested_model: &str,
    allowed_models: &[String],
) -> bool {
    let Some(client_api_format) = decision
        .auth_endpoint_signature
        .as_deref()
        .map(crate::execution::serving::normalize_api_format_alias)
        .filter(|value| !value.trim().is_empty())
    else {
        return false;
    };
    for api_format in candidate_api_formats_for_model_resolution(&client_api_format) {
        let resolution = decision
            .model_directive_policy
            .resolve_reasoning(&api_format, Some(requested_model));
        if resolution
            .base_model()
            .is_some_and(|base_model| contains_string(allowed_models, base_model))
        {
            return true;
        }
    }
    false
}

async fn request_model_resolves_to_allowed_model(
    state: &AppState,
    decision: &GatewayControlDecision,
    requested_model: &str,
    allowed_models: &[String],
) -> Result<bool, GatewayError> {
    let Some(client_api_format) = decision
        .auth_endpoint_signature
        .as_deref()
        .map(crate::execution::serving::normalize_api_format_alias)
        .filter(|value| !value.trim().is_empty())
    else {
        return Ok(false);
    };

    // Global model names are a reserved routing namespace, so authorization has to
    // resolve a request the same way candidate planning will: a provider whose own
    // model carries the requested name only as an upstream alias must not make the
    // request resolve to that provider's global model.
    let mut reserved_global_model_names: BTreeMap<String, Option<String>> = BTreeMap::new();
    for api_format in candidate_api_formats_for_model_resolution(&client_api_format) {
        let resolution = decision
            .model_directive_policy
            .resolve_reasoning(&api_format, Some(requested_model));
        let routing_model = resolution.base_model().unwrap_or(requested_model);
        let rows = {
            // Model alias authorization runs before candidate planning, so its database read must
            // participate in the same foreground DB admission budget as the rest of auth. Keep
            // the permit scoped to this one read; callers do not hold this gate, and releasing it
            // here avoids carrying a DB permit through pure filtering or subsequent formats.
            let _permit = state.acquire_auth_snapshot_load_gate().await?;
            state
                .list_minimal_candidate_selection_rows_for_api_format(&api_format)
                .await?
        };
        let reserved_global_model_name = match reserved_global_model_names.get(routing_model) {
            Some(cached) => cached.clone(),
            None => {
                let reserved_global_model_name =
                    crate::data::candidate_selection::resolve_reserved_global_model_name(
                        state.data.as_ref(),
                        &rows,
                        routing_model,
                    )
                    .await
                    .map_err(|err| GatewayError::Internal(err.to_string()))?;
                reserved_global_model_names.insert(
                    routing_model.to_string(),
                    reserved_global_model_name.clone(),
                );
                reserved_global_model_name
            }
        };
        let matching_rows = rows
            .into_iter()
            .filter(|row| {
                aether_scheduling_selection::row_supports_requested_model_with_reserved_global_model(
                    row,
                    routing_model,
                    &api_format,
                    false,
                    None,
                    reserved_global_model_name.as_deref(),
                )
            })
            .collect::<Vec<_>>();
        let Some(resolved_global_model) =
            aether_scheduling_selection::resolve_requested_global_model_name_with_reserved_global_model(
                &matching_rows,
                routing_model,
                &api_format,
                false,
                None,
                reserved_global_model_name.as_deref(),
            )
        else {
            continue;
        };
        if contains_string(allowed_models, &resolved_global_model) {
            return Ok(true);
        }
    }

    Ok(false)
}

fn candidate_api_formats_for_model_resolution(client_api_format: &str) -> Vec<String> {
    let mut api_formats = Vec::new();
    push_unique_api_format(&mut api_formats, client_api_format);
    for api_format in
        crate::execution::serving::request_candidate_api_formats(client_api_format, false)
    {
        push_unique_api_format(&mut api_formats, api_format);
    }
    api_formats
}

fn push_unique_api_format(api_formats: &mut Vec<String>, api_format: &str) {
    let api_format = crate::execution::serving::normalize_api_format_alias(api_format);
    if api_format.is_empty() || api_formats.iter().any(|value| value == &api_format) {
        return;
    }
    api_formats.push(api_format);
}

#[cfg(test)]
mod tests;
