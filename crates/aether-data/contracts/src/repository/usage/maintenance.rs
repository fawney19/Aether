use chrono::{DateTime, Utc};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct PendingUsageCleanupSummary {
    pub failed: usize,
    pub recovered: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct UsageCounterFlushSummary {
    pub rows_claimed: usize,
    pub api_key_targets: usize,
    pub provider_api_key_targets: usize,
    pub model_targets: usize,
    pub provider_monthly_targets: usize,
    pub proxy_node_targets: usize,
    pub management_token_targets: usize,
    pub api_key_last_used_targets: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub struct UsageCounterHealthSnapshot {
    pub pending_rows: u64,
    pub processed_rows: u64,
    pub oldest_pending_created_at_unix_secs: Option<u64>,
    pub latest_processed_at_unix_secs: Option<u64>,
    pub pending_by_kind: std::collections::BTreeMap<String, u64>,
}

/// Exact pending usage-counter health suitable for frequent metrics collection.
///
/// This deliberately excludes processed-row totals and the latest processed timestamp. Those
/// fields require inspecting the unbounded processed history and belong to the lower-frequency
/// administrative health snapshot instead.
#[derive(Debug, Clone, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub struct UsageCounterPendingHealthSnapshot {
    pub pending_rows: u64,
    pub oldest_pending_created_at_unix_secs: Option<u64>,
    pub pending_by_kind: std::collections::BTreeMap<String, u64>,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ProxyNodeCounterDelta {
    pub node_id: String,
    /// Incarnation fence captured when the request plan selected this node.
    /// Counter writes must never silently rebind to a different incarnation
    /// that reused the same node id.
    #[serde(default)]
    pub expected_tunnel_generation: Option<String>,
    pub total_requests_delta: i64,
    pub failed_requests_delta: i64,
    pub dns_failures_delta: i64,
    pub stream_errors_delta: i64,
}

impl ProxyNodeCounterDelta {
    pub fn is_noop(&self) -> bool {
        self.node_id.trim().is_empty()
            || (self.total_requests_delta <= 0
                && self.failed_requests_delta <= 0
                && self.dns_failures_delta <= 0
                && self.stream_errors_delta <= 0)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ManagementTokenCounterDelta {
    pub token_id: String,
    pub usage_count_delta: i64,
    pub last_used_at_unix_secs: Option<u64>,
    pub last_used_ip: Option<String>,
}

impl ManagementTokenCounterDelta {
    pub fn is_noop(&self) -> bool {
        self.token_id.trim().is_empty()
            || (self.usage_count_delta <= 0
                && self.last_used_at_unix_secs.is_none()
                && self
                    .last_used_ip
                    .as_deref()
                    .map(str::trim)
                    .unwrap_or("")
                    .is_empty())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApiKeyLastUsedDelta {
    pub api_key_id: String,
    pub last_used_at_unix_secs: u64,
}

impl ApiKeyLastUsedDelta {
    pub fn is_noop(&self) -> bool {
        self.api_key_id.trim().is_empty()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub struct UsageCleanupSummary {
    pub body_externalized: usize,
    pub legacy_body_refs_migrated: usize,
    pub body_cleaned: usize,
    pub header_cleaned: usize,
    pub keys_cleaned: usize,
    pub records_deleted: usize,
    pub cost_reservations_deleted: usize,
    pub request_admissions_deleted: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct UsageCleanupWindow {
    pub detail_cutoff: DateTime<Utc>,
    pub compressed_cutoff: DateTime<Utc>,
    pub header_cutoff: DateTime<Utc>,
    pub log_cutoff: DateTime<Utc>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct UsageCleanupTargets {
    pub detail_body: bool,
    pub compressed_body: bool,
    pub headers: bool,
    pub records: bool,
    pub expired_keys: bool,
}

impl UsageCleanupTargets {
    pub const fn all_policy_targets() -> Self {
        Self {
            detail_body: true,
            compressed_body: true,
            headers: true,
            records: true,
            expired_keys: true,
        }
    }

    pub const fn body_targets() -> Self {
        Self {
            detail_body: true,
            compressed_body: true,
            headers: false,
            records: false,
            expired_keys: false,
        }
    }

    pub const fn any_selected(self) -> bool {
        self.detail_body
            || self.compressed_body
            || self.headers
            || self.records
            || self.expired_keys
    }
}

impl Default for UsageCleanupTargets {
    fn default() -> Self {
        Self::all_policy_targets()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub enum UsageCleanupExecutionMode {
    #[default]
    Policy,
    BeforeNowBodyFields,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct UsageCleanupPreviewCounts {
    pub detail: u64,
    pub compressed: u64,
    pub header: u64,
    pub log: u64,
}
