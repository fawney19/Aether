use std::collections::BTreeMap;
use std::convert::Infallible;
use std::sync::{
    atomic::{AtomicBool, AtomicUsize, Ordering},
    Arc, Mutex,
};
use std::time::{Duration, Instant};

use super::super::capture_budget::StreamBodyCapture;
use super::super::error::read_next_frame;
use super::capture::{
    append_stream_capture_bytes, build_stream_body_capture, build_stream_body_capture_with_limit,
    stream_body_buffer_limit_for_record_level, BASIC_STREAM_BODY_ANALYSIS_LIMIT_BYTES,
};
use super::failures::build_stream_failure_report;
use super::finalization::{DirectPassthroughFinalizer, DirectPassthroughFinalizerCore};
use super::frame_reader::{
    activate_post_stop_frame_read_budget, decode_stream_data_chunk_with_limit,
    execution_stream_frame_codec, PostStopFrameReadBudget, PostStopLimitedStreamReader,
    POST_STOP_MAX_EMPTY_CHUNKS_PER_POLL,
};
use super::framed::{
    execute_stream_from_frame_stream, execute_stream_from_frame_stream_with_retry_scope,
    ANTHROPIC_POST_STOP_DRAIN_MAX_BYTES,
};
use super::inline_body::DirectPassthroughInlineBodyState;
use super::inspection::{
    ProviderStreamErrorInspection, PROVIDER_STREAM_ERROR_INSPECTION_MAX_BYTES,
};
use super::kiro_usage::{
    maybe_apply_kiro_prompt_cache_usage_to_stream_summary, seed_kiro_report_context_input_tokens,
    seed_kiro_report_context_prompt_cache_usage,
};
use super::observation::{
    ensure_stream_terminal_summary_for_missing_observed_finish, finalize_stream_usage_observer,
    merge_observed_stream_terminal_summary, merge_stream_terminal_summary,
    observe_stream_usage_bytes, stream_requires_observed_terminal_event,
    stream_terminal_summary_missing_observed_finish,
    stream_terminal_summary_missing_observed_finish_with_requirement,
    stream_terminal_summary_represents_failure_with_requirement, StreamUsageObservationBuffer,
};
use super::passthrough::{parse_direct_passthrough_mode, DirectPassthroughMode};
use super::prefetch::{
    prefetch_direct_stream_error_body, prefetched_openai_responses_body_has_output_boundary,
    select_direct_anthropic_prefetch_wait, should_limit_direct_finalize_prefetch,
    should_probe_success_failover_before_stream, should_skip_direct_finalize_prefetch,
};
use super::response::{
    encode_terminal_sse_error_event_for_plan, normalize_declared_stream_response_headers,
    resolve_provider_stream_error_status_code, should_normalize_declared_stream_response_headers,
    wrap_non_json_binary_stream_error_for_client,
};
use super::settlement::{
    build_stream_sync_payload, build_stream_usage_payload, record_sync_terminal_usage_with_handoff,
    record_sync_terminal_usage_with_handoff_after_spawn,
};
use super::sse::{
    build_sse_body_stream, client_format_allows_proxy_generated_sse_control_blocks,
    stream_chunk_contains_sse_done, SseControlBlockFilter, SSE_TERMINAL_DETECTOR_MAX_LINE_BYTES,
    SSE_TERMINAL_DETECTOR_MAX_RECORD_BYTES,
};
use super::upstream::execute_in_process_stream_with_oauth_retry;
use super::{execute_stream_attempt, ClientVisibleStreamCompletionTracker};
use crate::api::control::GatewayControlDecision;
use crate::execution::runtime::build_direct_execution_frame_stream;
use crate::execution::runtime::transport::direct_upstream_response_byte_stream;
use crate::execution::serving::api::{
    maybe_bridge_standard_sync_json_to_stream, maybe_build_stream_response_rewriter,
    StreamingStandardTerminalObserver, OPENAI_CHAT_STREAM_PLAN_KIND,
    OPENAI_RESPONSES_STREAM_PLAN_KIND,
};
use crate::infrastructure::tunnel::{tunnel_protocol, TunnelProxyConn};
use crate::observability::stage_metrics::RequestStageTrace;
use crate::AppState;
use crate::GEMINI_FILES_DOWNLOAD_PLAN_KIND;
use aether_ai_serving::{AiAttemptExecutionOutcome, AiAttemptRetryScope};
use aether_contracts::tunnel_security::TUNNEL_SECURITY_NON_TLS_REQUIRED;
use aether_contracts::{
    ExecutionError, ExecutionErrorKind, ExecutionPhase, ExecutionPlan,
    ExecutionStreamTerminalSummary, ExecutionTelemetry, ExecutionTimeouts, RequestBody,
    StandardizedUsage, StreamFrame, StreamFramePayload, StreamFrameType,
};
use aether_crypto::{encrypt_python_fernet_plaintext, DEVELOPMENT_ENCRYPTION_KEY};
use aether_data_contracts::repository::candidates::{
    PublicHealthStatusCount, PublicHealthTimelineBucket, RequestCandidateReadRepository,
    RequestCandidateStatus, RequestCandidateWriteRepository, StoredRequestCandidate,
    UpsertRequestCandidateRecord,
};
use aether_data_contracts::repository::provider_catalog::{
    StoredProviderCatalogEndpoint, StoredProviderCatalogKey, StoredProviderCatalogProvider,
};
use aether_data_contracts::repository::settlement::{StoredUsageSettlement, UsageSettlementInput};
use aether_data_contracts::repository::usage::UsageReadRepository;
use aether_data_contracts::repository::usage::{
    StoredRequestUsageAudit, UpsertUsageRecord, UsageBodyCaptureState,
};
use aether_data_contracts::DataLayerError;
use aether_data_runtime::repository::candidates::InMemoryRequestCandidateRepository;
use aether_data_runtime::repository::provider_catalog::InMemoryProviderCatalogReadRepository;
use aether_data_runtime::repository::proxy_nodes::{InMemoryProxyNodeRepository, StoredProxyNode};
use aether_data_runtime::repository::usage::InMemoryUsageReadRepository;
use aether_usage_runtime::DEFAULT_USAGE_RESPONSE_BODY_CAPTURE_LIMIT_BYTES;
use aether_usage_runtime::{
    apply_usage_body_capture_policy_to_event, UsageBillingEventEnricher, UsageBodyCapturePolicy,
    UsageEvent, UsageEventData, UsageEventType, UsageRecordWriter, UsageRequestRecordLevel,
    UsageRuntimeAccess, UsageRuntimeConfig, UsageSettlementWriter,
};
use async_stream::stream;
use async_trait::async_trait;
use axum::body::{to_bytes, Body, Bytes};
use axum::extract::ws::Message;
use axum::extract::Request;
use axum::routing::any;
use axum::{
    http::header, http::HeaderValue, http::StatusCode, response::IntoResponse, Json, Router,
};
use base64::Engine as _;
use futures_util::StreamExt as _;
use serde_json::{json, Value};
use tokio::sync::{mpsc, watch, Notify};
mod anthropic;
mod capture;
mod completion;
mod failover;
mod frame_reader;
mod framed;
mod handoff;
mod identity;
mod kiro_usage;
mod precommit;
mod prefetch;
mod sse;
mod transport;
fn provider_catalog_stop_429_for_plan(
    plan: &ExecutionPlan,
) -> InMemoryProviderCatalogReadRepository {
    provider_catalog_for_plan(
        plan,
        Some(json!({
            "failover_rules": {
                "stop_status_codes": [429]
            }
        })),
    )
}

