//! Candidate planning and provider request shaping for Codex Live.
//!
//! Live has its own endpoint and permission surface. Candidate selection,
//! model aliases and transport policy are shared with the ordinary scheduler,
//! but Responses body normalization and its WebSocket state machine never see
//! a Live protocol frame.

use std::net::SocketAddr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use axum::http::header::{AUTHORIZATION, CONNECTION, CONTENT_TYPE, COOKIE, UPGRADE};
use axum::http::{HeaderMap, HeaderName, HeaderValue, Method};
use serde_json::json;
use sha2::{Digest, Sha256};
use url::{form_urlencoded, Url};

use crate::api::control::GatewayControlDecision;
use crate::api::headers::request_origin_from_headers_and_remote_addr;
use crate::execution::serving::transport::ProviderOutboundRequestContext;
use crate::execution::serving::{
    build_standard_stream_plan_from_decision,
    maybe_build_pinned_stream_local_same_format_provider_decision_payload, AiExecutionDecision,
    AiStreamAttempt, ResponsesWebSocketPinnedCandidate,
};
use crate::privacy::RedactionSessionSlot;
use crate::state::LocalExecutionRuntimeMissDiagnostic;
use crate::{AppState, GatewayError};

use super::protocol::{validate_model, LiveProtocolError, LiveRouteDialect};

pub(super) const LEGACY_LIVE_ALPHA_HEADER_VALUE: &str = "quicksilver=v2";
pub(super) const REALTIME_LIVE_ALPHA_HEADER_VALUE: &str = "quicksilver=v1";
const CHATGPT_ACCOUNT_ID_HEADER: &str = "chatgpt-account-id";
const CHATGPT_FEDRAMP_HEADER: &str = "x-openai-fedramp";
const CHATGPT_SESSION_ID_HEADER: &str = "x-session-id";
const OFFICIAL_CHATGPT_HOST: &str = "chatgpt.com";
const LIVE_ROUTING_FINGERPRINT_DOMAIN: &[u8] = b"aether-codex-live-routing-v1";
const MAX_LIVE_MODEL_BYTES: usize = 256;

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum LiveAuthMode {
    ApiKey,
    ChatGptOauth,
}

#[derive(Debug)]
pub(super) struct PlannedLiveCandidate {
    pub(super) execution: AiExecutionDecision,
    pub(super) pinned_candidate: ResponsesWebSocketPinnedCandidate,
    pub(super) provider_outbound_context: ProviderOutboundRequestContext,
    pub(super) client_model: String,
    pub(super) provider_model: String,
    pub(super) auth_mode: LiveAuthMode,
    /// Domain-separated digest of the stable upstream auth/account/origin
    /// identity. It deliberately excludes bearer tokens so an OAuth refresh
    /// does not invalidate an in-flight WebRTC call.
    pub(super) routing_fingerprint: String,
}

#[derive(Debug)]
pub(super) struct LiveCandidatePlanningOutcome {
    pub(super) candidate: Option<PlannedLiveCandidate>,
    pub(super) runtime_miss: Option<LocalExecutionRuntimeMissDiagnostic>,
}

/// Owns the request-scoped runtime-miss entry while Live planning is in
/// progress. The ordinary HTTP proxy consumes this entry after planning, but
/// Live has three specialized call sites and pinned sideband planning can be
/// cancelled when its attachment lease is lost. Clearing from `Drop` makes
/// that cancellation path safe as well as ordinary errors and early returns.
struct LiveRuntimeMissDiagnosticGuard<'a> {
    state: &'a AppState,
    trace_id: &'a str,
    armed: bool,
}

impl<'a> LiveRuntimeMissDiagnosticGuard<'a> {
    fn new(state: &'a AppState, trace_id: &'a str) -> Self {
        Self {
            state,
            trace_id,
            armed: true,
        }
    }

