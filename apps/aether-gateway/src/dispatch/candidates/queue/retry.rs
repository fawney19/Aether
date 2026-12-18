use super::metrics::RequestCandidateQueueMetrics;
use super::RequestCandidateQueueLane;
use std::collections::hash_map::RandomState;
use std::hash::{BuildHasher, Hasher};
use std::sync::OnceLock;
use std::time::Duration;
use tokio::time::Instant;

const FAILED_FLUSH_RETRY_BASE_DELAY_MS: u64 = 100;
const FAILED_FLUSH_RETRY_MAX_DELAY_MS: u64 = 30_000;

#[derive(Debug, Clone, Copy)]
pub(super) struct RequestCandidateRetryState {
    pub(super) attempt: u32,
    pub(super) retry_not_before: Instant,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum RequestCandidateWriteErrorDisposition {
    Retry,
    IsolateRecord,
    DropBatch,
}

pub(super) fn request_candidate_write_error_disposition(
    error: &aether_data_contracts::DataLayerError,
) -> RequestCandidateWriteErrorDisposition {
    use aether_data_contracts::DataLayerError;

    match error {
        DataLayerError::InvalidConfiguration(_) => RequestCandidateWriteErrorDisposition::DropBatch,
        DataLayerError::InvalidInput(_) | DataLayerError::UnexpectedValue(_) => {
            RequestCandidateWriteErrorDisposition::IsolateRecord
        }
        DataLayerError::Postgres(message) | DataLayerError::Sql(message) => {
            database_error_disposition(message)
                .unwrap_or(RequestCandidateWriteErrorDisposition::Retry)
        }
        DataLayerError::Redis(_) | DataLayerError::TimedOut(_) => {
            RequestCandidateWriteErrorDisposition::Retry
        }
    }
}

fn database_error_disposition(message: &str) -> Option<RequestCandidateWriteErrorDisposition> {
    if let Some(code) = database_error_sqlstate(message) {
        if code.starts_with("21")
            || code.starts_with("22")
            || code.starts_with("23")
            || code.starts_with("44")
        {
            return Some(RequestCandidateWriteErrorDisposition::IsolateRecord);
        }
        if code.starts_with("0A")
            || code.starts_with("28")
            || code.starts_with("3D")
            || code.starts_with("3F")
            || code.starts_with("42")
        {
            return Some(RequestCandidateWriteErrorDisposition::DropBatch);
        }
    }
    (message.contains("unsupported Unicode escape sequence")
        || message.contains("\\u0000 cannot be converted to text")
        || message.contains("invalid byte sequence for encoding \"UTF8\": 0x00")
        || message.contains("violates foreign key constraint"))
    .then_some(RequestCandidateWriteErrorDisposition::IsolateRecord)
}

fn database_error_sqlstate(message: &str) -> Option<&str> {
    let suffix = message.strip_suffix(')')?;
    let (_, code) = suffix.rsplit_once("(SQLSTATE ")?;
    (code.len() == 5
        && code
            .bytes()
            .all(|byte| byte.is_ascii_uppercase() || byte.is_ascii_digit()))
    .then_some(code)
}

pub(super) fn request_candidate_write_error_kind(
    error: &aether_data_contracts::DataLayerError,
) -> &'static str {
    use aether_data_contracts::DataLayerError;

    match error {
        DataLayerError::InvalidConfiguration(_) => "invalid_configuration",
        DataLayerError::InvalidInput(_) => "invalid_input",
        DataLayerError::UnexpectedValue(_) => "unexpected_value",
        DataLayerError::Postgres(_) => "postgres",
        DataLayerError::Sql(_) => "sql",
        DataLayerError::Redis(_) => "redis",
        DataLayerError::TimedOut(_) => "timed_out",
    }
}

pub(super) fn request_candidate_write_error_sqlstate(
    error: &aether_data_contracts::DataLayerError,
) -> &str {
    use aether_data_contracts::DataLayerError;

    match error {
        DataLayerError::Postgres(message) | DataLayerError::Sql(message) => {
            database_error_sqlstate(message).unwrap_or("")
        }
        _ => "",
    }
}

pub(super) fn request_candidate_retry_delay(
    metrics: &RequestCandidateQueueMetrics,
    worker_index: usize,
    lane: RequestCandidateQueueLane,
) -> Duration {
    let mut states = metrics
        .retry_states
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let attempt = states
        .get(&(worker_index, lane))
        .map(|state| state.attempt)
        .unwrap_or_default()
        .saturating_add(1);
    let exponent = attempt.saturating_sub(1).min(16);
    let multiplier = 1_u64.checked_shl(exponent).unwrap_or(u64::MAX);
    let delay_ceiling = FAILED_FLUSH_RETRY_BASE_DELAY_MS
        .saturating_mul(multiplier)
        .min(FAILED_FLUSH_RETRY_MAX_DELAY_MS);
    let minimum_delay = delay_ceiling / 2;
    let jitter_window = delay_ceiling.saturating_sub(minimum_delay);
    let jitter_seed = request_candidate_retry_jitter_salt()
        ^ (worker_index as u64 + 1).wrapping_mul(0x9e37_79b9_7f4a_7c15)
        ^ u64::from(attempt)
        ^ (lane as u64).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    let delay = Duration::from_millis(
        minimum_delay.saturating_add(jitter_seed % jitter_window.saturating_add(1)),
    );
    states.insert(
        (worker_index, lane),
        RequestCandidateRetryState {
            attempt,
            retry_not_before: Instant::now() + delay,
        },
    );
    delay
}

pub(super) fn request_candidate_retry_is_ready(
    metrics: &RequestCandidateQueueMetrics,
    worker_index: usize,
    lane: RequestCandidateQueueLane,
) -> bool {
    metrics
        .retry_states
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&(worker_index, lane))
        .is_none_or(|state| Instant::now() >= state.retry_not_before)
}

pub(super) fn request_candidate_next_retry_deadline(
    metrics: &RequestCandidateQueueMetrics,
    worker_index: usize,
) -> Option<Instant> {
    metrics
        .retry_states
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .iter()
        .filter_map(|((state_worker_index, _), state)| {
            (*state_worker_index == worker_index).then_some(state.retry_not_before)
        })
        .min()
}

fn request_candidate_retry_jitter_salt() -> u64 {
    static SALT: OnceLock<u64> = OnceLock::new();
    *SALT.get_or_init(|| {
        let random_state = RandomState::new();
        let mut hasher = random_state.build_hasher();
        hasher.write_u32(std::process::id());
        hasher.finish()
    })
}

pub(super) fn reset_request_candidate_retry_delay(
    metrics: &RequestCandidateQueueMetrics,
    worker_index: usize,
    lane: RequestCandidateQueueLane,
) {
    metrics
        .retry_states
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .remove(&(worker_index, lane));
}