fn provider_catalog_for_plan(
    plan: &ExecutionPlan,
    provider_config: Option<Value>,
) -> InMemoryProviderCatalogReadRepository {
    let credential_state = AppState::new()
        .expect("credential state should build")
        .with_data_state_for_tests(
            crate::data::GatewayDataState::disabled()
                .with_encryption_key_for_tests(DEVELOPMENT_ENCRYPTION_KEY),
        );
    let encrypted_api_key = credential_state
        .seal_provider_catalog_key_api_key(&plan.provider_id, &plan.key_id, "plain-upstream-key")
        .expect("api key should encrypt");
    let provider_type = plan.provider_name.as_deref().unwrap_or("custom");
    let provider = StoredProviderCatalogProvider::new(
        plan.provider_id.clone(),
        plan.provider_id.clone(),
        Some("https://provider.example".to_string()),
        provider_type.to_string(),
    )
    .expect("provider should build")
    .with_transport_fields(
        true,
        false,
        false,
        None,
        Some(3),
        None,
        None,
        None,
        provider_config,
    );
    let endpoint = StoredProviderCatalogEndpoint::new(
        plan.endpoint_id.clone(),
        plan.provider_id.clone(),
        plan.provider_api_format.clone(),
        None,
        None,
        true,
    )
    .expect("endpoint should build")
    .with_transport_fields(
        "https://provider.example".to_string(),
        None,
        None,
        Some(2),
        None,
        None,
        None,
        None,
    )
    .expect("endpoint transport should build");
    let key = StoredProviderCatalogKey::new(
        plan.key_id.clone(),
        plan.provider_id.clone(),
        plan.key_id.clone(),
        "api_key".to_string(),
        None,
        true,
    )
    .expect("key should build")
    .with_transport_fields(
        Some(json!([plan.provider_api_format.clone()])),
        encrypted_api_key,
        None,
        None,
        Some(json!({ "openai:chat": 1 })),
        None,
        None,
        None,
        None,
    )
    .expect("key transport should build");

    InMemoryProviderCatalogReadRepository::seed(vec![provider], vec![endpoint], vec![key])
}