    fn take(mut self) -> Option<LocalExecutionRuntimeMissDiagnostic> {
        let diagnostic = self
            .state
            .take_local_execution_runtime_miss_diagnostic(self.trace_id);
        self.armed = false;
        diagnostic
    }
}

impl Drop for LiveRuntimeMissDiagnosticGuard<'_> {
    fn drop(&mut self) {
        if self.armed {
            self.state
                .clear_local_execution_runtime_miss_diagnostic(self.trace_id);
        }
    }
}

/// Cancellation-safe owner for the scheduler's distributed pool-key lease.
/// Live does not enter the ordinary HTTP/Responses attempt lifecycle, so it
/// must hold and release the lease explicitly for the call or socket lifetime.
pub(super) struct LivePoolLeaseGuard {
    state: AppState,
    report_context: Option<serde_json::Value>,
    renewal_task: Option<tokio::task::JoinHandle<()>>,
    healthy: Arc<AtomicBool>,
    armed: bool,
}

impl LivePoolLeaseGuard {
    pub(super) fn new(state: &AppState, candidate: &PlannedLiveCandidate) -> Self {
        let report_context = candidate.execution.report_context.clone();
        let lease = crate::execution::orchestration::local_execution_candidate_metadata_from_report_context(
            report_context.as_ref(),
        )
        .pool_key_lease;
        let healthy = Arc::new(AtomicBool::new(true));
        let renewal_task = lease.map(|lease| {
            let runtime_state = Arc::clone(&state.runtime_state);
            let healthy = Arc::clone(&healthy);
            tokio::spawn(async move {
                let ttl = Duration::from_millis(lease.ttl_ms);
                let interval = Duration::from_millis((lease.ttl_ms / 3).max(1));
                loop {
                    tokio::time::sleep(interval).await;
                    match runtime_state.lock_renew(&lease, ttl).await {
                        Ok(true) => {}
                        Ok(false) | Err(_) => {
                            healthy.store(false, Ordering::Release);
                            return;
                        }
                    }
                }
            })
        });
        Self {
            state: state.clone(),
            report_context,
            renewal_task,
            healthy,
            armed: true,
        }
    }

    pub(super) fn is_healthy(&self) -> bool {
        self.healthy.load(Ordering::Acquire)
    }

    pub(super) async fn release(mut self) {
        if let Some(task) = self.renewal_task.take() {
            task.abort();
        }
        crate::execution::orchestration::release_pool_key_lease_from_report_context(
            &self.state,
            self.report_context.as_ref(),
        )
        .await;
        self.armed = false;
    }
}

impl Drop for LivePoolLeaseGuard {
    fn drop(&mut self) {
        if let Some(task) = self.renewal_task.take() {
            task.abort();
        }
        if !self.armed {
            return;
        }
        let state = self.state.clone();
        let report_context = self.report_context.take();
        if let Ok(runtime) = tokio::runtime::Handle::try_current() {
            runtime.spawn(async move {
                crate::execution::orchestration::release_pool_key_lease_from_report_context(
                    &state,
                    report_context.as_ref(),
                )
                .await;
            });
        }
    }
}

pub(super) async fn plan_live_candidate(
    state: &AppState,
    trace_id: &str,
    decision: &GatewayControlDecision,
    headers: &HeaderMap,
    remote_addr: &SocketAddr,
    client_model: &str,
    dialect: LiveRouteDialect,
    pinned_candidate: Option<&ResponsesWebSocketPinnedCandidate>,
    provider_outbound_context: Option<&ProviderOutboundRequestContext>,
) -> Result<LiveCandidatePlanningOutcome, GatewayError> {
    let diagnostic_guard = LiveRuntimeMissDiagnosticGuard::new(state, trace_id);
    let candidate = plan_live_candidate_inner(
        state,
        trace_id,
        decision,
        headers,
        remote_addr,
        client_model,
        dialect,
        pinned_candidate,
        provider_outbound_context,
    )
    .await?;
    Ok(LiveCandidatePlanningOutcome {
        candidate,
        runtime_miss: diagnostic_guard.take(),
    })
}

