use std::collections::BTreeMap;
use std::future::Future;
use std::sync::{Arc, Mutex};
use std::time::Instant;

use aether_data_runtime::DatabasePoolSummary;
use serde_json::{Map, Value};

tokio::task_local! {
    static REQUEST_DIAGNOSTICS: Arc<RequestDiagnostics>;
}

#[derive(Debug, Default)]
pub(crate) struct RequestDiagnostics {
    inner: Mutex<RequestDiagnosticsInner>,
}

#[derive(Debug, Default)]
struct RequestDiagnosticsInner {
    request_accepted_at: Option<Instant>,
    db_operations: BTreeMap<&'static str, DbOperationTiming>,
    db_pool: Option<DbPoolObservation>,
}

#[derive(Debug, Clone, Copy, Default)]
struct DbOperationTiming {
    count: u64,
    sum_ms: u64,
    max_ms: u64,
}

#[derive(Debug, Clone, Copy)]
struct DbPoolObservation {
    max_checked_out: u64,
    max_pool_size: u64,
    min_idle: u64,
    max_connections: u64,
    max_usage_rate_x100: u64,
}

impl RequestDiagnostics {
    fn record_request_accepted_at(&self, accepted_at: Instant) {
        let Ok(mut inner) = self.inner.lock() else {
            return;
        };
        inner.request_accepted_at = Some(accepted_at);
    }

    pub(crate) fn request_accepted_at(&self) -> Option<Instant> {
        let Ok(inner) = self.inner.lock() else {
            return None;
        };
        inner.request_accepted_at
    }

    pub(crate) fn request_accepted_elapsed_ms(&self) -> Option<u64> {
        self.request_accepted_at()
            .map(|accepted_at| accepted_at.elapsed().as_millis().min(u128::from(u64::MAX)) as u64)
    }

    fn request_elapsed_ms_at(&self, observed_at: Instant) -> Option<u64> {
        self.request_accepted_at().map(|accepted_at| {
            observed_at
                .saturating_duration_since(accepted_at)
                .as_millis()
                .min(u128::from(u64::MAX)) as u64
        })
    }

    fn record_db_timing_ms(&self, operation: &'static str, elapsed_ms: u64) {
        let Ok(mut inner) = self.inner.lock() else {
            return;
        };
        let timing = inner.db_operations.entry(operation).or_default();
        timing.count = timing.count.saturating_add(1);
        timing.sum_ms = timing.sum_ms.saturating_add(elapsed_ms);
        timing.max_ms = timing.max_ms.max(elapsed_ms);
    }

    fn record_db_pool_summary(&self, summary: DatabasePoolSummary) {
        let observation = DbPoolObservation {
            max_checked_out: summary.checked_out as u64,
            max_pool_size: summary.pool_size as u64,
            min_idle: summary.idle as u64,
            max_connections: u64::from(summary.max_connections),
            max_usage_rate_x100: (summary.usage_rate * 100.0).max(0.0).round() as u64,
        };
        let Ok(mut inner) = self.inner.lock() else {
            return;
        };
        inner.db_pool = Some(match inner.db_pool {
            Some(existing) => DbPoolObservation {
                max_checked_out: existing.max_checked_out.max(observation.max_checked_out),
                max_pool_size: existing.max_pool_size.max(observation.max_pool_size),
                min_idle: existing.min_idle.min(observation.min_idle),
                max_connections: existing.max_connections.max(observation.max_connections),
                max_usage_rate_x100: existing
                    .max_usage_rate_x100
                    .max(observation.max_usage_rate_x100),
            },
            None => observation,
        });
    }

    pub(crate) fn db_timings_metadata(&self) -> Option<Value> {
        let Ok(inner) = self.inner.lock() else {
            return None;
        };
        if inner.db_operations.is_empty() && inner.db_pool.is_none() {
            return None;
        }

        let mut total_count = 0_u64;
        let mut query_total_ms = 0_u64;
        let mut query_max_ms = 0_u64;
        let mut operations = Map::new();
        for (operation, timing) in &inner.db_operations {
            total_count = total_count.saturating_add(timing.count);
            query_total_ms = query_total_ms.saturating_add(timing.sum_ms);
            query_max_ms = query_max_ms.max(timing.max_ms);
            operations.insert(
                (*operation).to_string(),
                Value::Object(Map::from_iter([
                    ("count".to_string(), Value::from(timing.count)),
                    ("sum".to_string(), Value::from(timing.sum_ms)),
                    ("max".to_string(), Value::from(timing.max_ms)),
                ])),
            );
        }

        let mut metadata = Map::new();
        if !operations.is_empty() {
            metadata.insert("query_count".to_string(), Value::from(total_count));
            metadata.insert("query_total".to_string(), Value::from(query_total_ms));
            metadata.insert("query_max".to_string(), Value::from(query_max_ms));
            metadata.insert("operations".to_string(), Value::Object(operations));
        }
        if let Some(pool) = inner.db_pool {
            metadata.insert(
                "pool".to_string(),
                Value::Object(Map::from_iter([
                    (
                        "max_checked_out".to_string(),
                        Value::from(pool.max_checked_out),
                    ),
                    ("max_pool_size".to_string(), Value::from(pool.max_pool_size)),
                    ("min_idle".to_string(), Value::from(pool.min_idle)),
                    (
                        "max_connections".to_string(),
                        Value::from(pool.max_connections),
                    ),
                    (
                        "max_usage_rate".to_string(),
                        Value::from(pool.max_usage_rate_x100 as f64 / 100.0),
                    ),
                ])),
            );
        }

        Some(Value::Object(metadata))
    }
}