fn provider_catalog_for_stream_auth_plan(
    plan: &ExecutionPlan,
    provider_type: &str,
    auth_type: &str,
    auth_config: Option<Value>,
) -> InMemoryProviderCatalogReadRepository {
    let provider = StoredProviderCatalogProvider::new(
        plan.provider_id.clone(),
        plan.provider_id.clone(),
        Some("https://provider.example".to_string()),
        provider_type.to_string(),
    )
    .expect("provider should build");
    let endpoint = StoredProviderCatalogEndpoint::new(
        plan.endpoint_id.clone(),
        plan.provider_id.clone(),
        plan.provider_api_format.clone(),
        None,
        None,
        true,
    )
    .expect("endpoint should build")
    .with_transport_fields(
        plan.url.clone(),
        None,
        None,
        Some(2),
        None,
        None,
        None,
        None,
    )
    .expect("endpoint transport should build");
    let encrypted_auth_config = auth_config.map(|config| {
        encrypt_python_fernet_plaintext(DEVELOPMENT_ENCRYPTION_KEY, &config.to_string())
            .expect("auth config should encrypt")
    });
    let key = StoredProviderCatalogKey::new(
        plan.key_id.clone(),
        plan.provider_id.clone(),
        plan.key_id.clone(),
        auth_type.to_string(),
        None,
        true,
    )
    .expect("key should build")
    .with_transport_fields(
        Some(json!([plan.provider_api_format.clone()])),
        None,
        encrypted_auth_config,
        None,
        None,
        None,
        None,
        None,
        None,
    )
    .expect("key transport should build");

    InMemoryProviderCatalogReadRepository::seed(vec![provider], vec![endpoint], vec![key])
}

