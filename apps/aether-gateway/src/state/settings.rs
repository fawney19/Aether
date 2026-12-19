use super::AppState;
use crate::data::GatewayDataState;
use crate::error::GatewayError;
use crate::infrastructure::cache::{SchedulerAffinityTarget, SystemConfigInflightRegistration};
use std::sync::Arc;
use std::time::Duration;
use tracing::warn;

const SYSTEM_CONFIG_CACHE_TTL: Duration = Duration::from_secs(30);
// Requests may use a stale value after the fresh window until the entry reaches
// five minutes of total age. Direct database edits that bypass AppState
// invalidation can therefore take at most this bounded interval to appear.
const SYSTEM_CONFIG_CACHE_MAX_STALENESS: Duration = Duration::from_secs(5 * 60);
const SCHEDULER_AFFECTING_SYSTEM_CONFIG_KEYS: &[&str] = &["enable_format_conversion"];
const AUTH_AFFECTING_SYSTEM_CONFIG_KEYS: &[&str] = &[
    crate::api::constants::DEFAULT_USER_GROUP_CONFIG_KEY,
    crate::api::constants::ANTIGRAVITY_BEARER_BRIDGE_CONFIG_KEY,
];
const FRONTDOOR_RPM_AFFECTING_SYSTEM_CONFIG_KEYS: &[&str] = &["rate_limit_per_minute"];
const CHAT_PII_REDACTION_SYSTEM_CONFIG_PREFIX: &str = "module.chat_pii_redaction.";
fn system_config_key_affects_scheduler(key: &str) -> bool {
    let key = key.trim();
    SCHEDULER_AFFECTING_SYSTEM_CONFIG_KEYS.contains(&key)
}

fn system_config_key_affects_auth(key: &str) -> bool {
    let key = key.trim();
    AUTH_AFFECTING_SYSTEM_CONFIG_KEYS.contains(&key)
}

fn system_config_key_affects_frontdoor_rpm(key: &str) -> bool {
    let key = key.trim();
    FRONTDOOR_RPM_AFFECTING_SYSTEM_CONFIG_KEYS.contains(&key)
}

fn system_config_key_affects_chat_pii_redaction(key: &str) -> bool {
    key.trim()
        .starts_with(CHAT_PII_REDACTION_SYSTEM_CONFIG_PREFIX)
}

fn system_config_key_affects_provider_transport_snapshot(key: &str) -> bool {
    key.trim() == "enable_format_conversion"
}

impl AppState {
    pub(crate) async fn read_system_config_json_value(
        &self,
        key: &str,
    ) -> Result<Option<serde_json::Value>, GatewayError> {
        let value = self
            .read_system_config_json_value_with_cache_windows(
                key,
                SYSTEM_CONFIG_CACHE_TTL,
                SYSTEM_CONFIG_CACHE_MAX_STALENESS,
            )
            .await?;
        Ok(value)
    }

    pub(crate) async fn system_config_snapshot(
        &self,
        keys: &[&str],
    ) -> Result<serde_json::Map<String, serde_json::Value>, GatewayError> {
        self.data
            .system_config_snapshot(keys)
            .await
            .map_err(|err| GatewayError::Internal(err.to_string()))
    }

    pub(crate) async fn save_smtp_config(
        &self,
        expected: &serde_json::Map<String, serde_json::Value>,
        settings: &[(&str, serde_json::Value, &str)],
    ) -> Result<bool, GatewayError> {
        let entries = settings
            .iter()
            .map(
                |(key, value, description)| crate::data::repositories::StoredSystemConfigEntry {
                    key: (*key).to_string(),
                    value: value.clone(),
                    description: Some((*description).to_string()),
                    updated_at_unix_secs: None,
                },
            )
            .collect::<Vec<_>>();
        let saved = self
            .data
            .compare_and_upsert_system_configs(expected, &entries)
            .await
            .map_err(|err| GatewayError::Internal(err.to_string()))?;
        // Invalidate instead of repopulating with an earlier writer's response.
        for entry in entries {
            self.system_config_cache.invalidate(&entry.key);
        }
        Ok(saved)
    }

    pub(crate) async fn read_system_config_json_value_strong(
        &self,
        key: &str,
    ) -> Result<Option<serde_json::Value>, GatewayError> {
        let value = self
            .data
            .find_system_config_value_strong(key)
            .await
            .map_err(|err| GatewayError::Internal(err.to_string()))?;
        Ok(value)
    }

