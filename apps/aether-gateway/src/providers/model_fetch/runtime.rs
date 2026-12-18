use std::collections::{BTreeSet, HashMap};
use std::time::Duration;
use std::time::{SystemTime, UNIX_EPOCH};

use aether_data_contracts::repository::provider_catalog::{
    ProviderCatalogUpstreamMetadataNamespaceUpdate, StoredProviderCatalogEndpoint,
    StoredProviderCatalogKey, StoredProviderCatalogProvider,
};
use aether_provider_models::{
    apply_model_filters, fetch_models_from_transports_for_management, json_string_list,
    model_catalog_upstream_metadata, model_fetch_interval_minutes,
    model_fetch_startup_delay_seconds, model_fetch_startup_enabled, preset_models_for_provider,
    selected_models_fetch_endpoints, sync_provider_model_whitelist_associations,
    upstream_metadata_namespace_updates, ModelFetchAssociationStore, ModelFetchRunSummary,
};
use serde_json::{json, Value};
use tracing::{debug, info, warn};

use crate::{AppState, GatewayError};

pub(crate) mod state;

use self::state::ModelFetchRuntimeState;

#[derive(Debug, Clone)]
struct SelectedFetchTarget {
    provider: StoredProviderCatalogProvider,
    key: StoredProviderCatalogKey,
    endpoints: Vec<StoredProviderCatalogEndpoint>,
}

pub(crate) fn spawn_model_fetch_worker(state: AppState) -> Option<tokio::task::JoinHandle<()>> {
    if !state.has_provider_catalog_data_reader() || !state.has_provider_catalog_data_writer() {
        return None;
    }

    Some(crate::background::task_runtime::spawn_singleton_worker(
        state,
        crate::background::task_runtime::TASK_KEY_MODEL_FETCH_WORKER,
        |state| async move {
            if model_fetch_startup_enabled() {
                let startup_delay = model_fetch_startup_delay_seconds();
                if startup_delay > 0 {
                    tokio::time::sleep(Duration::from_secs(startup_delay)).await;
                }
                if let Err(err) = run_model_fetch_cycle(&state, "startup").await {
                    warn!(
                        error = %safe_model_fetch_error(&err.clone().into_message()),
                        "gateway model fetch startup failed"
                    );
                }
            } else {
                info!("gateway model fetch startup disabled");
            }

            let mut interval = tokio::time::interval(Duration::from_secs(
                model_fetch_interval_minutes().saturating_mul(60),
            ));
            interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
            interval.tick().await;
            loop {
                interval.tick().await;
                if let Err(err) = run_model_fetch_cycle(&state, "tick").await {
                    warn!(
                        error = %safe_model_fetch_error(&err.clone().into_message()),
                        "gateway model fetch tick failed"
                    );
                }
            }
        },
    ))
}

pub(crate) async fn perform_model_fetch_once(
    state: &AppState,
) -> Result<ModelFetchRunSummary, GatewayError> {
    perform_model_fetch_once_with_state(state).await
}

pub(crate) async fn perform_model_fetch_for_key(
    state: &AppState,
    provider_id: &str,
    key_id: &str,
) -> Result<ModelFetchRunSummary, GatewayError> {
    let key_ids = BTreeSet::from([key_id.to_string()]);
    perform_model_fetch_for_keys_with_state(state, provider_id, &key_ids).await
}

pub(crate) async fn perform_model_fetch_for_keys(
    state: &AppState,
    provider_id: &str,
    key_ids: &BTreeSet<String>,
) -> Result<ModelFetchRunSummary, GatewayError> {
    perform_model_fetch_for_keys_with_state(state, provider_id, key_ids).await
}

async fn perform_model_fetch_once_with_state<S>(
    state: &S,
) -> Result<ModelFetchRunSummary, GatewayError>
where
    S: ModelFetchRuntimeState + ?Sized,
{
    let targets = collect_fetch_targets(state, None, None).await?;
    execute_fetch_targets(state, targets).await
}

