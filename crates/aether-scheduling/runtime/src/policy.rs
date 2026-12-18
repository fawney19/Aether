//! Convert a provider's normalized presets into repository and ranking decisions.
use aether_scheduling_contracts::candidate_selection::StoredPoolKeyCandidateOrder;
use aether_scheduling_pool::{PoolSchedulingConfig, PoolSchedulingPreset};
use aether_scheduling_routing::ResolvedRoutingPolicy;

use crate::{ProviderPoolConfig, ProviderPoolSchedulingPreset};

impl ProviderPoolConfig {
    pub fn apply_routing_policy(
        &mut self,
        provider_id: &str,
        routing_policy: Option<&ResolvedRoutingPolicy>,
    ) {
        let override_policy = routing_policy
            .and_then(|policy| policy.pool_policy_overrides.get(provider_id))
            .filter(|override_policy| !override_policy.scheduling_presets.is_empty());
        if let Some(override_policy) = override_policy {
            let scheduling_presets = override_policy
                .scheduling_presets
                .iter()
                .map(|preset| ProviderPoolSchedulingPreset {
                    preset: preset.preset.clone(),
                    enabled: preset.enabled,
                    mode: preset.mode.clone(),
                })
                .collect::<Vec<_>>();
            self.lru_enabled = scheduling_presets
                .iter()
                .any(|preset| preset.enabled && preset.preset.eq_ignore_ascii_case("lru"));
            self.scheduling_presets = scheduling_presets;
        }
    }

    pub fn scheduling_config(&self, presets: Vec<PoolSchedulingPreset>) -> PoolSchedulingConfig {
        PoolSchedulingConfig {
            scheduling_presets: presets.into(),
            lru_enabled: self.lru_enabled,
            skip_exhausted_accounts: self.skip_exhausted_accounts,
            cost_limit_per_key_tokens: self.cost_limit_per_key_tokens,
        }
    }

    pub fn candidate_order(
        &self,
        active_presets: &[PoolSchedulingPreset],
        seed: impl FnOnce() -> String,
    ) -> StoredPoolKeyCandidateOrder {
        if let Some(distribution_mode) = active_presets.iter().find(|preset| {
            matches!(
                preset.preset.as_str(),
                "cache_affinity" | "load_balance" | "single_account"
            )
        }) {
            return match distribution_mode.preset.as_str() {
                "cache_affinity" => match distribution_mode.mode.as_deref() {
                    Some("lru") => StoredPoolKeyCandidateOrder::Lru,
                    Some("single_account") => StoredPoolKeyCandidateOrder::SingleAccount,
                    _ => StoredPoolKeyCandidateOrder::CacheAffinity,
                },
                "load_balance" => StoredPoolKeyCandidateOrder::LoadBalance { seed: seed() },
                "single_account" => StoredPoolKeyCandidateOrder::SingleAccount,
                _ => StoredPoolKeyCandidateOrder::InternalPriority,
            };
        }
        if self.lru_enabled {
            return StoredPoolKeyCandidateOrder::Lru;
        }
        StoredPoolKeyCandidateOrder::InternalPriority
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::provider_pool_config_from_config_value;
    use serde_json::json;

    fn config() -> ProviderPoolConfig {
        provider_pool_config_from_config_value(Some(&json!({
            "pool_advanced": {"cost_limit_per_key_tokens": 32}
        })))
        .unwrap()
    }

    fn preset(name: &str, mode: Option<&str>) -> PoolSchedulingPreset {
        PoolSchedulingPreset {
            preset: name.into(),
            mode: mode.map(str::to_owned),
            enabled: true,
        }
    }

    #[test]
    fn candidate_order_keeps_the_first_distribution_mode_and_only_seeds_load_balance() {
        use StoredPoolKeyCandidateOrder::*;
        let mut config = config();
        config.lru_enabled = false;
        assert_eq!(config.candidate_order(&[], || panic!()), InternalPriority);
        config.lru_enabled = true;
        assert_eq!(config.candidate_order(&[], || panic!()), Lru);
        for (mode, order) in [
            (Some("lru"), Lru),
            (Some("single_account"), SingleAccount),
            (None, CacheAffinity),
        ] {
            let presets = [preset("cache_affinity", mode), preset("load_balance", None)];
            assert_eq!(config.candidate_order(&presets, || panic!()), order);
        }
        assert_eq!(
            config.candidate_order(&[preset("load_balance", None)], || "page".into()),
            LoadBalance {
                seed: "page".into()
            }
        );
    }

    #[test]
    fn page_candidates_share_normalized_presets_and_preserve_provider_limits() {
        let config = config().scheduling_config(vec![preset("cost_first", None)]);
        let next = config.clone();
        assert!(std::sync::Arc::ptr_eq(
            &config.scheduling_presets,
            &next.scheduling_presets
        ));
        assert_eq!(next.cost_limit_per_key_tokens, Some(32));
    }
}
