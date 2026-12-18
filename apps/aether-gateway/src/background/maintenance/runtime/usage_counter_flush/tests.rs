use std::sync::{Mutex, OnceLock};
use std::time::Duration;

use super::{
    UsageCounterFlushRuntimeMetrics, UsageCounterFlushSummary, UsageCounterFlushWorkerConfig,
    USAGE_COUNTER_DELTA_CLEANUP_BATCH_SIZE_ENV, USAGE_COUNTER_DELTA_CLEANUP_INTERVAL_MS_ENV,
    USAGE_COUNTER_DELTA_RETENTION_SECS_ENV, USAGE_COUNTER_FLUSH_BATCH_SIZE_ENV,
    USAGE_COUNTER_FLUSH_CATCH_UP_BURST_LIMIT_ENV, USAGE_COUNTER_FLUSH_INTERVAL_MS_ENV,
};

const CONFIG_ENV_KEYS: &[&str] = &[
    USAGE_COUNTER_FLUSH_INTERVAL_MS_ENV,
    USAGE_COUNTER_FLUSH_BATCH_SIZE_ENV,
    USAGE_COUNTER_FLUSH_CATCH_UP_BURST_LIMIT_ENV,
    USAGE_COUNTER_DELTA_CLEANUP_INTERVAL_MS_ENV,
    USAGE_COUNTER_DELTA_CLEANUP_BATCH_SIZE_ENV,
    USAGE_COUNTER_DELTA_RETENTION_SECS_ENV,
];

fn env_lock() -> &'static Mutex<()> {
    static LOCK: OnceLock<Mutex<()>> = OnceLock::new();
    LOCK.get_or_init(|| Mutex::new(()))
}

struct EnvVarGuard {
    values: Vec<(&'static str, Option<String>)>,
}

impl EnvVarGuard {
    fn new(keys: &[&'static str]) -> Self {
        let values = keys
            .iter()
            .map(|key| (*key, std::env::var(key).ok()))
            .collect();
        Self { values }
    }
}

impl Drop for EnvVarGuard {
    fn drop(&mut self) {
        for (key, value) in &self.values {
            match value {
                Some(value) => std::env::set_var(key, value),
                None => std::env::remove_var(key),
            }
        }
    }
}

fn sample_value(samples: &[aether_runtime_base::MetricSample], name: &str) -> u64 {
    samples
        .iter()
        .find(|sample| sample.name == name)
        .map(|sample| sample.value)
        .expect("sample should exist")
}

fn target_value(samples: &[aether_runtime_base::MetricSample], kind: &str) -> u64 {
    samples
        .iter()
        .find(|sample| {
            sample.name == "usage_counter_outbox_flush_targets_total"
                && sample
                    .labels
                    .iter()
                    .any(|label| label.key == "kind" && label.value == kind)
        })
        .map(|sample| sample.value)
        .expect("target sample should exist")
}

#[test]
fn usage_counter_flush_worker_config_reads_env() {
    let _lock = env_lock().lock().expect("env lock should not be poisoned");
    let _guard = EnvVarGuard::new(CONFIG_ENV_KEYS);
    std::env::set_var(USAGE_COUNTER_FLUSH_INTERVAL_MS_ENV, "100");
    std::env::set_var(USAGE_COUNTER_FLUSH_BATCH_SIZE_ENV, "2000");
    std::env::set_var(USAGE_COUNTER_FLUSH_CATCH_UP_BURST_LIMIT_ENV, "50");
    std::env::set_var(USAGE_COUNTER_DELTA_CLEANUP_INTERVAL_MS_ENV, "250");
    std::env::set_var(USAGE_COUNTER_DELTA_CLEANUP_BATCH_SIZE_ENV, "7000");
    std::env::set_var(USAGE_COUNTER_DELTA_RETENTION_SECS_ENV, "0");

    let config = UsageCounterFlushWorkerConfig::from_env();

    assert_eq!(config.flush_interval, Duration::from_millis(100));
    assert_eq!(config.flush_batch_size, 2000);
    assert_eq!(config.flush_catch_up_burst_limit, 50);
    assert_eq!(config.cleanup_interval, Duration::from_millis(250));
    assert_eq!(config.cleanup_batch_size, 7000);
    assert_eq!(config.delta_retention_secs, 0);
}

#[test]
fn usage_counter_flush_worker_config_normalizes_zero_values() {
    let _lock = env_lock().lock().expect("env lock should not be poisoned");
    let _guard = EnvVarGuard::new(CONFIG_ENV_KEYS);
    for key in CONFIG_ENV_KEYS {
        std::env::set_var(key, "0");
    }

    let config = UsageCounterFlushWorkerConfig::from_env();

    assert_eq!(config.flush_interval, Duration::from_millis(1));
    assert_eq!(config.flush_batch_size, 1);
    assert_eq!(config.flush_catch_up_burst_limit, 1);
    assert_eq!(config.cleanup_interval, Duration::from_millis(1));
    assert_eq!(config.cleanup_batch_size, 1);
    assert_eq!(config.delta_retention_secs, 0);
}

#[test]
fn usage_counter_flush_runtime_metrics_record_success_and_failures() {
    let metrics = UsageCounterFlushRuntimeMetrics::default();

    metrics.record_flush_success(&UsageCounterFlushSummary {
        rows_claimed: 3,
        api_key_targets: 1,
        provider_api_key_targets: 2,
        model_targets: 3,
        provider_monthly_targets: 4,
        proxy_node_targets: 5,
        management_token_targets: 6,
        api_key_last_used_targets: 7,
    });
    metrics.record_flush_success(&UsageCounterFlushSummary::default());
    metrics.record_flush_failed();
    metrics.record_flush_deferred();
    metrics.record_cleanup_success(11);
    metrics.record_cleanup_failed();
    metrics.record_cleanup_deferred();

    let samples = metrics.metric_samples();
    assert_eq!(
        sample_value(&samples, "usage_counter_outbox_flush_batches_total"),
        1
    );
    assert_eq!(
        sample_value(&samples, "usage_counter_outbox_flush_empty_batches_total"),
        1
    );
    assert_eq!(
        sample_value(&samples, "usage_counter_outbox_flush_rows_claimed_total"),
        3
    );
    assert_eq!(
        sample_value(&samples, "usage_counter_outbox_flush_failed_batches_total"),
        1
    );
    assert_eq!(
        sample_value(&samples, "usage_counter_outbox_flush_deferred_total"),
        1
    );
    assert_eq!(
        sample_value(&samples, "usage_counter_outbox_cleanup_batches_total"),
        1
    );
    assert_eq!(
        sample_value(&samples, "usage_counter_outbox_cleanup_rows_total"),
        11
    );
    assert_eq!(
        sample_value(
            &samples,
            "usage_counter_outbox_cleanup_failed_batches_total"
        ),
        1
    );
    assert_eq!(
        sample_value(&samples, "usage_counter_outbox_cleanup_deferred_total"),
        1
    );
    assert_eq!(target_value(&samples, "api_key"), 1);
    assert_eq!(target_value(&samples, "provider_api_key"), 2);
    assert_eq!(target_value(&samples, "model"), 3);
    assert_eq!(target_value(&samples, "provider_monthly"), 4);
    assert_eq!(target_value(&samples, "proxy_node"), 5);
    assert_eq!(target_value(&samples, "management_token"), 6);
    assert_eq!(target_value(&samples, "api_key_last_used"), 7);
}