async fn perform_model_fetch_for_keys_with_state<S>(
    state: &S,
    provider_id: &str,
    key_ids: &BTreeSet<String>,
) -> Result<ModelFetchRunSummary, GatewayError>
where
    S: ModelFetchRuntimeState + ?Sized,
{
    let targets = collect_fetch_targets(state, Some(provider_id), Some(key_ids)).await?;
    execute_fetch_targets(state, targets).await
}

async fn collect_fetch_targets<S>(
    state: &S,
    provider_id_filter: Option<&str>,
    key_id_filter: Option<&BTreeSet<String>>,
) -> Result<Vec<SelectedFetchTarget>, GatewayError>
where
    S: ModelFetchRuntimeState + ?Sized,
{
    if !state.has_provider_catalog_data_reader() || !state.has_provider_catalog_data_writer() {
        return Ok(Vec::new());
    }

    let providers = state
        .list_provider_catalog_providers_for_model_fetch(true)
        .await?
        .into_iter()
        .filter(|provider| provider_id_filter.is_none_or(|provider_id| provider.id == provider_id))
        .collect::<Vec<_>>();
    if providers.is_empty() {
        return Ok(Vec::new());
    }

    let provider_ids = providers
        .iter()
        .map(|provider| provider.id.clone())
        .collect::<Vec<_>>();
    let mut endpoints_by_provider = HashMap::<String, Vec<StoredProviderCatalogEndpoint>>::new();
    for endpoint in state
        .list_provider_catalog_endpoints_for_model_fetch(&provider_ids)
        .await?
    {
        endpoints_by_provider
            .entry(endpoint.provider_id.clone())
            .or_default()
            .push(endpoint);
    }
    let mut keys_by_provider = HashMap::<String, Vec<StoredProviderCatalogKey>>::new();
    for key in state
        .list_provider_catalog_keys_for_model_fetch(&provider_ids)
        .await
        .map_err(GatewayError::Internal)?
    {
        keys_by_provider
            .entry(key.provider_id.clone())
            .or_default()
            .push(key);
    }

    let mut targets = Vec::new();
    for provider in providers {
        let endpoints = endpoints_by_provider
            .remove(&provider.id)
            .unwrap_or_default()
            .into_iter()
            .map(sanitize_model_fetch_endpoint)
            .collect::<Vec<_>>();
        let keys = keys_by_provider.remove(&provider.id).unwrap_or_default();
        let provider = sanitize_model_fetch_provider(provider);
        for key in keys {
            if key_id_filter.is_some_and(|key_ids| !key_ids.contains(&key.id)) {
                continue;
            }
            if !key.is_active || !key.auto_fetch_models {
                continue;
            }
            let selected_endpoints = selected_models_fetch_endpoints(&endpoints, &key);
            let key = sanitize_model_fetch_key(key);
            targets.push(SelectedFetchTarget {
                provider: provider.clone(),
                key,
                endpoints: selected_endpoints,
            });
        }
    }
    Ok(targets)
}