async fn plan_live_candidate_inner(
    state: &AppState,
    trace_id: &str,
    decision: &GatewayControlDecision,
    headers: &HeaderMap,
    remote_addr: &SocketAddr,
    client_model: &str,
    dialect: LiveRouteDialect,
    pinned_candidate: Option<&ResponsesWebSocketPinnedCandidate>,
    provider_outbound_context: Option<&ProviderOutboundRequestContext>,
) -> Result<Option<PlannedLiveCandidate>, GatewayError> {
    if validate_model(client_model).is_err() || client_model.len() > MAX_LIVE_MODEL_BYTES {
        return Ok(None);
    }
    let mut parts = build_live_planning_parts(headers, remote_addr);
    let body = json!({"model": client_model, "input": []});
    if let Some(context) = provider_outbound_context {
        crate::execution::serving::codex_context::restore_codex_logical_turn_context(
            &mut parts, context,
        );
    } else {
        crate::execution::serving::codex_context::install_codex_fingerprint_context_slot(
            &mut parts,
        );
    }
    let execution = maybe_build_pinned_stream_local_same_format_provider_decision_payload(
        state,
        &parts,
        trace_id,
        decision,
        &body,
        crate::execution::serving::CODEX_LIVE_STREAM_PLAN_KIND,
        pinned_candidate
            .map(|pinned| (pinned.provider_id(), pinned.endpoint_id(), pinned.key_id())),
    )
    .await?;
    let Some(mut execution) = execution else {
        return Ok(None);
    };
    if execution
        .provider_api_format
        .as_deref()
        .map(crate::execution::serving::normalize_api_format_alias)
        .as_deref()
        != Some("codex:live")
    {
        crate::execution::orchestration::release_pool_key_lease_from_report_context(
            state,
            execution.report_context.as_ref(),
        )
        .await;
        return Ok(None);
    }
    let Some(effective_auth_type) = execution
        .report_context
        .as_ref()
        .and_then(|context| context.get("upstream_credential_mode"))
        .and_then(serde_json::Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string)
    else {
        crate::execution::orchestration::release_pool_key_lease_from_report_context(
            state,
            execution.report_context.as_ref(),
        )
        .await;
        return Ok(None);
    };
    let provider_type = execution
        .provider_type
        .as_deref()
        .map(str::trim)
        .unwrap_or_default();
    if !matches!(
        provider_type.to_ascii_lowercase().as_str(),
        "codex" | "openai" | "custom"
    ) {
        crate::execution::orchestration::release_pool_key_lease_from_report_context(
            state,
            execution.report_context.as_ref(),
        )
        .await;
        return Ok(None);
    }
    let Some(pinned_candidate) = ResponsesWebSocketPinnedCandidate::from_decision(&execution)
    else {
        crate::execution::orchestration::release_pool_key_lease_from_report_context(
            state,
            execution.report_context.as_ref(),
        )
        .await;
        return Ok(None);
    };
    let provider_model = execution
        .mapped_model
        .as_deref()
        .or(execution.model_name.as_deref())
        .map(str::trim)
        .filter(|model| validate_model(model).is_ok())
        .map(str::to_string);
    let Some(provider_model) = provider_model else {
        crate::execution::orchestration::release_pool_key_lease_from_report_context(
            state,
            execution.report_context.as_ref(),
        )
        .await;
        return Ok(None);
    };
    let Some(auth_mode) = live_auth_mode(provider_type, effective_auth_type.as_str()) else {
        crate::execution::orchestration::release_pool_key_lease_from_report_context(
            state,
            execution.report_context.as_ref(),
        )
        .await;
        return Ok(None);
    };
    apply_live_headers(&mut execution.provider_request_headers, trace_id, dialect);
    let routing_fingerprint =
        match live_routing_fingerprint(&execution, effective_auth_type.as_str(), auth_mode) {
            Ok(fingerprint) => fingerprint,
            Err(_) => {
                crate::execution::orchestration::release_pool_key_lease_from_report_context(
                    state,
                    execution.report_context.as_ref(),
                )
                .await;
                return Ok(None);
            }
        };
    Ok(Some(PlannedLiveCandidate {
        execution,
        pinned_candidate,
        provider_outbound_context:
            crate::execution::serving::codex_context::resolve_codex_fingerprint_context(
                &parts, &body,
            ),
        client_model: client_model.to_string(),
        provider_model,
        auth_mode,
        routing_fingerprint,
    }))
}

