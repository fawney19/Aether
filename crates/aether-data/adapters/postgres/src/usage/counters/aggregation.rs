use super::queries::{
    USAGE_COUNTER_KIND_API_KEY, USAGE_COUNTER_KIND_API_KEY_LAST_USED,
    USAGE_COUNTER_KIND_MANAGEMENT_TOKEN, USAGE_COUNTER_KIND_MODEL,
    USAGE_COUNTER_KIND_PROVIDER_API_KEY, USAGE_COUNTER_KIND_PROVIDER_MONTHLY,
    USAGE_COUNTER_KIND_PROXY_NODE,
};
use aether_data_contracts::repository::usage::{
    ApiKeyLastUsedDelta, ApiKeyUsageDelta, ManagementTokenCounterDelta, ModelUsageDelta,
    ProviderApiKeyUsageDelta, ProxyNodeCounterDelta,
};
use aether_data_contracts::DataLayerError;
use std::collections::BTreeMap;

pub(in crate::usage) struct UsageCounterDeltaRow {
    pub(in crate::usage) id: String,
    pub(in crate::usage) kind: String,
    pub(in crate::usage) target_id: String,
    pub(in crate::usage) target_tunnel_generation: Option<String>,
    pub(in crate::usage) request_count_delta: i64,
    pub(in crate::usage) total_requests_delta: i64,
    pub(in crate::usage) success_count_delta: i64,
    pub(in crate::usage) error_count_delta: i64,
    pub(in crate::usage) dns_failures_delta: i64,
    pub(in crate::usage) stream_errors_delta: i64,
    pub(in crate::usage) total_tokens_delta: i64,
    pub(in crate::usage) total_cost_usd_delta: f64,
    pub(in crate::usage) total_response_time_ms_delta: i64,
    pub(in crate::usage) last_used_at_unix_secs: Option<u64>,
    pub(in crate::usage) last_used_ip: Option<String>,
    pub(in crate::usage) candidate_last_used_at_unix_secs: Option<u64>,
    pub(in crate::usage) removed_last_used_at_unix_secs: Option<u64>,
    pub(in crate::usage) usage_created_at_unix_secs: Option<u64>,
}

#[derive(Default)]
pub(in crate::usage) struct UsageCounterDeltaAggregates {
    pub(in crate::usage) api_keys: BTreeMap<String, ApiKeyUsageDelta>,
    pub(in crate::usage) provider_api_keys: BTreeMap<String, ProviderApiKeyUsageDelta>,
    pub(in crate::usage) models: BTreeMap<String, ModelUsageDelta>,
    pub(in crate::usage) provider_monthly: BTreeMap<String, f64>,
    pub(in crate::usage) proxy_nodes: BTreeMap<(String, String), ProxyNodeCounterDelta>,
    pub(in crate::usage) management_tokens: BTreeMap<String, ManagementTokenCounterDelta>,
    pub(in crate::usage) api_key_last_used: BTreeMap<String, ApiKeyLastUsedDelta>,
}

