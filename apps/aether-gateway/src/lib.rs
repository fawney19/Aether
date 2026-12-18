#![recursion_limit = "256"]
#![allow(
    dead_code,
    unused_assignments,
    unused_imports,
    unused_mut,
    unused_variables,
    clippy::bool_assert_comparison,
    clippy::collapsible_if,
    clippy::empty_line_after_outer_attr,
    clippy::field_reassign_with_default,
    clippy::if_same_then_else,
    clippy::large_enum_variant,
    clippy::manual_div_ceil,
    clippy::manual_find,
    clippy::match_like_matches_macro,
    clippy::needless_as_bytes,
    clippy::needless_lifetimes,
    clippy::nonminimal_bool,
    clippy::question_mark,
    clippy::redundant_closure,
    clippy::result_large_err,
    clippy::too_many_arguments,
    clippy::type_complexity,
    clippy::useless_concat
)]

mod admission;
mod api;
mod background;
mod data;
mod dispatch;
mod error;
mod execution;
mod identity;
mod infrastructure;
mod observability;
mod privacy;
mod providers;
mod state;
mod usage;
mod wallet;

#[cfg(feature = "testkit")]
pub mod testkit;
#[cfg(test)]
mod tests;

pub use crate::providers::cli_client_profile::ClientProfileSyncGuard;
pub(crate) use aether_provider_transport as provider_transport;

pub use crate::admission::rate_limit::FrontdoorUserRpmConfig;
pub(crate) use crate::admission::rate_limit::FrontdoorUserRpmOutcome;
pub use crate::api::frontdoor_loop_guard::set_gateway_frontdoor_app_port;
pub use crate::api::middleware::strip_cf_headers_middleware;
pub use crate::api::router::{
    attach_static_frontend, build_router, build_router_with_state, serve_tcp,
};
pub use crate::background::async_task::VideoTaskTruthSourceMode;
pub use crate::data::GatewayDataConfig;
pub(crate) use crate::error::GatewayError;
pub(crate) use crate::execution::runtime::{
    append_execution_contract_fields_to_value, append_local_failover_policy_to_value,
    MAX_ERROR_BODY_BYTES, MAX_STREAM_PREFETCH_FRAMES,
};
pub use crate::execution::runtime::{
    build_execution_runtime_router, build_execution_runtime_router_with_request_concurrency_limit,
    build_execution_runtime_router_with_request_gates,
    prewarm_direct_h2c_sender_cache_from_env_for_startup, serve_execution_runtime_tcp,
    serve_execution_runtime_unix,
};
pub use crate::execution::serving::api::{codex_client_originator, codex_client_user_agent};
pub(crate) use crate::execution::serving::api::{
    AiControlPlanRequest, EXECUTION_RUNTIME_STREAM_DECISION_ACTION,
    EXECUTION_RUNTIME_SYNC_DECISION_ACTION, GEMINI_FILES_DOWNLOAD_PLAN_KIND,
    OPENAI_VIDEO_CONTENT_PLAN_KIND,
};
pub(crate) use crate::execution::serving::{
    AiExecutionDecision, AiExecutionPlanPayload, AiStreamAttempt, AiSyncAttempt,
};
pub use crate::infrastructure::backup::{
    apply_restored_backup, restore_backup_json, BackupApplyError, BackupDecryptionKey,
    BackupRestoreError, BackupRestoreLimits, BackupRestoreScope, RestoredBackupJson,
    DEFAULT_BACKUP_MAX_ENCRYPTED_BYTES, DEFAULT_BACKUP_MAX_JSON_BYTES,
};
pub use crate::infrastructure::tunnel::{
    build_tunnel_runtime_router_with_state, tunnel_protocol, TunnelConnConfig,
    TunnelControlPlaneClient, TunnelRuntimeState,
};
pub(crate) use crate::observability::fallback_metrics::{
    GatewayFallbackMetricKind, GatewayFallbackReason,
};
pub(crate) use crate::state::{
    AdminBillingCollectorRecord, AdminBillingCollectorWriteInput, AdminBillingRuleRecord,
    AdminBillingRuleWriteInput, AdminWalletMutationOutcome, AdminWalletPaymentOrderRecord,
    AdminWalletRefundRecord, AdminWalletTransactionRecord, GatewayAdminPaymentCallbackView,
    GatewayUserPreferenceView, GatewayUserSessionView, LocalExecutionRuntimeMissDiagnostic,
    LocalMutationOutcome, LocalProviderDeleteTaskState,
};
pub use crate::state::{AppState, FrontdoorCorsConfig};

pub use crate::usage::UsageRuntimeConfig;
#[cfg(feature = "testkit")]
pub use testkit::{configure_test_tunnel_runtime_auth, configure_test_tunnel_security};