pub(crate) async fn scope_request_diagnostics<F>(future: F) -> F::Output
where
    F: Future,
{
    scope_request_diagnostics_with(Some(Arc::new(RequestDiagnostics::default())), future).await
}

pub(crate) async fn scope_request_diagnostics_with<F>(
    diagnostics: Option<Arc<RequestDiagnostics>>,
    future: F,
) -> F::Output
where
    F: Future,
{
    match diagnostics {
        Some(diagnostics) => REQUEST_DIAGNOSTICS.scope(diagnostics, future).await,
        None => future.await,
    }
}

pub(crate) fn current_request_diagnostics() -> Option<Arc<RequestDiagnostics>> {
    REQUEST_DIAGNOSTICS.try_with(Arc::clone).ok()
}

pub(crate) fn record_request_accepted_at(accepted_at: Instant) {
    if let Some(diagnostics) = current_request_diagnostics() {
        diagnostics.record_request_accepted_at(accepted_at);
    }
}

pub(crate) async fn observe_db_operation<F>(
    operation: &'static str,
    pool_summary: Option<DatabasePoolSummary>,
    future: F,
) -> F::Output
where
    F: Future,
{
    if let Some(summary) = pool_summary {
        record_db_pool_summary(summary);
    }
    let started_at = Instant::now();
    let output = future.await;
    record_db_timing_ms(operation, started_at.elapsed().as_millis() as u64);
    output
}

pub(crate) fn record_db_timing_ms(operation: &'static str, elapsed_ms: u64) {
    if let Some(diagnostics) = current_request_diagnostics() {
        diagnostics.record_db_timing_ms(operation, elapsed_ms);
    }
}

pub(crate) fn record_db_pool_summary(summary: DatabasePoolSummary) {
    if let Some(diagnostics) = current_request_diagnostics() {
        diagnostics.record_db_pool_summary(summary);
    }
}

pub(crate) fn attach_request_diagnostics_to_report_context(
    report_context: Option<Value>,
    diagnostics: Option<&Arc<RequestDiagnostics>>,
) -> Option<Value> {
    let db_timings_ms = diagnostics.and_then(|diagnostics| diagnostics.db_timings_metadata());
    let end_to_end_time_ms =
        diagnostics.and_then(|diagnostics| diagnostics.request_accepted_elapsed_ms());
    if db_timings_ms.is_none() && end_to_end_time_ms.is_none() {
        return report_context;
    }

    let mut object = match report_context {
        Some(Value::Object(object)) => object,
        Some(other) => Map::from_iter([("seed".to_string(), other)]),
        None => Map::new(),
    };
    if let Some(db_timings_ms) = db_timings_ms {
        object.insert("db_timings_ms".to_string(), db_timings_ms);
    }
    if let Some(end_to_end_time_ms) = end_to_end_time_ms {
        object.insert(
            "end_to_end_time_ms".to_string(),
            Value::from(end_to_end_time_ms),
        );
    }
    Some(Value::Object(object))
}

pub(crate) fn attach_request_diagnostics_and_candidate_timing_to_report_context(
    report_context: Option<Value>,
    diagnostics: Option<&Arc<RequestDiagnostics>>,
    candidate_elapsed_ms: Option<u64>,
    candidate_ttfb_ms: Option<u64>,
) -> Option<Value> {
    let end_to_end_time_ms =
        diagnostics.and_then(|diagnostics| diagnostics.request_accepted_elapsed_ms());
    let mut report_context =
        attach_request_diagnostics_to_report_context(report_context, diagnostics);
    let Some(end_to_end_first_byte_time_ms) =
        end_to_end_first_byte_time_ms(end_to_end_time_ms, candidate_elapsed_ms, candidate_ttfb_ms)
    else {
        return report_context;
    };

    let object = report_context
        .get_or_insert_with(|| Value::Object(Map::new()))
        .as_object_mut()?;
    object.insert(
        "end_to_end_first_byte_time_ms".to_string(),
        Value::from(end_to_end_first_byte_time_ms),
    );
    report_context
}