pub(super) fn direct_live_websocket_url(
    candidate: &PlannedLiveCandidate,
) -> Result<String, LiveProtocolError> {
    direct_live_websocket_url_for_dialect(candidate, LiveRouteDialect::LegacyLive)
}

pub(super) fn direct_live_websocket_url_for_dialect(
    candidate: &PlannedLiveCandidate,
    dialect: LiveRouteDialect,
) -> Result<String, LiveProtocolError> {
    if candidate.auth_mode == LiveAuthMode::ChatGptOauth {
        return Err(LiveProtocolError::OauthDirectWebSocketUnsupported);
    }
    match dialect {
        LiveRouteDialect::LegacyLive => replace_live_suffix(
            candidate.execution.upstream_url.as_deref(),
            &["live"],
            Some(("model", candidate.provider_model.as_str())),
        ),
        LiveRouteDialect::Realtime => {
            // The endpoint is planned using the canonical codex:live `/live`
            // URL.  Direct Codex WebSocket clients use `/realtime` instead,
            // with the quicksilver intent and mapped provider model in the
            // query string.  Keep endpoint-owned query parameters while
            // replacing any duplicate transport selectors.
            let raw = replace_live_suffix(
                candidate.execution.upstream_url.as_deref(),
                &["realtime"],
                None,
            )?;
            let mut url =
                Url::parse(raw.as_str()).map_err(|_| LiveProtocolError::InvalidUpstreamUrl)?;
            replace_url_query_pair(&mut url, "intent", "quicksilver");
            replace_url_query_pair(&mut url, "model", candidate.provider_model.as_str());
            Ok(url.to_string())
        }
        LiveRouteDialect::RealtimeV2 => {
            // Realtime v2 is the current Codex default. It intentionally
            // omits the v1 quicksilver intent marker; remove any stale or
            // duplicate endpoint-owned intent before adding the mapped model.
            let raw = replace_live_suffix(
                candidate.execution.upstream_url.as_deref(),
                &["realtime"],
                None,
            )?;
            let mut url =
                Url::parse(raw.as_str()).map_err(|_| LiveProtocolError::InvalidUpstreamUrl)?;
            remove_url_query_pair(&mut url, "intent");
            replace_url_query_pair(&mut url, "model", candidate.provider_model.as_str());
            Ok(url.to_string())
        }
    }
}