fn direct_stream_test_plan(request_id: &str, url: String) -> ExecutionPlan {
    ExecutionPlan {
        target: Default::default(),
        request_id: request_id.to_string(),
        candidate_id: Some(format!("candidate-{request_id}")),
        provider_name: Some("codex".to_string()),
        provider_id: format!("provider-{request_id}"),
        endpoint_id: format!("endpoint-{request_id}"),
        key_id: format!("key-{request_id}"),
        method: "POST".to_string(),
        url,
        headers: BTreeMap::from([
            ("content-type".to_string(), "application/json".to_string()),
            (
                "authorization".to_string(),
                "AgentAssertion stale-task".to_string(),
            ),
        ]),
        content_type: Some("application/json".to_string()),
        content_encoding: None,
        body: RequestBody::from_json(json!({"stream": true})),
        stream: true,
        client_api_format: "openai:responses".to_string(),
        provider_api_format: "openai:responses".to_string(),
        model_name: Some("gpt-5".to_string()),
        proxy: None,
        transport_profile: None,
        timeouts: Some(ExecutionTimeouts {
            connect_ms: Some(30_000),
            first_byte_ms: Some(30_000),
            ..ExecutionTimeouts::default()
        }),
    }
}

fn agent_identity_test_auth_config(task_id: &str) -> Value {
    json!({
        "provider_type": "codex",
        "auth_mode": "agentIdentity",
        "agent_runtime_id": "runtime-test",
        "agent_private_key": "MC4CAQAwBQYDK2VwBCIEIAcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcH",
        "task_id": task_id
    })
}

fn generic_oauth_test_auth_config(provider_type: &str) -> Value {
    json!({
        "provider_type": provider_type,
        "access_token": "stale-access-token",
        "refresh_token": "refresh-token",
        "expires_at": 4_102_444_800_u64
    })
}

async fn collect_direct_execution_body(
    mut execution: crate::execution::runtime::DirectUpstreamStreamExecution,
) -> Result<Vec<u8>, String> {
    let prefetched_body = std::mem::take(&mut execution.prefetched_body);
    let mut stream = direct_upstream_response_byte_stream(prefetched_body, execution.response);
    let mut body = Vec::new();
    while let Some(item) = stream.next().await {
        body.extend_from_slice(&item?);
    }
    Ok(body)
}

fn codex_cyber_policy_plan(request_id: &str) -> ExecutionPlan {
    ExecutionPlan {
        target: Default::default(),
        request_id: request_id.to_string(),
        candidate_id: Some(format!("candidate-{request_id}")),
        provider_name: Some("codex".to_string()),
        provider_id: format!("provider-{request_id}"),
        endpoint_id: format!("endpoint-{request_id}"),
        key_id: format!("key-{request_id}"),
        method: "POST".to_string(),
        url: "https://chatgpt.com/backend-api/codex/responses".to_string(),
        headers: BTreeMap::from([
            ("content-type".to_string(), "application/json".to_string()),
            ("accept".to_string(), "text/event-stream".to_string()),
        ]),
        content_type: Some("application/json".to_string()),
        content_encoding: None,
        body: RequestBody::from_json(json!({
            "model": "gpt-5.5",
            "input": [],
            "stream": true
        })),
        stream: true,
        client_api_format: "openai:responses".to_string(),
        provider_api_format: "openai:responses".to_string(),
        model_name: Some("gpt-5.5".to_string()),
        proxy: None,
        transport_profile: None,
        timeouts: None,
    }
}

fn native_anthropic_stream_plan(request_id: &str) -> ExecutionPlan {
    ExecutionPlan {
        target: Default::default(),
        request_id: request_id.to_string(),
        candidate_id: Some(format!("candidate-{request_id}")),
        provider_name: Some("custom".to_string()),
        provider_id: format!("provider-{request_id}"),
        endpoint_id: format!("endpoint-{request_id}"),
        key_id: format!("key-{request_id}"),
        method: "POST".to_string(),
        url: "https://api.anthropic.com/v1/messages".to_string(),
        headers: BTreeMap::from([
            ("content-type".to_string(), "application/json".to_string()),
            ("accept".to_string(), "text/event-stream".to_string()),
        ]),
        content_type: Some("application/json".to_string()),
        content_encoding: None,
        body: RequestBody::from_json(json!({
            "model": "claude-sonnet-4-6",
            "messages": [{"role": "user", "content": "hello"}],
            "max_tokens": 32,
            "stream": true
        })),
        stream: true,
        client_api_format: "claude:messages".to_string(),
        provider_api_format: "claude:messages".to_string(),
        model_name: Some("claude-sonnet-4-6".to_string()),
        proxy: None,
        transport_profile: None,
        timeouts: None,
    }
}

