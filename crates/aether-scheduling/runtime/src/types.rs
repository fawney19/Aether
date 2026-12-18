//! Pool configuration and per-request signals shared by dispatch and management.

use aether_scheduling_pool::PoolMemberScoreRules;
use std::collections::{BTreeMap, BTreeSet};

pub const PROVIDER_POOL_SCAN_BATCH: u64 = 200;
pub const PROVIDER_POOL_QUOTA_PROBE_ACTIVE_SET_PREFIX: &str = "ap:quota_probe:active_members";

pub fn provider_pool_quota_probe_active_members_key(provider_id: &str) -> String {
    format!("{PROVIDER_POOL_QUOTA_PROBE_ACTIVE_SET_PREFIX}:{provider_id}")
}

pub use aether_scheduling_pool::PoolSchedulingPreset as ProviderPoolSchedulingPreset;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProviderPoolUnschedulableRule {
    pub keyword: String,
    pub duration_minutes: u64,
}

#[derive(Debug, Clone)]
pub struct ProviderPoolConfig {
    pub scheduling_presets: Vec<ProviderPoolSchedulingPreset>,
    pub unschedulable_rules: Vec<ProviderPoolUnschedulableRule>,
    pub lru_enabled: bool,
    pub skip_exhausted_accounts: bool,
    pub reserve_minimum_quota: bool,
    pub sticky_session_ttl_seconds: u64,
    pub latency_window_seconds: u64,
    pub latency_sample_limit: u64,
    pub cost_window_seconds: u64,
    pub cost_limit_per_key_tokens: Option<u64>,
    pub rate_limit_cooldown_seconds: u64,
    pub overload_cooldown_seconds: u64,
    pub probing_enabled: bool,
    pub probing_target_percent: Option<f64>,
    pub probing_target_count: Option<u64>,
    pub probe_concurrency: u64,
    pub account_self_check_enabled: bool,
    pub account_self_check_interval_minutes: u64,
    pub account_self_check_concurrency: u64,
    pub score_top_n: u64,
    pub score_fallback_scan_limit: u64,
    pub score_rules: PoolMemberScoreRules,
    pub stream_timeout_threshold: u64,
    pub stream_timeout_window_seconds: u64,
    pub stream_timeout_cooldown_seconds: u64,
}

#[derive(Debug, Default)]
pub struct ProviderPoolRuntimeState {
    /// Borrowed by the scheduler for this page. Management also uses these signals.
    pub scheduling: aether_scheduling_pool::PoolRuntimeState,
    pub total_sticky_sessions: usize,
    pub sticky_sessions_by_key: BTreeMap<String, usize>,
    pub active_probe_member_ids: BTreeSet<String>,
    // Scheduling only fetches membership for candidates on the current page.
    // The admin snapshot contains the full set and leaves this at zero.
    pub active_probe_off_page: usize,
    pub provider_in_flight: usize,
    pub provider_ema_in_flight: f64,
    pub provider_desired_hot: usize,
    pub provider_burst_pending: bool,
    pub cooldown_ttl_by_key: BTreeMap<String, u64>,
}

impl ProviderPoolRuntimeState {
    pub fn active_probe_count(&self) -> usize {
        self.active_probe_off_page
            .saturating_add(self.active_probe_member_ids.len())
    }
}