/// Keep only the key metadata needed after target collection. Raw catalog
/// rows contain encrypted credentials and transport secrets; model discovery
/// reopens a single snapshot by id when it actually needs to make a request.
fn sanitize_model_fetch_key(mut key: StoredProviderCatalogKey) -> StoredProviderCatalogKey {
    // `SelectedFetchTarget` lives across endpoint selection and the complete
    // fetch/persist operation.  Keep only fields consumed by that operation;
    // in particular, do not retain historical diagnostics, scheduling state,
    // usage counters, or transport configuration copied from a raw database
    // row.  The actual credential/proxy snapshot is reopened by id for one
    // endpoint at a time.
    key.capabilities = None;
    key.auth_type_by_format = None;
    key.allow_auth_channel_mismatch_formats = None;
    key.encrypted_api_key = None;
    key.encrypted_auth_config = None;
    key.note = None;
    key.internal_priority = 0;
    key.rate_multipliers = None;
    key.global_priority_by_format = None;
    key.expires_at_unix_secs = None;
    key.cache_ttl_minutes = 0;
    key.max_probe_interval_minutes = 0;
    key.proxy = None;
    key.fingerprint = None;
    key.rpm_limit = None;
    key.concurrent_limit = None;
    key.learned_rpm_limit = None;
    key.concurrent_429_count = None;
    key.rpm_429_count = None;
    key.last_429_at_unix_secs = None;
    key.last_429_type = None;
    key.adjustment_history = None;
    key.utilization_samples = None;
    key.last_probe_increase_at_unix_secs = None;
    key.last_rpm_peak = None;
    key.request_count = None;
    key.total_tokens = 0;
    key.total_cost_usd = 0.0;
    key.success_count = None;
    key.error_count = None;
    key.total_response_time_ms = None;
    key.last_used_at_unix_secs = None;
    key.last_models_fetch_at_unix_secs = None;
    key.last_models_fetch_error = None;
    key.oauth_invalid_at_unix_secs = None;
    key.oauth_invalid_reason = None;
    key.status_snapshot = None;
    key
}

/// Keep only non-secret provider metadata in a background fetch target.  The
/// authoritative transport snapshot is reopened by ID immediately before a
/// request, so carrying stored proxy/config JSON here would needlessly retain
/// credentials and could expose malformed historical values to later stages.
fn sanitize_model_fetch_provider(
    mut provider: StoredProviderCatalogProvider,
) -> StoredProviderCatalogProvider {
    provider.proxy = None;
    provider.config = None;
    provider
}

/// Endpoint selection needs only activity, format, and identity.  Clear
/// transport rules/proxy data because those are reloaded from the snapshot
/// just before execution.
fn sanitize_model_fetch_endpoint(
    mut endpoint: StoredProviderCatalogEndpoint,
) -> StoredProviderCatalogEndpoint {
    endpoint.header_rules = None;
    endpoint.body_rules = None;
    endpoint.config = None;
    endpoint.format_acceptance_config = None;
    endpoint.proxy = None;
    endpoint
}

async fn execute_fetch_targets<S>(
    state: &S,
    targets: Vec<SelectedFetchTarget>,
) -> Result<ModelFetchRunSummary, GatewayError>
where
    S: ModelFetchRuntimeState + ?Sized,
{
    let mut summary = ModelFetchRunSummary {
        attempted: targets.len(),
        succeeded: 0,
        failed: 0,
        skipped: 0,
    };
    for target in targets {
        match fetch_and_persist_key_models(state, &target).await? {
            KeyFetchDisposition::Succeeded => summary.succeeded += 1,
            KeyFetchDisposition::Failed => summary.failed += 1,
            KeyFetchDisposition::Skipped => summary.skipped += 1,
        }
    }
    Ok(summary)
}