impl UsageCounterDeltaAggregates {
    pub(in crate::usage) fn from_rows(
        rows: &[UsageCounterDeltaRow],
    ) -> Result<Self, DataLayerError> {
        let mut aggregates = Self::default();
        for row in rows {
            if !row.total_cost_usd_delta.is_finite() {
                return Err(DataLayerError::UnexpectedValue(format!(
                    "usage_counter_deltas.total_cost_usd_delta is not finite for {}",
                    row.id
                )));
            }
            match row.kind.as_str() {
                USAGE_COUNTER_KIND_API_KEY => {
                    let entry = aggregates
                        .api_keys
                        .entry(row.target_id.clone())
                        .or_default();
                    entry.total_requests += row.total_requests_delta;
                    entry.total_tokens += row.total_tokens_delta;
                    entry.total_cost_usd += row.total_cost_usd_delta;
                    merge_optional_max(
                        &mut entry.candidate_last_used_at_unix_secs,
                        row.candidate_last_used_at_unix_secs,
                    );
                    merge_optional_max(
                        &mut entry.removed_last_used_at_unix_secs,
                        row.removed_last_used_at_unix_secs,
                    );
                }
                USAGE_COUNTER_KIND_PROVIDER_API_KEY => {
                    let entry = aggregates
                        .provider_api_keys
                        .entry(row.target_id.clone())
                        .or_default();
                    entry.request_count += row.request_count_delta;
                    entry.success_count += row.success_count_delta;
                    entry.error_count += row.error_count_delta;
                    entry.total_tokens += row.total_tokens_delta;
                    entry.total_cost_usd += row.total_cost_usd_delta;
                    entry.total_response_time_ms += row.total_response_time_ms_delta;
                    merge_optional_max(
                        &mut entry.candidate_last_used_at_unix_secs,
                        row.candidate_last_used_at_unix_secs,
                    );
                    merge_optional_max(
                        &mut entry.removed_last_used_at_unix_secs,
                        row.removed_last_used_at_unix_secs,
                    );
                    merge_optional_max(
                        &mut entry.usage_created_at_unix_secs,
                        row.usage_created_at_unix_secs,
                    );
                }
                USAGE_COUNTER_KIND_MODEL => {
                    let entry = aggregates.models.entry(row.target_id.clone()).or_default();
                    entry.request_count += row.request_count_delta;
                }
                USAGE_COUNTER_KIND_PROVIDER_MONTHLY => {
                    let entry = aggregates
                        .provider_monthly
                        .entry(row.target_id.clone())
                        .or_default();
                    *entry += row.total_cost_usd_delta;
                }
                USAGE_COUNTER_KIND_PROXY_NODE => {
                    let Some(tunnel_generation) = row
                        .target_tunnel_generation
                        .as_deref()
                        .map(str::trim)
                        .filter(|value| !value.is_empty())
                        .map(ToOwned::to_owned)
                    else {
                        // Legacy rows without a generation fence are retired
                        // without applying them to a reused node id.
                        continue;
                    };
                    let aggregate_key = (row.target_id.clone(), tunnel_generation.clone());
                    let entry = aggregates.proxy_nodes.entry(aggregate_key).or_insert(
                        ProxyNodeCounterDelta {
                            node_id: row.target_id.clone(),
                            expected_tunnel_generation: Some(tunnel_generation),
                            total_requests_delta: 0,
                            failed_requests_delta: 0,
                            dns_failures_delta: 0,
                            stream_errors_delta: 0,
                        },
                    );
                    entry.total_requests_delta += row.total_requests_delta;
                    entry.failed_requests_delta += row.error_count_delta;
                    entry.dns_failures_delta += row.dns_failures_delta;
                    entry.stream_errors_delta += row.stream_errors_delta;
                }
                USAGE_COUNTER_KIND_MANAGEMENT_TOKEN => {
                    let entry = aggregates
                        .management_tokens
                        .entry(row.target_id.clone())
                        .or_insert(ManagementTokenCounterDelta {
                            token_id: row.target_id.clone(),
                            usage_count_delta: 0,
                            last_used_at_unix_secs: None,
                            last_used_ip: None,
                        });
                    entry.usage_count_delta += row.request_count_delta;
                    merge_latest_optional_timestamp_with_value(
                        &mut entry.last_used_at_unix_secs,
                        &mut entry.last_used_ip,
                        row.last_used_at_unix_secs,
                        row.last_used_ip.clone(),
                    );
                }
                USAGE_COUNTER_KIND_API_KEY_LAST_USED => {
                    let Some(last_used_at_unix_secs) = row.last_used_at_unix_secs else {
                        continue;
                    };
                    let entry = aggregates
                        .api_key_last_used
                        .entry(row.target_id.clone())
                        .or_insert(ApiKeyLastUsedDelta {
                            api_key_id: row.target_id.clone(),
                            last_used_at_unix_secs,
                        });
                    if last_used_at_unix_secs > entry.last_used_at_unix_secs {
                        entry.last_used_at_unix_secs = last_used_at_unix_secs;
                    }
                }
                other => {
                    return Err(DataLayerError::UnexpectedValue(format!(
                        "unknown usage counter delta kind: {other}"
                    )));
                }
            }
        }
        Ok(aggregates)
    }
}

fn merge_optional_max(target: &mut Option<u64>, value: Option<u64>) {
    if let Some(value) = value {
        if target.is_none_or(|current| value > current) {
            *target = Some(value);
        }
    }
}

fn merge_latest_optional_timestamp_with_value(
    target_timestamp: &mut Option<u64>,
    target_value: &mut Option<String>,
    timestamp: Option<u64>,
    value: Option<String>,
) {
    let Some(timestamp) = timestamp else {
        return;
    };
    if target_timestamp.is_none_or(|current| timestamp >= current) {
        *target_timestamp = Some(timestamp);
        if value
            .as_deref()
            .map(str::trim)
            .is_some_and(|v| !v.is_empty())
        {
            *target_value = value;
        }
    }
}