    pub(crate) async fn compare_and_set_system_config_string_value(
        &self,
        key: &str,
        expected: &str,
        replacement: &str,
    ) -> Result<bool, GatewayError> {
        let result = self
            .data
            .compare_and_set_system_config_string_value(key, expected, replacement)
            .await;
        self.system_config_cache.invalidate(key);
        result.map_err(|err| GatewayError::Internal(err.to_string()))
    }

    async fn read_system_config_json_value_with_cache_windows(
        &self,
        key: &str,
        fresh_ttl: Duration,
        max_staleness: Duration,
    ) -> Result<Option<serde_json::Value>, GatewayError> {
        let max_staleness = max_staleness.max(fresh_ttl);
        if let Some((value, age)) = self.system_config_cache.get_with_age(key, max_staleness) {
            if age > fresh_ttl {
                self.spawn_system_config_refresh(key, max_staleness);
            }
            return Ok(value);
        }

        loop {
            match self.system_config_cache.register_load(key) {
                SystemConfigInflightRegistration::Bypass => {
                    return self
                        .data
                        .find_system_config_value(key)
                        .await
                        .map_err(|err| GatewayError::Internal(err.to_string()));
                }
                SystemConfigInflightRegistration::Follower(waiter) => {
                    waiter.wait().await?;
                    if let Some((value, _age)) =
                        self.system_config_cache.get_with_age(key, max_staleness)
                    {
                        return Ok(value);
                    }
                }
                SystemConfigInflightRegistration::Leader(guard) => {
                    let value = match self.data.find_system_config_value(key).await {
                        Ok(value) => value,
                        Err(error) => {
                            let error = GatewayError::Internal(error.to_string());
                            guard.fail(error.clone());
                            return Err(error);
                        }
                    };
                    self.system_config_cache.insert_if_generation(
                        key.to_string(),
                        value.clone(),
                        max_staleness,
                        guard.generation(),
                    );
                    return Ok(value);
                }
            }
        }
    }

    fn spawn_system_config_refresh(&self, key: &str, max_staleness: Duration) {
        let Some(guard) = self.system_config_cache.try_register_owned_leader(key) else {
            return;
        };
        let key = key.to_string();
        let cache = Arc::clone(&self.system_config_cache);
        let data = Arc::clone(&self.data);
        let generation = guard.generation();
        tokio::spawn(async move {
            match data.find_system_config_value(&key).await {
                Ok(value) => {
                    cache.insert_if_generation(key, value, max_staleness, generation);
                }
                Err(error) => {
                    guard.fail(GatewayError::Internal(error.to_string()));
                    warn!(error = %crate::error::redact_error_detail(&error), "background system config refresh failed");
                }
            }
            drop(guard);
        });
    }

    pub(crate) async fn upsert_system_config_json_value(
        &self,
        key: &str,
        value: &serde_json::Value,
        description: Option<&str>,
    ) -> Result<serde_json::Value, GatewayError> {
        let value = self
            .data
            .upsert_system_config_value(key, value, description)
            .await
            .map_err(|err| GatewayError::Internal(err.to_string()))?;
        self.remember_system_config_write(key, Some(value.clone()));
        Ok(value)
    }

    pub(crate) async fn list_system_config_entries(
        &self,
    ) -> Result<Vec<crate::data::repositories::StoredSystemConfigEntry>, GatewayError> {
        self.data
            .list_system_config_entries()
            .await
            .map_err(|err| GatewayError::Internal(err.to_string()))
    }

    pub(crate) async fn upsert_system_config_entry(
        &self,
        key: &str,
        value: &serde_json::Value,
        description: Option<&str>,
    ) -> Result<crate::data::repositories::StoredSystemConfigEntry, GatewayError> {
        let entry = self
            .data
            .upsert_system_config_entry(key, value, description)
            .await
            .map_err(|err| GatewayError::Internal(err.to_string()))?;
        self.remember_system_config_write(entry.key.as_str(), Some(entry.value.clone()));
        Ok(entry)
    }

    pub(crate) async fn delete_system_config_value(&self, key: &str) -> Result<bool, GatewayError> {
        let deleted = self
            .data
            .delete_system_config_value(key)
            .await
            .map_err(|err| GatewayError::Internal(err.to_string()))?;
        self.system_config_cache
            .insert(key.to_string(), None, SYSTEM_CONFIG_CACHE_MAX_STALENESS);
        if deleted && system_config_key_affects_scheduler(key) {
            self.invalidate_scheduler_affinity_cache();
        }
        if deleted && system_config_key_affects_auth(key) {
            self.invalidate_auth_context_cache();
        }
        if deleted && system_config_key_affects_frontdoor_rpm(key) {
            self.frontdoor_user_rpm.clear_system_default_cache();
        }
        if deleted && system_config_key_affects_chat_pii_redaction(key) {
            crate::privacy::clear_chat_pii_redaction_runtime_config_cache(
                &self.chat_pii_redaction_runtime_config_cache,
            );
        }
        if deleted && system_config_key_affects_provider_transport_snapshot(key) {
            self.clear_provider_transport_snapshot_cache();
        }
        Ok(deleted)
    }