async fn run_model_fetch_cycle<S>(state: &S, phase: &'static str) -> Result<(), GatewayError>
where
    S: ModelFetchRuntimeState + ?Sized,
{
    let summary = perform_model_fetch_once_with_state(state).await?;
    if summary.attempted == 0 {
        debug!(phase, "gateway model fetch found no eligible keys");
        return Ok(());
    }

    info!(
        phase,
        attempted = summary.attempted,
        succeeded = summary.succeeded,
        failed = summary.failed,
        skipped = summary.skipped,
        "gateway model fetch cycle completed"
    );
    Ok(())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum KeyFetchDisposition {
    Succeeded,
    Failed,
    Skipped,
}

async fn fetch_and_persist_key_models(
    state: &(impl ModelFetchRuntimeState + ?Sized),
    target: &SelectedFetchTarget,
) -> Result<KeyFetchDisposition, GatewayError> {
    let now_unix_secs = now_unix_secs();
    if target.endpoints.is_empty() {
        if let Some(models) = preset_models_for_provider(&target.provider.provider_type) {
            let fetched_model_ids = models
                .iter()
                .filter_map(|model| model.get("id"))
                .filter_map(Value::as_str)
                .map(ToOwned::to_owned)
                .collect::<Vec<_>>();
            let filtered_models = apply_model_filters(
                &fetched_model_ids,
                json_string_list(target.key.locked_models.as_ref()),
                json_string_list(target.key.model_include_patterns.as_ref()),
                json_string_list(target.key.model_exclude_patterns.as_ref()),
            );
            let upstream_metadata =
                model_catalog_upstream_metadata(&target.provider.provider_type, &models);
            persist_key_fetch_success(
                state,
                &target.key,
                now_unix_secs,
                &filtered_models,
                upstream_metadata.as_ref(),
            )
            .await?;
            state
                .write_upstream_models_cache(&target.provider.id, &target.key.id, &models)
                .await;
            sync_provider_model_whitelist_associations(
                state,
                &target.provider.id,
                &filtered_models,
            )
            .await
            .map_err(GatewayError::Internal)?;
            return Ok(KeyFetchDisposition::Succeeded);
        }
        persist_key_fetch_failure(
            state,
            &target.key,
            now_unix_secs,
            "No supported endpoint for Rust models fetch".to_string(),
        )
        .await?;
        return Ok(KeyFetchDisposition::Skipped);
    }

    let mut transports = Vec::new();
    let mut skipped_invalid_credential = false;
    for endpoint in &target.endpoints {
        match state
            .read_provider_transport_snapshot(&target.provider.id, &endpoint.id, &target.key.id)
            .await
        {
            Ok(Some(transport)) => transports.push(transport),
            Ok(None) => {
                warn!(
                    provider_id = %target.provider.id,
                    endpoint_id = %endpoint.id,
                    key_id = %target.key.id,
                    "gateway model fetch transport snapshot unavailable"
                );
            }
            Err(error) if is_nonfatal_legacy_credential_error(&error) => {
                skipped_invalid_credential = true;
                warn!(
                    event_name = "model_fetch_skipped_invalid_credential",
                    log_type = "ops",
                    provider_id = %target.provider.id,
                    endpoint_id = %endpoint.id,
                    key_id = %target.key.id,
                    reason = "invalid_stored_credential",
                    "gateway skipped model fetch for an invalid stored credential"
                );
            }
            Err(error) => return Err(error),
        }
    }

    // A malformed legacy credential is isolated to its key. Do not turn it
    // into a cycle-wide failure (or rewrite the row merely to record a fetch
    // error), and let other eligible keys continue through the worker.
    if transports.is_empty() && skipped_invalid_credential {
        return Ok(KeyFetchDisposition::Skipped);
    }

    if transports.is_empty() {
        persist_key_fetch_failure(
            state,
            &target.key,
            now_unix_secs,
            "Provider transport snapshot unavailable".to_string(),
        )
        .await?;
        return Ok(KeyFetchDisposition::Skipped);
    }

    let codex_client_version = if target
        .provider
        .provider_type
        .trim()
        .eq_ignore_ascii_case("codex")
    {
        state
            .read_recent_codex_catalog_client_version(&target.provider.id, &target.key.id)
            .await
    } else {
        None
    };
    let result = match fetch_models_from_transports_for_management(
        state,
        &transports,
        codex_client_version.as_deref(),
    )
    .await
    {
        Ok(result) => result,
        Err(err) => {
            let safe_error = safe_model_fetch_error(&err);
            persist_key_fetch_failure(state, &target.key, now_unix_secs, safe_error.clone())
                .await?;
            warn!(
                provider_id = %target.provider.id,
                key_id = %target.key.id,
                error = %safe_error,
                "gateway model fetch failed"
            );
            return Ok(KeyFetchDisposition::Failed);
        }
    };

    if !result.has_success {
        let error = if result.errors.is_empty() {
            "Upstream models fetch failed".to_string()
        } else {
            result.errors.join("; ")
        };
        let safe_error = safe_model_fetch_error(&error);
        persist_key_fetch_failure(state, &target.key, now_unix_secs, safe_error.clone()).await?;
        warn!(
            provider_id = %target.provider.id,
            key_id = %target.key.id,
            error = %safe_error,
            "gateway model fetch failed"
        );
        return Ok(KeyFetchDisposition::Failed);
    }

    let filtered_models = apply_model_filters(
        &result.fetched_model_ids,
        json_string_list(target.key.locked_models.as_ref()),
        json_string_list(target.key.model_include_patterns.as_ref()),
        json_string_list(target.key.model_exclude_patterns.as_ref()),
    );
    persist_key_fetch_success(
        state,
        &target.key,
        now_unix_secs,
        &filtered_models,
        result.upstream_metadata.as_ref(),
    )
    .await?;
    state
        .write_upstream_models_cache(&target.provider.id, &target.key.id, &result.legacy_models)
        .await;
    sync_provider_model_whitelist_associations(state, &target.provider.id, &filtered_models)
        .await
        .map_err(GatewayError::Internal)?;
    Ok(KeyFetchDisposition::Succeeded)
}

async fn persist_key_fetch_failure(
    state: &(impl ModelFetchRuntimeState + ?Sized),
    key: &StoredProviderCatalogKey,
    now_unix_secs: u64,
    error: String,
) -> Result<(), GatewayError> {
    let safe_error = safe_model_fetch_error(&error);
    state
        .update_provider_catalog_key_model_fetch_state(
            &key.id,
            key.allowed_models.as_ref(),
            Some(now_unix_secs),
            Some(&safe_error),
            Some(now_unix_secs),
        )
        .await?;
    Ok(())
}

pub(crate) fn safe_model_fetch_error(error: &str) -> String {
    let trimmed = error.trim();
    match trimmed {
        "No supported endpoint for Rust models fetch"
        | "Provider transport snapshot unavailable" => return trimmed.to_string(),
        _ => {}
    }

    let lower = trimmed.to_ascii_lowercase();
    if let Some(status) = model_fetch_error_http_status(&lower) {
        return match status {
            401 => "Upstream models fetch authentication failed (status 401)".to_string(),
            403 => "Upstream models fetch authorization failed (status 403)".to_string(),
            404 => "Upstream models fetch endpoint not found (status 404)".to_string(),
            408 => "Upstream models fetch timed out (status 408)".to_string(),
            429 => "Upstream models fetch rate limited (status 429)".to_string(),
            _ => format!("Upstream models fetch failed (status {status})"),
        };
    }
    if lower.contains("unauthorized")
        || lower.contains("authentication failed")
        || lower.contains("invalid api key")
        || lower.contains("invalid token")
    {
        return "Upstream models fetch authentication failed".to_string();
    }
    if lower.contains("forbidden") || lower.contains("authorization failed") {
        return "Upstream models fetch authorization failed".to_string();
    }
    if lower.contains("rate limit") || lower.contains("too many requests") {
        return "Upstream models fetch rate limited".to_string();
    }
    if lower.contains("timeout") || lower.contains("timed out") {
        return "Upstream models fetch timed out".to_string();
    }
    if lower.contains("missing api key")
        || lower.contains("missing access token")
        || (lower.contains("requires") && lower.contains("auth"))
    {
        return "Provider credentials unavailable for models fetch".to_string();
    }
    if lower.contains("private_key")
        || lower.contains("auth_config")
        || lower.contains("configuration")
    {
        return "Provider models fetch configuration is invalid".to_string();
    }
    if lower.contains("response body")
        || lower.contains("json")
        || lower.contains("malformed")
        || lower.contains("parse")
        || lower.contains("no models")
        || lower.contains("invalid response")
    {
        return "Upstream models fetch response was invalid".to_string();
    }
    if lower.contains("connect")
        || lower.contains("connection")
        || lower.contains("network")
        || lower.contains("dns")
        || lower.contains("tls")
        || lower.contains("certificate")
    {
        return "Upstream models fetch connection failed".to_string();
    }
    "Upstream models fetch failed".to_string()
}

/// Credential decoding failures from old catalog rows are isolated by the
/// background model-fetch worker. Normal request/admin paths remain fail
/// closed; this predicate only controls whether one maintenance item may be
/// skipped without aborting the whole cycle.
fn is_nonfatal_legacy_credential_error(error: &GatewayError) -> bool {
    let GatewayError::Internal(message) = error else {
        return false;
    };
    let message = message.to_ascii_lowercase();
    // Missing encryption configuration is an operational failure and must
    // remain fail-closed.  Only errors that identify a stored field or a
    // malformed legacy ciphertext are safe to isolate to one key.
    if message.contains("encryption key is not configured") {
        return false;
    }
    message.contains("provider_api_keys.api_key")
        || message.contains("provider_api_keys.auth_config")
        || message.contains("stored provider proxy credentials cannot be decrypted")
        || message.contains("stored endpoint proxy credentials cannot be decrypted")
        || message.contains("stored key proxy credentials cannot be decrypted")
        || message.contains("stored provider proxy changed during credential migration")
        || message.contains("stored endpoint proxy changed during credential migration")
        || message.contains("stored key changed during credential migration")
        || message.contains("stored provider proxy credential migration did not stabilize")
        || message.contains("stored endpoint proxy credential migration did not stabilize")
        || message.contains("stored key proxy credential migration did not stabilize")
        || message.contains("legacy provider catalog credential")
        || message.contains("provider catalog credential is not an authenticated ciphertext")
        || message.contains("provider catalog credential contains reserved framing")
        || message.contains("provider catalog credential authentication failed")
        || message.contains("provider catalog credential envelope")
}

fn model_fetch_error_http_status(error: &str) -> Option<u16> {
    [
        "http ",
        "status ",
        "status=",
        "status:",
        "status_code=",
        "status_code:",
    ]
    .into_iter()
    .find_map(|marker| {
        let suffix = error.split_once(marker)?.1.trim_start();
        let digits = suffix
            .bytes()
            .take_while(u8::is_ascii_digit)
            .take(3)
            .collect::<Vec<_>>();
        (digits.len() == 3)
            .then(|| std::str::from_utf8(&digits).ok()?.parse::<u16>().ok())
            .flatten()
            .filter(|status| (400..600).contains(status))
    })
}

async fn persist_key_fetch_success(
    state: &(impl ModelFetchRuntimeState + ?Sized),
    key: &StoredProviderCatalogKey,
    now_unix_secs: u64,
    allowed_models: &[String],
    upstream_metadata: Option<&Value>,
) -> Result<(), GatewayError> {
    let allowed_models = if allowed_models.is_empty() {
        None
    } else {
        Some(json!(allowed_models))
    };
    let upstream_metadata_updates = upstream_metadata
        .map(|upstream_metadata| {
            upstream_metadata_namespace_updates(key.upstream_metadata.as_ref(), upstream_metadata)
                .into_iter()
                .map(
                    |(namespace, value)| ProviderCatalogUpstreamMetadataNamespaceUpdate {
                        namespace,
                        value,
                    },
                )
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    state
        .update_provider_catalog_key_model_fetch_success(
            &key.id,
            allowed_models.as_ref(),
            now_unix_secs,
            &upstream_metadata_updates,
            Some(now_unix_secs),
        )
        .await?;
    Ok(())
}

fn now_unix_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

#[cfg(test)]
mod tests;
