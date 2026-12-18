//! Captured request facts, persisted values and policy helpers shared by billing and storage.
mod attribution;
mod billing_multiplier;
mod capture_memory;
mod compression;
mod metadata_policy;
mod policy;
mod types;

pub use attribution::*;
pub use billing_multiplier::*;
#[doc(hidden)]
pub use capture_memory::{
    mark_usage_capture_memory_omitted, usage_json_heap_estimate, UsageCaptureMemoryBudget,
    UsageCaptureRetention,
};
pub use compression::{read_decompressed_usage_json, MAX_DECOMPRESSED_USAGE_JSON_BYTES};
pub use metadata_policy::*;
pub use policy::*;
pub use types::{
    canonical_usage_body_ref_for, extract_provider_actual_service_tier_from_response,
    extract_provider_cache_ttl_minutes_from_metadata, extract_provider_reasoning_effort_from_body,
    extract_provider_response_model_from_bodies, extract_provider_service_tier_from_body,
    normalize_provider_response_model, normalize_provider_service_tier, parse_usage_body_ref,
    resolve_provider_cache_ttl_minutes, resolve_provider_service_tier_from_request_capture,
    usage_body_capture_is_authoritative, usage_body_ref, usage_request_metadata_client_family,
    ProviderApiKeyWindowUsageRequest, StoredProviderApiKeyUsageSummary,
    StoredProviderApiKeyWindowUsageSummary, StoredProviderUsageSummary, StoredProviderUsageWindow,
    StoredRequestUsageAudit, StoredUsageBodyPayload, UpsertUsageRecord, UsageBodyCaptureResult,
    UsageBodyCaptureState, UsageBodyCaptureStorage, UsageBodyField,
    CHAT_PII_REDACTION_METADATA_KEY, LIVE_SESSION_METADATA_KEY,
    PLAN_USAGE_RESERVATION_DEFERRED_METADATA_KEY, PROVIDER_ACTUAL_SERVICE_TIER_METADATA_KEY,
    PROVIDER_CACHE_TTL_MINUTES_METADATA_KEY, PROVIDER_REASONING_EFFORT_METADATA_KEY,
    PROVIDER_RESPONSE_MODEL_METADATA_KEY, PROVIDER_SERVICE_TIER_METADATA_KEY,
    REALTIME_SESSION_METADATA_KEY, REQUESTED_REASONING_EFFORT_METADATA_KEY,
    ROUTING_CANDIDATE_SKIP_REASON_METADATA_KEY, ROUTING_FAILURE_DIAGNOSTIC_METADATA_KEY,
    ROUTING_GROUP_BILLING_MULTIPLIER_METADATA_KEY, ROUTING_GROUP_ID_METADATA_KEY,
    ROUTING_GROUP_NAME_METADATA_KEY, USAGE_AVAILABLE_METADATA_KEY,
    USAGE_PRICING_AVAILABLE_METADATA_KEY, WEBSOCKET_MODE_METADATA_KEY,
    WEBSOCKET_TRANSPORT_METADATA_KEY,
};