    pub(crate) fn invalidate_provider_routing_caches(&self) {
        self.data.clear_minimal_candidate_selection_cache();
        self.data.clear_routing_group_cache();
        self.data.clear_provider_catalog_cache();
        self.endpoint_response_header_rules_cache.clear();
        self.auth_request_cost_upper_bound_cache.clear();
        self.routing_group_selection_cache.clear();
        self.candidate_row_page_cache.clear();
        self.candidate_page_cache.clear();
        self.candidate_resolved_page_cache.clear();
        self.clear_provider_transport_snapshot_cache();
        self.invalidate_scheduler_affinity_cache();
    }

    pub(crate) fn invalidate_provider_health_routing_caches(&self) {
        self.data.clear_minimal_candidate_selection_cache();
        self.data.clear_provider_catalog_cache();
        self.candidate_row_page_cache.clear();
        self.candidate_page_cache.clear();
        self.candidate_resolved_page_cache.clear();
        // Transport snapshots contain static provider/endpoint/key configuration,
        // including `is_active`, but not runtime health, circuit-breaker, or
        // adaptive projections. Keeping them avoids a global three-query transport
        // reload after every runtime health feedback write.
    }

    pub(crate) fn invalidate_provider_runtime_state_caches(&self) {
        self.data.clear_minimal_candidate_selection_cache();
        self.data.clear_provider_catalog_cache();
    }

    pub(crate) fn invalidate_provider_transport_runtime_state_caches(&self) {
        self.invalidate_provider_runtime_state_caches();
        self.clear_provider_transport_snapshot_cache();
    }

    pub(crate) fn invalidate_wallet_access_cache(&self) {
        // Clear the input before decisions derived from it. A gift credit or
        // reversal does not change key permissions, routing or model settings.
        self.auth_wallet_snapshot_cache.clear();
        self.auth_context_cache.clear();
    }

    pub(crate) fn invalidate_auth_context_cache(&self) {
        // The data-layer reader has its own 30s read-through snapshot cache;
        // clear it together with the request-level auth caches so a key or
        // wallet mutation is visible immediately when refresh-on-hit is off.
        self.data.clear_auth_api_key_read_cache();
        self.background_data.clear_auth_api_key_read_cache();
        self.auth_snapshot_cache.clear();
        self.user_model_capability_settings_cache.clear();
        self.user_feature_settings_cache.clear();
        self.auth_api_key_force_capabilities_cache.clear();
        self.auth_api_key_feature_settings_cache.clear();
        self.auth_daily_quota_availability_cache.clear();
        self.auth_plan_usage_policy_cache.clear();
        self.invalidate_wallet_access_cache();
        self.auth_request_cost_upper_bound_cache.clear();
        self.provider_quota_snapshot_cache.clear();
        self.user_groups_for_user_cache.clear();
        self.routing_group_selection_cache.clear();
        self.candidate_row_page_cache.clear();
        self.candidate_page_cache.clear();
        self.candidate_resolved_page_cache.clear();
    }

    pub(super) fn remember_system_config_write(&self, key: &str, value: Option<serde_json::Value>) {
        self.system_config_cache
            .insert(key.to_string(), value, SYSTEM_CONFIG_CACHE_MAX_STALENESS);
        if system_config_key_affects_scheduler(key) {
            self.invalidate_scheduler_affinity_cache();
        }
        if system_config_key_affects_auth(key) {
            self.invalidate_auth_context_cache();
        }
        if system_config_key_affects_frontdoor_rpm(key) {
            self.frontdoor_user_rpm.clear_system_default_cache();
        }
        if system_config_key_affects_chat_pii_redaction(key) {
            crate::privacy::clear_chat_pii_redaction_runtime_config_cache(
                &self.chat_pii_redaction_runtime_config_cache,
            );
        }
        if system_config_key_affects_provider_transport_snapshot(key) {
            self.clear_provider_transport_snapshot_cache();
        }
    }
}

#[cfg(test)]
mod tests;