pub(super) fn live_call_url(
    candidate: &PlannedLiveCandidate,
    dialect: LiveRouteDialect,
) -> Result<String, LiveProtocolError> {
    if dialect == LiveRouteDialect::RealtimeV2 {
        // Codex pins AVAS/WebRTC call creation to Realtime v1. Realtime v2 is
        // a direct WebSocket transport and has no call-create exchange.
        return Err(LiveProtocolError::InvalidCallLocation);
    }
    match candidate.auth_mode {
        LiveAuthMode::ApiKey => {
            let raw = replace_live_suffix(
                candidate.execution.upstream_url.as_deref(),
                match dialect {
                    LiveRouteDialect::LegacyLive => &["live"],
                    LiveRouteDialect::Realtime => &["realtime", "calls"],
                    LiveRouteDialect::RealtimeV2 => unreachable!("handled above"),
                },
                None,
            )?;
            if dialect == LiveRouteDialect::LegacyLive {
                return Ok(raw);
            }

            // Current Codex creates AVAS calls with these two transport
            // selectors. The scheduler intentionally plans against a synthetic
            // body and fixed URI, so reconstruct them here rather than trusting
            // arbitrary downstream query parameters. Replacement is
            // case-insensitive and preserves endpoint-owned query parameters.
            let mut url =
                Url::parse(raw.as_str()).map_err(|_| LiveProtocolError::InvalidUpstreamUrl)?;
            replace_url_query_pair(&mut url, "intent", "quicksilver");
            replace_url_query_pair(&mut url, "architecture", "avas");
            Ok(url.to_string())
        }
        LiveAuthMode::ChatGptOauth => {
            let source =
                validated_official_chatgpt_url(candidate.execution.upstream_url.as_deref())?;
            replace_live_suffix(
                Some(source.as_str()),
                &["realtime", "calls"],
                Some(("intent", "quicksilver")),
            )
        }
        .and_then(|raw| {
            let mut url =
                Url::parse(raw.as_str()).map_err(|_| LiveProtocolError::InvalidUpstreamUrl)?;
            replace_url_query_pair(&mut url, "architecture", "avas");
            Ok(url.to_string())
        }),
    }
}

pub(super) fn live_sideband_url(
    candidate: &PlannedLiveCandidate,
    call_id: &str,
    dialect: LiveRouteDialect,
) -> Result<String, LiveProtocolError> {
    super::protocol::validate_call_id(call_id)?;
    match candidate.auth_mode {
        LiveAuthMode::ApiKey => match dialect {
            LiveRouteDialect::LegacyLive => replace_live_suffix(
                candidate.execution.upstream_url.as_deref(),
                &["live", call_id],
                None,
            ),
            LiveRouteDialect::Realtime => {
                // AVAS sideband sockets use the same Codex quicksilver
                // discriminator as the call-creation and direct websocket
                // paths.  Keep endpoint-owned query parameters, but replace
                // any stale/duplicate transport selectors so the upstream
                // receives exactly one `intent=quicksilver` and `call_id`.
                let raw = replace_live_suffix(
                    candidate.execution.upstream_url.as_deref(),
                    &["realtime"],
                    None,
                )?;
                let mut url =
                    Url::parse(raw.as_str()).map_err(|_| LiveProtocolError::InvalidUpstreamUrl)?;
                replace_url_query_pair(&mut url, "intent", "quicksilver");
                replace_url_query_pair(&mut url, "call_id", call_id);
                Ok(url.to_string())
            }
            LiveRouteDialect::RealtimeV2 => {
                // V2 sideband joins (if used by a future client) carry only
                // the call id; unlike V1 they must not include quicksilver.
                let raw = replace_live_suffix(
                    candidate.execution.upstream_url.as_deref(),
                    &["realtime"],
                    None,
                )?;
                let mut url =
                    Url::parse(raw.as_str()).map_err(|_| LiveProtocolError::InvalidUpstreamUrl)?;
                remove_url_query_pair(&mut url, "intent");
                replace_url_query_pair(&mut url, "call_id", call_id);
                Ok(url.to_string())
            }
        },
        // The Codex ChatGPT call creation endpoint returns an OpenAI Realtime
        // call ID. Current Codex connects its sideband to this API origin even
        // when call creation used the ChatGPT OAuth backend.
        LiveAuthMode::ChatGptOauth => {
            validated_official_chatgpt_url(candidate.execution.upstream_url.as_deref())?;
            let mut url = Url::parse("https://api.openai.com/v1/live")
                .map_err(|_| LiveProtocolError::InvalidUpstreamUrl)?;
            // The sideband intentionally crosses from the official ChatGPT
            // backend to the OpenAI API origin. Do not copy backend query
            // parameters across that boundary; only the transport selectors
            // constructed below are valid on the sideband origin.
            match dialect {
                LiveRouteDialect::LegacyLive => {
                    url.path_segments_mut()
                        .map_err(|_| LiveProtocolError::InvalidUpstreamUrl)?
                        .push(call_id);
                }
                LiveRouteDialect::Realtime => {
                    url.set_path("/v1/realtime");
                    replace_url_query_pair(&mut url, "intent", "quicksilver");
                    replace_url_query_pair(&mut url, "call_id", call_id);
                }
                LiveRouteDialect::RealtimeV2 => {
                    url.set_path("/v1/realtime");
                    remove_url_query_pair(&mut url, "intent");
                    replace_url_query_pair(&mut url, "call_id", call_id);
                }
            }
            Ok(url.to_string())
        }
    }
}