fn antigravity_gemini_stream_plan(request_id: &str) -> ExecutionPlan {
    ExecutionPlan {
        target: Default::default(),
        request_id: request_id.to_string(),
        candidate_id: Some(format!("candidate-{request_id}")),
        provider_name: Some("antigravity".to_string()),
        provider_id: format!("provider-{request_id}"),
        endpoint_id: format!("endpoint-{request_id}"),
        key_id: format!("key-{request_id}"),
        method: "POST".to_string(),
        url: "https://cloudcode-pa.googleapis.com/v1internal:streamGenerateContent".to_string(),
        headers: BTreeMap::from([
            ("content-type".to_string(), "application/json".to_string()),
            ("accept".to_string(), "text/event-stream".to_string()),
        ]),
        content_type: Some("application/json".to_string()),
        content_encoding: None,
        body: RequestBody::from_json(json!({
            "model": "gemini-3.7-flash-tiered",
            "contents": [{"role": "user", "parts": [{"text": "validate"}]}]
        })),
        stream: true,
        client_api_format: "openai:responses".to_string(),
        provider_api_format: "gemini:generate_content".to_string(),
        model_name: Some("gemini-3.7-flash-tiered".to_string()),
        proxy: None,
        transport_profile: None,
        timeouts: None,
    }
}

struct StreamDropFlag(Arc<AtomicBool>);

impl Drop for StreamDropFlag {
    fn drop(&mut self) {
        self.0.store(true, Ordering::SeqCst);
    }
}

fn direct_anthropic_test_finalizer(request_id: &str) -> DirectPassthroughFinalizer {
    let state = AppState::new().expect("app state should build");
    let plan = native_anthropic_stream_plan(request_id);
    let lifecycle_seed = aether_usage_runtime::build_lifecycle_usage_seed(&plan, None);
    DirectPassthroughFinalizer::new(DirectPassthroughFinalizerCore {
        state,
        trace_id: format!("trace-{request_id}"),
        report_kind: None,
        report_context: None,
        lifecycle_seed,
        direct_stream_finalize_kind: None,
        stream_started_at: Instant::now(),
        stage_trace: RequestStageTrace::from_env(),
        request_diagnostics: None,
        request_id_for_log: request_id.to_string(),
        candidate_id: plan.candidate_id.clone(),
        request_candidate_status_snapshot: None,
        deferred_request_candidate_status_record: None,
        candidate_started_unix_secs: crate::infrastructure::clock::current_unix_ms(),
        status_code: 200,
        headers: BTreeMap::from([("content-type".to_string(), "text/event-stream".to_string())]),
        stream_usage_report_context: None,
        stream_usage_observer: None,
        stream_usage_observer_buffered: StreamUsageObservationBuffer::new(
            DEFAULT_USAGE_RESPONSE_BODY_CAPTURE_LIMIT_BYTES,
        ),
        provider_error_inspection: ProviderStreamErrorInspection::default(),
        max_stream_body_buffer_bytes: DEFAULT_USAGE_RESPONSE_BODY_CAPTURE_LIMIT_BYTES,
        provider_buffered_body: StreamBodyCapture::default(),
        buffered_body: StreamBodyCapture::default(),
        provider_body_truncated: false,
        client_body_truncated: false,
        client_stream_completion_tracker: ClientVisibleStreamCompletionTracker::default(),
        requires_anthropic_message_stop: true,
        client_visible_stream_completed: false,
        usage_stream_telemetry: None,
        telemetry: None,
        provider_stream_bytes: 0,
        client_stream_bytes: 0,
        last_client_chunk_elapsed_ms: 0,
        pending_recorded: false,
        stream_started_recorded: false,
        terminal_failure: None,
        _provider_pool_in_flight_guard: None,
        _upstream_target_permit: None,
        plan,
    })
}

