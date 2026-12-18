use aether_contracts::ExecutionPlan;
use tracing::warn;

use crate::execution::orchestration::{
    local_failover_error_message, oauth_status_may_be_invalid as status_may_be_oauth_invalid,
    oauth_status_proves_access_token_invalid as status_proves_access_token_invalid,
};
use crate::state::{AgentIdentityAuthConfigFence, CodexRuntimeOAuthObservation};
use crate::{provider_transport::LocalOAuthRefreshError, AppState};

pub(crate) async fn refresh_oauth_plan_auth_for_retry(
    state: &AppState,
    plan: &mut ExecutionPlan,
    status_code: u16,
    response_text: Option<&str>,
    trace_id: &str,
    report_context: Option<&serde_json::Value>,
    request_started_at_unix_ms: Option<u64>,
    request_order_id: Option<&str>,
) -> bool {
    if !status_may_be_oauth_invalid(status_code, response_text) {
        return false;
    }
    let request_authorization = execution_plan_authorization(plan);
    let request_uses_agent_identity = request_authorization
        .is_some_and(aether_provider_transport::is_codex_agent_identity_authorization);
    let access_token_invalid_proven = !request_uses_agent_identity
        && status_proves_access_token_invalid(status_code, response_text);

    let transport = match state
        .read_provider_transport_snapshot(&plan.provider_id, &plan.endpoint_id, &plan.key_id)
        .await
    {
        Ok(Some(transport)) => transport,
        Ok(None) => return false,
        Err(err) => {
            warn!(
                event_name = "local_oauth_retry_transport_read_failed",
                log_type = "ops",
                trace_id = %trace_id,
                provider_id = %plan.provider_id,
                endpoint_id = %plan.endpoint_id,
                key_id = %plan.key_id,
                error = ?err,
                "gateway failed to read transport before oauth retry refresh"
            );
            return false;
        }
    };

    let current_uses_agent_identity =
        aether_provider_transport::is_codex_agent_identity_transport(&transport);
    if request_uses_agent_identity {
        if !current_uses_agent_identity
            || !aether_provider_transport::is_codex_agent_identity_invalid_task_response(
                status_code,
                response_text,
            )
            || !request_authorization.is_some_and(|authorization| {
                aether_provider_transport::codex_agent_identity_authorization_matches_transport(
                    &transport,
                    authorization,
                )
            })
        {
            return false;
        }
        if !matches!(
            state
                .capture_agent_identity_auth_config_fence(&transport)
                .await,
            Ok(AgentIdentityAuthConfigFence::Current(_))
        ) {
            return false;
        }
    } else if current_uses_agent_identity {
        // A bearer-token response cannot authorize refreshing an Agent Identity
        // installed under the same key id while the request was in flight.
        return false;
    } else if aether_provider_transport::supports_local_generic_oauth_request_auth_resolution(
        &transport,
    ) {
        if let Some(current_authorization) = generic_oauth_transport_authorization(&transport) {
            if !request_authorization.is_some_and(|authorization| {
                authorizations_use_same_access_token(authorization, &current_authorization)
            }) {
                replace_execution_plan_authorization(plan, current_authorization);
                return true;
            }
        }
    }

    if transport.key.decrypted_auth_config.is_none()
        && !transport.key.auth_type.trim().eq_ignore_ascii_case("oauth")
    {
        return false;
    }

    match state.force_local_oauth_refresh_entry(&transport).await {
        Ok(Some(entry)) => {
            let header_name = entry.auth_header_name.trim().to_ascii_lowercase();
            let header_value = entry.auth_header_value.trim();
            if header_name.is_empty() || header_value.is_empty() {
                return false;
            }
            plan.headers.insert(header_name, header_value.to_string());
            true
        }
        Ok(None) => false,
        Err(LocalOAuthRefreshError::HttpStatus {
            status_code: refresh_status_code,
            body_excerpt,
            ..
        }) if matches!(refresh_status_code, 400 | 401 | 403) => {
            let observed_credential_generation =
                report_context_string(report_context, "codex_credential_generation");
            let runtime_invalid_message = local_failover_error_message(response_text);
            let runtime_invalid_reason =
                aether_admin::provider::quota::codex_runtime_invalid_reason(
                    status_code,
                    runtime_invalid_message.as_deref(),
                );
            let persist_result = match (request_started_at_unix_ms, request_order_id) {
                (Some(request_started_at_unix_ms), Some(request_order_id))
                    if transport
                        .provider
                        .provider_type
                        .trim()
                        .eq_ignore_ascii_case("codex") =>
                {
                    state
                        .persist_local_oauth_refresh_failure_state_observed(
                            &transport,
                            refresh_status_code,
                            body_excerpt.as_str(),
                            access_token_invalid_proven,
                            CodexRuntimeOAuthObservation {
                                request_started_at_unix_ms,
                                request_order_id,
                                observed_credential_generation,
                                runtime_invalid_reason: runtime_invalid_reason.as_deref(),
                            },
                        )
                        .await
                }
                _ => {
                    state
                        .persist_local_oauth_refresh_failure_state(
                            &transport,
                            refresh_status_code,
                            body_excerpt.as_str(),
                            access_token_invalid_proven,
                        )
                        .await
                }
            };
            if let Err(err) = persist_result {
                warn!(
                    event_name = "local_oauth_retry_refresh_failure_persist_failed",
                    log_type = "ops",
                    trace_id = %trace_id,
                    provider_id = %plan.provider_id,
                    endpoint_id = %plan.endpoint_id,
                    key_id = %plan.key_id,
                    status_code,
                    refresh_status_code,
                    error = %crate::error::redact_error_debug(&err),
                    "gateway failed to persist oauth retry refresh failure"
                );
            }
            warn!(
                event_name = "local_oauth_retry_refresh_failed",
                log_type = "ops",
                trace_id = %trace_id,
                provider_id = %plan.provider_id,
                endpoint_id = %plan.endpoint_id,
                key_id = %plan.key_id,
                status_code,
                refresh_status_code,
                "gateway oauth retry refresh failed"
            );
            false
        }
        Err(err) => {
            warn!(
                event_name = "local_oauth_retry_refresh_failed",
                log_type = "ops",
                trace_id = %trace_id,
                provider_id = %plan.provider_id,
                endpoint_id = %plan.endpoint_id,
                key_id = %plan.key_id,
                status_code,
                // `LocalOAuthRefreshError` carries provider-generated details
                // in a few variants. Its `Debug` implementation deliberately
                // redacts those details; using `%` here would invoke
                // `Display` and could expose a raw transport URL/query or an
                // upstream error body in the ops log.
                error = ?err,
                "gateway oauth retry refresh failed"
            );
            false
        }
    }
}