pub(super) fn apply_live_headers(
    headers: &mut std::collections::BTreeMap<String, String>,
    seed: &str,
    dialect: LiveRouteDialect,
) {
    let alpha = match dialect {
        LiveRouteDialect::LegacyLive => LEGACY_LIVE_ALPHA_HEADER_VALUE,
        LiveRouteDialect::Realtime => REALTIME_LIVE_ALPHA_HEADER_VALUE,
        LiveRouteDialect::RealtimeV2 => "",
    };
    if dialect == LiveRouteDialect::RealtimeV2 {
        headers.retain(|name, _| !name.eq_ignore_ascii_case("openai-alpha"));
    } else {
        replace_header(headers, "openai-alpha", alpha);
    }
    let session_id = find_header(headers, "x-session-id")
        .or_else(|| find_header(headers, "thread-id"))
        .or_else(|| find_header(headers, "session-id"))
        .map(str::to_string)
        .filter(|value| !value.trim().is_empty())
        .unwrap_or_else(|| seed.to_string());
    replace_header(headers, "x-session-id", session_id.as_str());
}

pub(super) fn build_live_stream_admission_attempt(
    candidate: &PlannedLiveCandidate,
    headers: &HeaderMap,
    remote_addr: &SocketAddr,
    upstream_url: String,
) -> Result<Option<AiStreamAttempt>, GatewayError> {
    let mut parts = build_live_planning_parts(headers, remote_addr);
    crate::execution::serving::codex_context::restore_codex_logical_turn_context(
        &mut parts,
        &candidate.provider_outbound_context,
    );
    let body = json!({"model": candidate.client_model.as_str(), "input": []});
    let mut execution = candidate.execution.clone();
    execution.upstream_url = Some(upstream_url);
    execution.upstream_is_stream = true;
    build_standard_stream_plan_from_decision(&parts, &body, execution, false)
}

fn live_auth_mode(provider_type: &str, effective_auth_type: &str) -> Option<LiveAuthMode> {
    let provider_type = provider_type.trim();
    match effective_auth_type.trim().to_ascii_lowercase().as_str() {
        "api_key" | "bearer" => Some(LiveAuthMode::ApiKey),
        "oauth" if provider_type.eq_ignore_ascii_case("codex") => Some(LiveAuthMode::ChatGptOauth),
        _ => None,
    }
}

