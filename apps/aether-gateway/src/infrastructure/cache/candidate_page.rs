use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, LazyLock};
use std::time::Duration;

use aether_ai_serving::AiCandidatePreselectionOutcome;
use aether_ai_serving::AiCandidateResolutionMode;
use aether_runtime_base::{MetricKind, MetricSample};
use aether_scheduling_routing::ResolvedRoutingPolicy;
use aether_scheduling_selection::{
    normalize_api_format, ClientSessionAffinity, SchedulerMinimalCandidateSelectionCandidate,
};
use serde_json::Value;
use sha2::Digest as _;

use crate::data::candidate_selection::RequestedModelCandidateRowsPage;
use crate::execution::serving::{
    EligibleLocalExecutionCandidate, GatewayAuthApiKeySnapshot, SkippedLocalExecutionCandidate,
};

const DEFAULT_CANDIDATE_PAGE_CACHE_TTL_MS: u64 = 250;
const MIN_CANDIDATE_PAGE_CACHE_TTL_MS: u64 = 50;
const MAX_CANDIDATE_PAGE_CACHE_TTL_MS: u64 = 1_000;
const CANDIDATE_PAGE_CACHE_TTL_ENV: &str = "AETHER_GATEWAY_CANDIDATE_PAGE_CACHE_TTL_MS";
const DEFAULT_CANDIDATE_PAGE_CACHE_STALE_TTL_MS: u64 = 300_000;
const MIN_CANDIDATE_PAGE_CACHE_STALE_TTL_MS: u64 = 1_000;
const MAX_CANDIDATE_PAGE_CACHE_STALE_TTL_MS: u64 = 3_600_000;
const CANDIDATE_PAGE_CACHE_STALE_TTL_ENV: &str = "AETHER_GATEWAY_CANDIDATE_PAGE_CACHE_STALE_TTL_MS";

pub(crate) type CandidatePageSnapshot = AiCandidatePreselectionOutcome<
    SchedulerMinimalCandidateSelectionCandidate,
    SkippedLocalExecutionCandidate,
>;

pub(crate) type CandidatePageCache =
    super::ValueCache<CandidatePageCacheKey, Arc<CandidatePageSnapshot>>;

pub(crate) type CandidateRowPageCache =
    super::ValueCache<CandidateRowPageCacheKey, Arc<RequestedModelCandidateRowsPage>>;

#[derive(Debug, Clone)]
pub(crate) struct CandidateResolvedPageSnapshot {
    pub(crate) candidates: Vec<EligibleLocalExecutionCandidate>,
    pub(crate) resolved_skipped: Vec<SkippedLocalExecutionCandidate>,
}

pub(crate) type CandidateResolvedPageCache =
    super::ValueCache<CandidateResolvedPageCacheKey, Arc<CandidateResolvedPageSnapshot>>;

static CANDIDATE_PAGE_CACHE_METRICS: LazyLock<CandidatePageCacheMetrics> =
    LazyLock::new(CandidatePageCacheMetrics::default);