fn discard_direct_test_finalizer(state: &mut DirectPassthroughInlineBodyState) {
    if let Some(mut finalizer) = state.finalizer.take() {
        finalizer.core.take();
    }
}

fn direct_anthropic_inline_state(
    request_id: &str,
    items: Vec<Result<Bytes, String>>,
) -> DirectPassthroughInlineBodyState {
    DirectPassthroughInlineBodyState {
        finalizer: Some(direct_anthropic_test_finalizer(request_id)),
        upstream: Some(futures_util::stream::iter(items).boxed()),
        upstream_control_filter: Some(SseControlBlockFilter::default()),
        upstream_started_at: Instant::now(),
        stream_first_byte_timeout: None,
        stream_idle_timeout: None,
        observed_first_body_poll: false,
        observed_first_client_yield: false,
        upstream_done: false,
        control_filter_flushed: false,
        terminal_error_sent: false,
        finalized: false,
    }
}

fn test_decision() -> GatewayControlDecision {
    GatewayControlDecision::synthetic(
        "/v1/chat/completions",
        Some("ai_public".to_string()),
        Some("openai".to_string()),
        Some("chat".to_string()),
        Some("openai:chat".to_string()),
    )
    .with_execution_runtime_candidate(true)
}

fn test_state() -> AppState {
    AppState::new().expect("gateway state should build")
}

fn tunnel_proxy_snapshot(base_url: String) -> aether_contracts::ProxySnapshot {
    aether_contracts::ProxySnapshot {
        enabled: Some(true),
        mode: Some("tunnel".into()),
        node_id: Some("node-1".into()),
        label: Some("relay-node".into()),
        url: None,
        extra: Some(json!({"tunnel_base_url": base_url})),
    }
}

const LOCAL_TUNNEL_TEST_PSK: &str = "BwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwc=";
const LOCAL_TUNNEL_TEST_GENERATION: &str = "stream-test-generation-1";

fn authenticated_local_tunnel_test_state() -> AppState {
    let node = StoredProxyNode::new(
        "node-1".to_string(),
        "Node 1".to_string(),
        "127.0.0.1".to_string(),
        0,
        false,
        "online".to_string(),
        30,
        1,
        0,
        0,
        0,
        0,
        true,
        true,
        1,
    )
    .expect("tunnel node should build")
    .with_runtime_fields(
        None,
        None,
        None,
        None,
        Some(json!({
            "tunnel_security": {
                "mode": TUNNEL_SECURITY_NON_TLS_REQUIRED,
                "encryption_key": LOCAL_TUNNEL_TEST_PSK,
            }
        })),
        None,
        None,
        None,
        None,
        None,
        None,
    )
    .with_tunnel_generation(LOCAL_TUNNEL_TEST_GENERATION.to_string());
    let data = crate::data::GatewayDataState::with_proxy_node_repository_for_tests(Arc::new(
        InMemoryProxyNodeRepository::seed([node]),
    ))
    .with_encryption_key_for_tests(DEVELOPMENT_ENCRYPTION_KEY);
    AppState::new()
        .expect("app state should build")
        .with_data_state_for_tests(data)
}

async fn recv_tunnel_test_frame(
    proxy_rx: &mut aether_runtime_base::BoundedQueueReceiver<Message>,
    description: &str,
) -> Message {
    tokio::time::timeout(Duration::from_secs(5), proxy_rx.recv())
        .await
        .unwrap_or_else(|_| panic!("timed out waiting for {description}"))
        .unwrap_or_else(|| panic!("proxy channel closed before {description}"))
}

fn connect_json_frame(flags: u8, payload: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(5 + payload.len());
    out.push(flags);
    out.extend_from_slice(&(payload.len() as u32).to_be_bytes());
    out.extend_from_slice(payload);
    out
}

fn ndjson_frame(frame: StreamFrame) -> Bytes {
    let mut bytes = serde_json::to_vec(&frame).expect("stream frame should serialize");
    bytes.push(b'\n');
    Bytes::from(bytes)
}