fn live_routing_fingerprint(
    decision: &AiExecutionDecision,
    effective_auth_type: &str,
    auth_mode: LiveAuthMode,
) -> Result<String, LiveProtocolError> {
    let raw_url = decision
        .upstream_url
        .as_deref()
        .ok_or(LiveProtocolError::MissingUpstreamUrl)?;
    let url = Url::parse(raw_url).map_err(|_| LiveProtocolError::InvalidUpstreamUrl)?;
    if url.host_str().is_none()
        || !url.username().is_empty()
        || url.password().is_some()
        || url.fragment().is_some()
    {
        return Err(LiveProtocolError::InvalidUpstreamUrl);
    }
    let path = url.path().trim_end_matches('/');
    let path_family = path
        .strip_suffix("/live")
        .ok_or(LiveProtocolError::InvalidUpstreamUrl)?;
    if auth_mode == LiveAuthMode::ChatGptOauth {
        validated_official_chatgpt_url(Some(raw_url))?;
    }

    let mut hasher = Sha256::new();
    hasher.update(LIVE_ROUTING_FINGERPRINT_DOMAIN);
    hasher.update([0]);
    for value in [
        effective_auth_type.trim(),
        url.scheme(),
        url.host_str().unwrap_or_default(),
        path_family,
    ] {
        hasher.update(value.as_bytes());
        hasher.update([0]);
    }
    hasher.update(
        url.port_or_known_default()
            .unwrap_or_default()
            .to_be_bytes(),
    );
    hasher.update([0]);
    hasher.update(canonical_live_route_query(&url).as_bytes());
    hasher.update([0]);

    let session_id = find_header(
        &decision.provider_request_headers,
        CHATGPT_SESSION_ID_HEADER,
    )
    .map(str::trim)
    .filter(|value| !value.is_empty())
    .ok_or(LiveProtocolError::InvalidUpstreamUrl)?;
    hasher.update(session_id.as_bytes());
    hasher.update([0]);

    if auth_mode == LiveAuthMode::ChatGptOauth {
        for (name, required) in [
            (CHATGPT_ACCOUNT_ID_HEADER, true),
            (CHATGPT_FEDRAMP_HEADER, false),
        ] {
            let value = find_header(&decision.provider_request_headers, name)
                .map(str::trim)
                .filter(|value| !value.is_empty());
            if required && value.is_none() {
                return Err(LiveProtocolError::InvalidUpstreamUrl);
            }
            hasher.update(value.unwrap_or_default().as_bytes());
            hasher.update([0]);
        }
    }
    Ok(format!("{:x}", hasher.finalize()))
}

fn validated_official_chatgpt_url(raw: Option<&str>) -> Result<Url, LiveProtocolError> {
    let url = Url::parse(raw.ok_or(LiveProtocolError::MissingUpstreamUrl)?)
        .map_err(|_| LiveProtocolError::InvalidUpstreamUrl)?;
    let official = url.scheme() == "https"
        && url
            .host_str()
            .is_some_and(|host| host.eq_ignore_ascii_case(OFFICIAL_CHATGPT_HOST))
        && url.port_or_known_default() == Some(443)
        && url.username().is_empty()
        && url.password().is_none()
        && url.fragment().is_none()
        && url.path().trim_end_matches('/').strip_suffix("/live") == Some("/backend-api/codex");
    if !official {
        return Err(LiveProtocolError::OauthUpstreamUnsupported);
    }
    Ok(url)
}

fn replace_live_suffix(
    raw: Option<&str>,
    suffix: &[&str],
    query: Option<(&str, &str)>,
) -> Result<String, LiveProtocolError> {
    let mut url = Url::parse(raw.ok_or(LiveProtocolError::MissingUpstreamUrl)?)
        .map_err(|_| LiveProtocolError::InvalidUpstreamUrl)?;
    if url.host_str().is_none()
        || !url.username().is_empty()
        || url.password().is_some()
        || url.fragment().is_some()
    {
        return Err(LiveProtocolError::InvalidUpstreamUrl);
    }
    if url.path_segments().and_then(Iterator::last) != Some("live") {
        return Err(LiveProtocolError::InvalidUpstreamUrl);
    }
    {
        let mut path = url
            .path_segments_mut()
            .map_err(|_| LiveProtocolError::InvalidUpstreamUrl)?;
        path.pop_if_empty();
        path.pop();
        for segment in suffix {
            path.push(segment);
        }
    }
    if let Some((name, value)) = query {
        replace_url_query_pair(&mut url, name, value);
    }
    Ok(url.to_string())
}

fn replace_url_query_pair(url: &mut Url, name: &str, value: &str) {
    remove_url_query_pair(url, name);
    url.query_pairs_mut().append_pair(name, value);
}