#[derive(Debug, Default)]
struct CandidatePageCacheMetrics {
    hit_total: AtomicU64,
    load_total: AtomicU64,
    follower_wait_total: AtomicU64,
    miss_total: AtomicU64,
    none_total: AtomicU64,
    resolve_hit_total: AtomicU64,
    resolve_load_total: AtomicU64,
    resolve_follower_wait_total: AtomicU64,
    resolve_miss_total: AtomicU64,
    row_hit_total: AtomicU64,
    row_load_total: AtomicU64,
    row_follower_wait_total: AtomicU64,
    row_miss_total: AtomicU64,
    row_none_total: AtomicU64,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) struct CandidateRowPageCacheKey {
    api_format: String,
    kind: CandidateRowPageCacheKind,
    offset: u32,
    limit: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
enum CandidateRowPageCacheKind {
    RequestedModel {
        requested_model_name: String,
        requested_name: String,
        enable_model_directives: bool,
    },
    ApiFormatFallback {
        scan_epoch: u32,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) struct CandidatePageCacheKey {
    requested_model: String,
    request_operation: String,
    client_api_format: String,
    auth_identity: CandidatePageAuthIdentity,
    require_streaming: bool,
    required_capabilities_hash: String,
    routing_policy_hash: String,
    request_auth_channel: String,
    scheduler_affinity_epoch: u64,
    preselection_mode: &'static str,
    use_api_format_alias_match: bool,
    client_session_affinity_hash: String,
    model_directive_policy_hash: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
enum CandidatePageAuthIdentity {
    Standalone { api_key_id: String },
    UserApiKey { user_id: String, api_key_id: String },
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) struct CandidateResolvedPageCacheKey {
    page_key: CandidatePageCacheKey,
    resolution_mode: &'static str,
}

impl CandidateRowPageCacheKey {
    pub(crate) fn new(
        api_format: &str,
        requested_model_name: &str,
        requested_name: &str,
        offset: u32,
        limit: u32,
        enable_model_directives: bool,
    ) -> Self {
        Self {
            api_format: normalize_api_format(api_format),
            kind: CandidateRowPageCacheKind::RequestedModel {
                requested_model_name: normalize_text_key(requested_model_name),
                requested_name: normalize_text_key(requested_name),
                enable_model_directives,
            },
            offset,
            limit,
        }
    }

    pub(crate) fn for_api_format_fallback(
        api_format: &str,
        offset: u32,
        limit: u32,
        scan_epoch: u32,
    ) -> Self {
        Self {
            api_format: normalize_api_format(api_format),
            kind: CandidateRowPageCacheKind::ApiFormatFallback { scan_epoch },
            offset,
            limit,
        }
    }
}

impl CandidatePageCacheKey {
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn new(
        requested_model: &str,
        request_operation: Option<&str>,
        client_api_format: &str,
        require_streaming: bool,
        auth_snapshot: &GatewayAuthApiKeySnapshot,
        required_capabilities: Option<&Value>,
        routing_policy: Option<&ResolvedRoutingPolicy>,
        request_auth_channel: Option<&str>,
        scheduler_affinity_epoch: u64,
        preselection_mode: &'static str,
        use_api_format_alias_match: bool,
        client_session_affinity: Option<&ClientSessionAffinity>,
        model_directive_policy_hash: &str,
    ) -> Self {
        Self {
            requested_model: normalize_text_key(requested_model),
            request_operation: normalize_text_key(request_operation.unwrap_or_default()),
            client_api_format: normalize_api_format(client_api_format),
            auth_identity: CandidatePageAuthIdentity::from_auth_snapshot(auth_snapshot),
            require_streaming,
            required_capabilities_hash: stable_json_hash(required_capabilities),
            routing_policy_hash: stable_json_hash(routing_policy),
            request_auth_channel: normalize_text_key(request_auth_channel.unwrap_or_default()),
            scheduler_affinity_epoch,
            preselection_mode,
            use_api_format_alias_match,
            client_session_affinity_hash: client_session_affinity_key(client_session_affinity),
            model_directive_policy_hash: normalize_text_key(model_directive_policy_hash),
        }
    }
}

impl CandidateResolvedPageCacheKey {
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn new(
        requested_model: &str,
        request_operation: Option<&str>,
        client_api_format: &str,
        require_streaming: bool,
        auth_snapshot: &GatewayAuthApiKeySnapshot,
        required_capabilities: Option<&Value>,
        routing_policy: Option<&ResolvedRoutingPolicy>,
        request_auth_channel: Option<&str>,
        scheduler_affinity_epoch: u64,
        preselection_mode: &'static str,
        use_api_format_alias_match: bool,
        client_session_affinity: Option<&ClientSessionAffinity>,
        model_directive_policy_hash: &str,
        resolution_mode: AiCandidateResolutionMode,
    ) -> Self {
        Self {
            page_key: CandidatePageCacheKey::new(
                requested_model,
                request_operation,
                client_api_format,
                require_streaming,
                auth_snapshot,
                required_capabilities,
                routing_policy,
                request_auth_channel,
                scheduler_affinity_epoch,
                preselection_mode,
                use_api_format_alias_match,
                client_session_affinity,
                model_directive_policy_hash,
            ),
            resolution_mode: resolution_mode_name(resolution_mode),
        }
    }
}

impl CandidatePageAuthIdentity {
    fn from_auth_snapshot(auth_snapshot: &GatewayAuthApiKeySnapshot) -> Self {
        let api_key_id = normalize_text_key(&auth_snapshot.api_key_id);
        if auth_snapshot.api_key_is_standalone {
            Self::Standalone { api_key_id }
        } else {
            Self::UserApiKey {
                user_id: normalize_text_key(&auth_snapshot.user_id),
                api_key_id,
            }
        }
    }
}

pub(crate) fn candidate_page_cache_ttl_from_env() -> Duration {
    let ttl_ms = std::env::var(CANDIDATE_PAGE_CACHE_TTL_ENV)
        .ok()
        .and_then(|value| value.trim().parse::<u64>().ok())
        .filter(|value| *value > 0)
        .unwrap_or(DEFAULT_CANDIDATE_PAGE_CACHE_TTL_MS)
        .clamp(
            MIN_CANDIDATE_PAGE_CACHE_TTL_MS,
            MAX_CANDIDATE_PAGE_CACHE_TTL_MS,
        );
    Duration::from_millis(ttl_ms)
}

pub(crate) fn candidate_page_cache_stale_ttl(ttl: Duration) -> Duration {
    let stale_ttl_ms = std::env::var(CANDIDATE_PAGE_CACHE_STALE_TTL_ENV)
        .ok()
        .and_then(|value| value.trim().parse::<u64>().ok())
        .filter(|value| *value > 0)
        .unwrap_or(DEFAULT_CANDIDATE_PAGE_CACHE_STALE_TTL_MS)
        .clamp(
            MIN_CANDIDATE_PAGE_CACHE_STALE_TTL_MS,
            MAX_CANDIDATE_PAGE_CACHE_STALE_TTL_MS,
        );
    Duration::from_millis(stale_ttl_ms).max(ttl)
}

pub(crate) fn record_candidate_page_cache_hit() {
    CANDIDATE_PAGE_CACHE_METRICS
        .hit_total
        .fetch_add(1, Ordering::Relaxed);
}

pub(crate) fn record_candidate_page_cache_miss() {
    CANDIDATE_PAGE_CACHE_METRICS
        .miss_total
        .fetch_add(1, Ordering::Relaxed);
}

pub(crate) fn record_candidate_page_cache_load() {
    CANDIDATE_PAGE_CACHE_METRICS
        .load_total
        .fetch_add(1, Ordering::Relaxed);
}

pub(crate) fn record_candidate_page_cache_follower_wait() {
    CANDIDATE_PAGE_CACHE_METRICS
        .follower_wait_total
        .fetch_add(1, Ordering::Relaxed);
}

pub(crate) fn record_candidate_page_cache_none() {
    CANDIDATE_PAGE_CACHE_METRICS
        .none_total
        .fetch_add(1, Ordering::Relaxed);
}

pub(crate) fn record_candidate_page_resolve_cache_hit() {
    CANDIDATE_PAGE_CACHE_METRICS
        .resolve_hit_total
        .fetch_add(1, Ordering::Relaxed);
}

pub(crate) fn record_candidate_page_resolve_cache_miss() {
    CANDIDATE_PAGE_CACHE_METRICS
        .resolve_miss_total
        .fetch_add(1, Ordering::Relaxed);
}

pub(crate) fn record_candidate_page_resolve_cache_load() {
    CANDIDATE_PAGE_CACHE_METRICS
        .resolve_load_total
        .fetch_add(1, Ordering::Relaxed);
}

pub(crate) fn record_candidate_page_resolve_cache_follower_wait() {
    CANDIDATE_PAGE_CACHE_METRICS
        .resolve_follower_wait_total
        .fetch_add(1, Ordering::Relaxed);
}

pub(crate) fn record_candidate_row_page_cache_hit() {
    CANDIDATE_PAGE_CACHE_METRICS
        .row_hit_total
        .fetch_add(1, Ordering::Relaxed);
}

pub(crate) fn record_candidate_row_page_cache_miss() {
    CANDIDATE_PAGE_CACHE_METRICS
        .row_miss_total
        .fetch_add(1, Ordering::Relaxed);
}

pub(crate) fn record_candidate_row_page_cache_load() {
    CANDIDATE_PAGE_CACHE_METRICS
        .row_load_total
        .fetch_add(1, Ordering::Relaxed);
}

pub(crate) fn record_candidate_row_page_cache_follower_wait() {
    CANDIDATE_PAGE_CACHE_METRICS
        .row_follower_wait_total
        .fetch_add(1, Ordering::Relaxed);
}

pub(crate) fn record_candidate_row_page_cache_none() {
    CANDIDATE_PAGE_CACHE_METRICS
        .row_none_total
        .fetch_add(1, Ordering::Relaxed);
}

pub(crate) fn candidate_page_cache_metric_samples() -> Vec<MetricSample> {
    vec![
        MetricSample::new(
            "candidate_page_cache_hit_total",
            "Total candidate page cache hits.",
            MetricKind::Counter,
            CANDIDATE_PAGE_CACHE_METRICS
                .hit_total
                .load(Ordering::Relaxed),
        ),
        MetricSample::new(
            "candidate_page_cache_miss_total",
            "Total candidate page cache misses before singleflight registration.",
            MetricKind::Counter,
            CANDIDATE_PAGE_CACHE_METRICS
                .miss_total
                .load(Ordering::Relaxed),
        ),
        MetricSample::new(
            "candidate_page_cache_load_total",
            "Total candidate page cache loader executions.",
            MetricKind::Counter,
            CANDIDATE_PAGE_CACHE_METRICS
                .load_total
                .load(Ordering::Relaxed),
        ),
        MetricSample::new(
            "candidate_page_cache_follower_wait_total",
            "Total candidate page cache requests that waited for another loader.",
            MetricKind::Counter,
            CANDIDATE_PAGE_CACHE_METRICS
                .follower_wait_total
                .load(Ordering::Relaxed),
        ),
        MetricSample::new(
            "candidate_page_cache_none_total",
            "Total candidate page cache lookups that resolved to no page.",
            MetricKind::Counter,
            CANDIDATE_PAGE_CACHE_METRICS
                .none_total
                .load(Ordering::Relaxed),
        ),
        MetricSample::new(
            "candidate_page_resolve_cache_hit_total",
            "Total resolved candidate page cache hits.",
            MetricKind::Counter,
            CANDIDATE_PAGE_CACHE_METRICS
                .resolve_hit_total
                .load(Ordering::Relaxed),
        ),
        MetricSample::new(
            "candidate_page_resolve_cache_miss_total",
            "Total resolved candidate page cache misses before singleflight registration.",
            MetricKind::Counter,
            CANDIDATE_PAGE_CACHE_METRICS
                .resolve_miss_total
                .load(Ordering::Relaxed),
        ),
        MetricSample::new(
            "candidate_page_resolve_cache_load_total",
            "Total resolved candidate page cache loader executions.",
            MetricKind::Counter,
            CANDIDATE_PAGE_CACHE_METRICS
                .resolve_load_total
                .load(Ordering::Relaxed),
        ),
        MetricSample::new(
            "candidate_page_resolve_cache_follower_wait_total",
            "Total resolved candidate page cache requests that waited for another loader.",
            MetricKind::Counter,
            CANDIDATE_PAGE_CACHE_METRICS
                .resolve_follower_wait_total
                .load(Ordering::Relaxed),
        ),
        MetricSample::new(
            "candidate_row_page_cache_hit_total",
            "Total candidate DB row page cache hits.",
            MetricKind::Counter,
            CANDIDATE_PAGE_CACHE_METRICS
                .row_hit_total
                .load(Ordering::Relaxed),
        ),
        MetricSample::new(
            "candidate_row_page_cache_miss_total",
            "Total candidate DB row page cache misses before singleflight registration.",
            MetricKind::Counter,
            CANDIDATE_PAGE_CACHE_METRICS
                .row_miss_total
                .load(Ordering::Relaxed),
        ),
        MetricSample::new(
            "candidate_row_page_cache_load_total",
            "Total candidate DB row page cache loader executions.",
            MetricKind::Counter,
            CANDIDATE_PAGE_CACHE_METRICS
                .row_load_total
                .load(Ordering::Relaxed),
        ),
        MetricSample::new(
            "candidate_row_page_cache_follower_wait_total",
            "Total candidate DB row page cache requests that waited for another loader.",
            MetricKind::Counter,
            CANDIDATE_PAGE_CACHE_METRICS
                .row_follower_wait_total
                .load(Ordering::Relaxed),
        ),
        MetricSample::new(
            "candidate_row_page_cache_none_total",
            "Total candidate DB row page cache lookups that resolved to no rows.",
            MetricKind::Counter,
            CANDIDATE_PAGE_CACHE_METRICS
                .row_none_total
                .load(Ordering::Relaxed),
        ),
    ]
}

fn normalize_text_key(value: &str) -> String {
    value.trim().to_string()
}

fn client_session_affinity_key(affinity: Option<&ClientSessionAffinity>) -> String {
    let Some(affinity) = affinity else {
        return String::new();
    };
    let family = affinity
        .client_family
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_ascii_lowercase)
        .unwrap_or_default();
    let session = affinity
        .session_key
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(sha256_hex)
        .unwrap_or_default();
    format!("{family}:{session}")
}

fn stable_json_hash<T>(value: Option<&T>) -> String
where
    T: serde::Serialize,
{
    let Some(value) = value else {
        return String::new();
    };
    match serde_json::to_vec(value) {
        Ok(serialized) => sha256_hex(&serialized),
        Err(_) => {
            let mut hasher = DefaultHasher::new();
            std::any::type_name::<T>().hash(&mut hasher);
            format!("fallback:{:016x}", hasher.finish())
        }
    }
}

fn sha256_hex(value: impl AsRef<[u8]>) -> String {
    let digest = sha2::Sha256::digest(value.as_ref());
    digest.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn resolution_mode_name(mode: AiCandidateResolutionMode) -> &'static str {
    match mode {
        AiCandidateResolutionMode::Standard => "standard",
        AiCandidateResolutionMode::WithoutTransportPairGate => "without_transport_pair_gate",
    }
}

#[cfg(test)]
mod tests;