fn report_context_string<'a>(
    report_context: Option<&'a serde_json::Value>,
    field: &str,
) -> Option<&'a str> {
    report_context
        .and_then(|context| context.get(field))
        .and_then(serde_json::Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
}

fn execution_plan_authorization(plan: &ExecutionPlan) -> Option<&str> {
    plan.headers
        .iter()
        .find(|(name, _)| name.eq_ignore_ascii_case("authorization"))
        .map(|(_, value)| value.as_str())
}

fn generic_oauth_transport_authorization(
    transport: &aether_provider_transport::GatewayProviderTransportSnapshot,
) -> Option<String> {
    aether_provider_transport::resolve_local_generic_oauth_transport_authorization(transport)
}

fn authorizations_use_same_access_token(left: &str, right: &str) -> bool {
    match (bearer_access_token(left), bearer_access_token(right)) {
        (Some(left), Some(right)) => left == right,
        _ => left.trim() == right.trim(),
    }
}

fn bearer_access_token(authorization: &str) -> Option<&str> {
    let mut parts = authorization.split_ascii_whitespace();
    let scheme = parts.next()?;
    let token = parts.next()?;
    (scheme.eq_ignore_ascii_case("bearer") && parts.next().is_none()).then_some(token)
}

fn replace_execution_plan_authorization(plan: &mut ExecutionPlan, authorization: String) {
    plan.headers
        .retain(|name, _| !name.eq_ignore_ascii_case("authorization"));
    plan.headers
        .insert("authorization".to_string(), authorization);
}

#[cfg(test)]
mod tests;