fn remove_url_query_pair(url: &mut Url, name: &str) {
    let retained = url
        .query_pairs()
        .filter(|(candidate, _)| !candidate.eq_ignore_ascii_case(name))
        .map(|(key, value)| (key.into_owned(), value.into_owned()))
        .collect::<Vec<_>>();
    url.set_query(None);
    let mut query = url.query_pairs_mut();
    for (key, value) in retained {
        query.append_pair(key.as_str(), value.as_str());
    }
}

fn canonical_live_route_query(url: &Url) -> String {
    if url.query().is_none() {
        return String::new();
    }
    let mut pairs = url
        .query_pairs()
        .map(|(name, value)| {
            let value = if live_route_query_key_is_credential(name.as_ref()) {
                // Bind the authentication mechanism without pinning a rotating
                // credential value into the WebRTC call identity.
                String::new()
            } else {
                value.into_owned()
            };
            (name.into_owned(), value)
        })
        .collect::<Vec<_>>();
    pairs.sort_unstable();

    let mut serializer = form_urlencoded::Serializer::new(String::new());
    for (name, value) in pairs {
        serializer.append_pair(name.as_str(), value.as_str());
    }
    serializer.finish()
}

fn live_route_query_key_is_credential(name: &str) -> bool {
    matches!(
        name.to_ascii_lowercase().as_str(),
        "key"
            | "api_key"
            | "api-key"
            | "x-api-key"
            | "x-goog-api-key"
            | "access_token"
            | "authorization"
            | "token"
            | "oauth_token"
            | "client_secret"
            | "secret_key"
            | "signature"
            | "sig"
    )
}

fn build_live_planning_parts(
    headers: &HeaderMap,
    remote_addr: &SocketAddr,
) -> http::request::Parts {
    let mut request = http::Request::builder()
        .method(Method::GET)
        .uri("/v1/live")
        .body(())
        .expect("the fixed Live planning request must be valid");
    *request.headers_mut() = sanitize_live_planning_headers(headers.clone());
    request
        .headers_mut()
        .insert(CONTENT_TYPE, HeaderValue::from_static("application/json"));
    request
        .extensions_mut()
        .insert(request_origin_from_headers_and_remote_addr(
            headers,
            remote_addr,
        ));
    request
        .extensions_mut()
        .insert(RedactionSessionSlot::default());
    request.into_parts().0
}

fn sanitize_live_planning_headers(mut headers: HeaderMap) -> HeaderMap {
    let connection_names = headers
        .get_all(CONNECTION)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .flat_map(|value| value.split(','))
        .filter_map(|name| HeaderName::from_bytes(name.trim().as_bytes()).ok())
        .collect::<Vec<_>>();
    for name in connection_names {
        headers.remove(name);
    }
    for name in [AUTHORIZATION, CONNECTION, COOKIE, UPGRADE] {
        headers.remove(name);
    }
    for name in [
        "api-key",
        "x-api-key",
        "x-goog-api-key",
        "proxy-authorization",
        "proxy-connection",
        "keep-alive",
    ] {
        headers.remove(name);
    }
    let websocket_headers = headers
        .keys()
        .filter(|name| name.as_str().starts_with("sec-websocket-"))
        .cloned()
        .collect::<Vec<_>>();
    for name in websocket_headers {
        headers.remove(name);
    }
    headers
}

fn find_header<'a>(
    headers: &'a std::collections::BTreeMap<String, String>,
    name: &str,
) -> Option<&'a str> {
    headers
        .iter()
        .find(|(candidate, _)| candidate.eq_ignore_ascii_case(name))
        .map(|(_, value)| value.as_str())
}

fn replace_header(
    headers: &mut std::collections::BTreeMap<String, String>,
    name: &str,
    value: &str,
) {
    headers.retain(|candidate, _| !candidate.eq_ignore_ascii_case(name));
    headers.insert(name.to_string(), value.to_string());
}

#[cfg(test)]
mod tests;