pub(crate) fn attach_request_diagnostics_and_candidate_start_timing_to_report_context(
    report_context: Option<Value>,
    diagnostics: Option<&Arc<RequestDiagnostics>>,
    candidate_started_at: Option<Instant>,
    candidate_ttfb_ms: Option<u64>,
) -> Option<Value> {
    let end_to_end_time_ms =
        diagnostics.and_then(|diagnostics| diagnostics.request_accepted_elapsed_ms());
    let candidate_started_elapsed_ms = diagnostics
        .zip(candidate_started_at)
        .and_then(|(diagnostics, started_at)| diagnostics.request_elapsed_ms_at(started_at));
    let mut report_context =
        attach_request_diagnostics_to_report_context(report_context, diagnostics);
    let Some(end_to_end_first_byte_time_ms) = end_to_end_first_byte_time_ms_from_candidate_start(
        end_to_end_time_ms,
        candidate_started_elapsed_ms,
        candidate_ttfb_ms,
    ) else {
        return report_context;
    };

    let object = report_context
        .get_or_insert_with(|| Value::Object(Map::new()))
        .as_object_mut()?;
    object.insert(
        "end_to_end_first_byte_time_ms".to_string(),
        Value::from(end_to_end_first_byte_time_ms),
    );
    report_context
}

pub(crate) fn attach_current_request_diagnostics_and_candidate_timing_to_report_context(
    report_context: Option<&Value>,
    candidate_elapsed_ms: Option<u64>,
    candidate_ttfb_ms: Option<u64>,
) -> Option<Value> {
    let diagnostics = current_request_diagnostics();
    attach_request_diagnostics_and_candidate_timing_to_report_context(
        report_context.cloned(),
        diagnostics.as_ref(),
        candidate_elapsed_ms,
        candidate_ttfb_ms,
    )
}

pub(crate) fn attach_current_request_diagnostics_and_candidate_start_timing_to_report_context(
    report_context: Option<&Value>,
    candidate_started_at: Instant,
    candidate_ttfb_ms: Option<u64>,
) -> Option<Value> {
    let diagnostics = current_request_diagnostics();
    attach_request_diagnostics_and_candidate_start_timing_to_report_context(
        report_context.cloned(),
        diagnostics.as_ref(),
        Some(candidate_started_at),
        candidate_ttfb_ms,
    )
}

fn end_to_end_first_byte_time_ms(
    end_to_end_time_ms: Option<u64>,
    candidate_elapsed_ms: Option<u64>,
    candidate_ttfb_ms: Option<u64>,
) -> Option<u64> {
    let end_to_end_time_ms = end_to_end_time_ms?;
    let candidate_elapsed_ms = candidate_elapsed_ms?;
    let candidate_ttfb_ms = candidate_ttfb_ms?;
    Some(
        end_to_end_time_ms
            .saturating_sub(candidate_elapsed_ms)
            .saturating_add(candidate_ttfb_ms)
            .min(end_to_end_time_ms),
    )
}

fn end_to_end_first_byte_time_ms_from_candidate_start(
    end_to_end_time_ms: Option<u64>,
    candidate_started_elapsed_ms: Option<u64>,
    candidate_ttfb_ms: Option<u64>,
) -> Option<u64> {
    let end_to_end_time_ms = end_to_end_time_ms?;
    let candidate_started_elapsed_ms = candidate_started_elapsed_ms?;
    let candidate_ttfb_ms = candidate_ttfb_ms?;
    Some(
        candidate_started_elapsed_ms
            .saturating_add(candidate_ttfb_ms)
            .min(end_to_end_time_ms),
    )
}

pub(crate) fn calibrate_candidate_first_byte_elapsed_ms(
    candidate_elapsed_at_result_ms: u64,
    execution_elapsed_ms: Option<u64>,
    execution_ttfb_ms: Option<u64>,
) -> Option<u64> {
    let execution_elapsed_ms = execution_elapsed_ms?;
    let execution_ttfb_ms = execution_ttfb_ms?;
    Some(
        candidate_elapsed_at_result_ms
            .saturating_sub(execution_elapsed_ms)
            .saturating_add(execution_ttfb_ms)
            .min(candidate_elapsed_at_result_ms),
    )
}

pub(crate) fn attach_current_request_diagnostics_to_report_context(
    report_context: Option<&Value>,
) -> Option<Value> {
    let diagnostics = current_request_diagnostics()?;
    attach_request_diagnostics_to_report_context(report_context.cloned(), Some(&diagnostics))
}

#[cfg(test)]
mod tests;
