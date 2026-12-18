use aether_ai_metadata::normalize_api_format_alias;
use serde_json::Value;

pub const PROVIDER_REASONING_EFFORT_METADATA_KEY: &str = "provider_reasoning_effort";
pub const REQUESTED_REASONING_EFFORT_METADATA_KEY: &str = "requested_reasoning_effort";
pub const PROVIDER_SERVICE_TIER_METADATA_KEY: &str = "provider_service_tier";
pub const PROVIDER_ACTUAL_SERVICE_TIER_METADATA_KEY: &str = "provider_actual_service_tier";
pub const PROVIDER_RESPONSE_MODEL_METADATA_KEY: &str = "provider_response_model";
pub const PROVIDER_CACHE_TTL_MINUTES_METADATA_KEY: &str = "provider_cache_ttl_minutes";
pub const ROUTING_CANDIDATE_SKIP_REASON_METADATA_KEY: &str = "routing_candidate_skip_reason";
pub const ROUTING_FAILURE_DIAGNOSTIC_METADATA_KEY: &str = "routing_failure_diagnostic";
/// Immutable routing-group multiplier captured when the request is planned.
pub const ROUTING_GROUP_BILLING_MULTIPLIER_METADATA_KEY: &str = "routing_group_billing_multiplier";
pub const ROUTING_GROUP_ID_METADATA_KEY: &str = "routing_group_id";
pub const ROUTING_GROUP_NAME_METADATA_KEY: &str = "routing_group_name";
/// 请求体确实发生过敏感信息脱敏（内容已替换为占位符后才发往上游）。
///
/// 只在命中替换时写入；开启保护但未命中不标记，避免把"功能可用"和
/// "这次真的脱敏了"混为一谈。
pub const CHAT_PII_REDACTION_METADATA_KEY: &str = "chat_pii_redaction";
// Note: 标记口径与三条写入路径 — 见 .agents/notes/implemented/feature/2026-10-12-chat-pii-redaction-usage-marker.md
pub const WEBSOCKET_MODE_METADATA_KEY: &str = "websocket_mode";
pub const WEBSOCKET_TRANSPORT_METADATA_KEY: &str = "websocket_transport";
pub const PLAN_USAGE_RESERVATION_DEFERRED_METADATA_KEY: &str = "plan_usage_reservation_deferred";
/// Whether token/cost usage is authoritative for this audit row.
///
/// The field is absent for legacy and normally-metered requests. An explicit
/// `false` marks a transport/session audit whose lifecycle is known while the
/// upstream protocol exposes no trustworthy token/cost usage. Such rows still
/// count as requests and retain status/latency; only token and cost accounting
/// is unavailable.
pub const USAGE_AVAILABLE_METADATA_KEY: &str = "usage_available";
/// Whether Aether has a compatible pricing model for the authoritative usage
/// dimensions on this row. An explicit `false` keeps token telemetry visible
/// while preventing those tokens from being priced with an incompatible rule.
pub const USAGE_PRICING_AVAILABLE_METADATA_KEY: &str = "usage_pricing_available";
/// Bounded session-level telemetry for transports that do not expose token
/// usage (for example Codex Live direct/sideband WebSockets).
pub const LIVE_SESSION_METADATA_KEY: &str = "live_session";
/// Bounded lifecycle and authoritative usage facts for an OpenAI Realtime
/// WebSocket connection. Audio payloads themselves are never stored here.
pub const REALTIME_SESSION_METADATA_KEY: &str = "realtime_session";

pub fn extract_provider_reasoning_effort_from_body(value: Option<&Value>) -> Option<String> {
    let object = value.and_then(Value::as_object)?;
    object
        .get("reasoning_effort")
        .and_then(Value::as_str)
        .or_else(|| {
            object
                .get("reasoning")
                .and_then(Value::as_object)
                .and_then(|reasoning| reasoning.get("effort"))
                .and_then(Value::as_str)
        })
        .or_else(|| {
            object
                .get("output_config")
                .and_then(Value::as_object)
                .and_then(|output_config| output_config.get("effort"))
                .and_then(Value::as_str)
        })
        .and_then(normalize_provider_reasoning_effort)
        .or_else(|| {
            // Gemini also nests its payload one level down, so both the flat
            // `generateContent` body and the `v1internal` envelope that carries it are read.
            extract_gemini_reasoning_effort_from_body(object).or_else(|| {
                object
                    .get("request")
                    .and_then(Value::as_object)
                    .and_then(extract_gemini_reasoning_effort_from_body)
            })
        })
}

/// Gemini `generateContent` states its reasoning depth inside
/// `generationConfig.thinkingConfig`, either as a symbolic `thinkingLevel` or as a token
/// `thinkingBudget`. Both camelCase and snake_case spellings are read so that a captured client
/// body and a converted provider body resolve to the same label.
///
/// `includeThoughts` alone is a visibility flag, not a depth, so it never produces a label.
fn extract_gemini_reasoning_effort_from_body(
    object: &serde_json::Map<String, Value>,
) -> Option<String> {
    let generation_config = object
        .get("generationConfig")
        .or_else(|| object.get("generation_config"))
        .and_then(Value::as_object)?;
    let thinking_config = generation_config
        .get("thinkingConfig")
        .or_else(|| generation_config.get("thinking_config"))
        .and_then(Value::as_object)?;

    if let Some(level) = thinking_config
        .get("thinkingLevel")
        .or_else(|| thinking_config.get("thinking_level"))
        .and_then(Value::as_str)
        .and_then(normalize_gemini_thinking_level)
    {
        return Some(level);
    }

    thinking_config
        .get("thinkingBudget")
        .or_else(|| thinking_config.get("thinking_budget"))
        .and_then(Value::as_u64)
        .map(|budget| {
            // `0` disables reasoning outright. The shared budget ladder collapses it into `low`,
            // which would report an explicitly disabled request as a shallow one.
            if budget == 0 {
                "none".to_string()
            } else {
                aether_ai_metadata::map_thinking_budget_to_openai_reasoning_effort(budget)
                    .to_string()
            }
        })
}

/// Gemini also emits the protobuf enum spelling (`THINKING_LEVEL_HIGH`); the level itself is what
/// the badge vocabulary understands, so the enum prefix is stripped before normalizing.
///
/// `THINKING_LEVEL_UNSPECIFIED` is the enum's "no explicit level" member, not a depth. It is
/// rejected rather than surfaced, otherwise the badge would read `unspecified`.
fn normalize_gemini_thinking_level(value: &str) -> Option<String> {
    let normalized = value.trim().to_ascii_lowercase();
    let normalized = normalized
        .strip_prefix("thinking_level_")
        .unwrap_or(normalized.as_str());
    if normalized == "unspecified" {
        return None;
    }
    normalize_provider_reasoning_effort(normalized)
}

fn normalize_provider_reasoning_effort(value: &str) -> Option<String> {
    let value = value.trim();
    if value.is_empty() || value.len() > 64 {
        return None;
    }
    Some(value.to_ascii_lowercase())
}

pub fn extract_provider_service_tier_from_body(value: Option<&Value>) -> Option<String> {
    let object = value.and_then(Value::as_object)?;

    // Anthropic Fast is a separate processing mode (`speed=fast`), not an OpenAI
    // `service_tier`. Prefer that explicit paid mode when both facts happen to be present so it
    // resolves against `processing_tiers.fast` instead of being mistaken for Standard/Priority.
    let speed = object
        .get("speed")
        .and_then(Value::as_str)
        .and_then(normalize_provider_service_tier);
    if speed.as_deref() == Some("fast") {
        return speed;
    }

    object
        .get("service_tier")
        .and_then(Value::as_str)
        .and_then(normalize_provider_service_tier)
        .or_else(|| speed.filter(|speed| speed == "standard"))
}

pub fn extract_provider_actual_service_tier_from_response(value: Option<&Value>) -> Option<String> {
    let value = value?;
    value
        .get("chunks")
        .and_then(Value::as_array)
        .and_then(|chunks| {
            chunks
                .iter()
                .rev()
                .find_map(|chunk| extract_provider_actual_service_tier_from_response(Some(chunk)))
        })
        .or_else(|| {
            value.get("response").and_then(|response| {
                extract_provider_actual_service_tier_from_response(Some(response))
            })
        })
        .or_else(|| {
            value.get("message").and_then(|message| {
                extract_provider_actual_service_tier_from_response(Some(message))
            })
        })
        .or_else(|| {
            value
                .get("usage")
                .and_then(|usage| extract_provider_service_tier_from_body(Some(usage)))
        })
        .or_else(|| extract_provider_service_tier_from_body(Some(value)))
}

pub use aether_ai_metadata::normalize_provider_service_tier;

/// 清洗模型名称，保留大小写，只去除首尾空白。
pub fn normalize_provider_response_model(value: &str) -> Option<String> {
    let value = value.trim();
    if value.is_empty() || value.len() > 256 {
        return None;
    }
    Some(value.to_string())
}

fn extract_model_at_paths(value: &Value, paths: &[&[&str]]) -> Option<String> {
    paths.iter().find_map(|path| {
        let value = path
            .iter()
            .try_fold(value, |current, key| current.as_object()?.get(*key))?;
        value.as_str().and_then(normalize_provider_response_model)
    })
}

fn response_model_paths(provider_api_format: Option<&str>) -> &'static [&'static [&'static str]] {
    match normalize_api_format_alias(provider_api_format.unwrap_or_default()).as_str() {
        "gemini:generate_content" => {
            // Gemini 原生响应使用 modelVersion；部分网关会改写为 model。
            &[&["modelVersion"], &["model_version"], &["model"]]
        }
        "gemini:embedding" => {
            // Gemini Embedding 可能返回 model、modelVersion 或 Vertex 的 deployedModelId。
            &[
                &["model"],
                &["modelVersion"],
                &["model_version"],
                &["deployedModelId"],
                &["deployed_model_id"],
            ]
        }
        "gemini:interactions" => {
            // Interactions 请求既可能叫 model，也可能叫 agent；响应优先读取 model。
            &[
                &["model"],
                &["modelVersion"],
                &["model_version"],
                &["agent"],
            ]
        }
        _ => &[&["model"]],
    }
}

fn extract_model_from_known_response_wrappers(
    response_body: &Value,
    paths: &[&[&str]],
) -> Option<String> {
    // 只展开协议中已知的 response/chunks 包装，避免在候选内容、工具参数等任意嵌套
    // 对象中搜索同名字段，误把 role="model" 一类内容当成响应模型。
    extract_model_at_paths(response_body, paths)
        .or_else(|| {
            response_body
                .get("response")
                .and_then(|response| extract_model_at_paths(response, paths))
        })
        .or_else(|| {
            response_body
                .get("chunks")
                .and_then(Value::as_array)
                .and_then(|chunks| {
                    chunks.iter().rev().find_map(|chunk| {
                        extract_model_at_paths(chunk, paths).or_else(|| {
                            chunk
                                .get("response")
                                .and_then(|response| extract_model_at_paths(response, paths))
                        })
                    })
                })
        })
        .or_else(|| {
            response_body
                .get("response")
                .and_then(|response| response.get("chunks"))
                .and_then(Value::as_array)
                .and_then(|chunks| {
                    chunks.iter().rev().find_map(|chunk| {
                        extract_model_at_paths(chunk, paths).or_else(|| {
                            chunk
                                .get("response")
                                .and_then(|response| extract_model_at_paths(response, paths))
                        })
                    })
                })
        })
}

fn extract_provider_model_from_response_body(
    response_body: &Value,
    provider_api_format: Option<&str>,
) -> Option<String> {
    extract_model_from_known_response_wrappers(
        response_body,
        response_model_paths(provider_api_format),
    )
}

fn extract_provider_model_from_request_body(
    request_body: &Value,
    request_api_format: Option<&str>,
) -> Option<String> {
    let paths: &[&[&str]] =
        match normalize_api_format_alias(request_api_format.unwrap_or_default()).as_str() {
            "gemini:interactions" => &[&["model"], &["agent"]],
            _ => &[&["model"]],
        };
    extract_model_at_paths(request_body, paths)
}

/// 只有请求体和响应体都可作为完整事实时，才计算响应模型，避免用截断内容猜测。
pub fn extract_provider_response_model_from_bodies(
    request_body: Option<&Value>,
    request_body_state: Option<UsageBodyCaptureState>,
    request_api_format: Option<&str>,
    response_body: Option<&Value>,
    response_body_state: Option<UsageBodyCaptureState>,
    provider_api_format: Option<&str>,
) -> Option<String> {
    if !usage_body_capture_is_authoritative(request_body, request_body_state)
        || !usage_body_capture_is_authoritative(response_body, response_body_state)
    {
        return None;
    }

    let request_model =
        extract_provider_model_from_request_body(request_body?, request_api_format)?;
    let response_model =
        extract_provider_model_from_response_body(response_body?, provider_api_format)?;

    (request_model != response_model).then_some(response_model)
}

/// Resolves a provider processing tier exclusively from the final upstream request.
///
/// A complete captured body is authoritative, including when it contains no tier. The metadata
/// fallback is reserved for bodies that were stripped, externalized, or truncated after the tier
/// had already been derived from that same request.
pub fn resolve_provider_service_tier_from_request_capture(
    provider_request_body: Option<&Value>,
    provider_request_body_state: Option<UsageBodyCaptureState>,
    request_metadata: Option<&Value>,
) -> Option<String> {
    if usage_body_capture_is_authoritative(provider_request_body, provider_request_body_state) {
        return extract_provider_service_tier_from_body(provider_request_body);
    }

    if !matches!(
        provider_request_body_state,
        Some(
            UsageBodyCaptureState::Inline
                | UsageBodyCaptureState::Reference
                | UsageBodyCaptureState::Truncated
                | UsageBodyCaptureState::Disabled
                | UsageBodyCaptureState::Unavailable
        )
    ) {
        return None;
    }

    request_metadata
        .and_then(Value::as_object)
        .and_then(|metadata| metadata.get(PROVIDER_SERVICE_TIER_METADATA_KEY))
        .and_then(Value::as_str)
        .and_then(normalize_provider_service_tier)
}

pub fn usage_body_capture_is_authoritative(
    request_body: Option<&Value>,
    request_body_state: Option<UsageBodyCaptureState>,
) -> bool {
    let Some(request_body) = request_body else {
        return false;
    };
    if matches!(
        request_body_state,
        Some(
            UsageBodyCaptureState::None
                | UsageBodyCaptureState::Truncated
                | UsageBodyCaptureState::Disabled
                | UsageBodyCaptureState::Unavailable
        )
    ) {
        return false;
    }

    !request_body.as_object().is_some_and(|body| {
        body.get("truncated").and_then(Value::as_bool) == Some(true)
            && body.get("reason").and_then(Value::as_str) == Some("body_capture_limit_exceeded")
    })
}

fn resolve_reasoning_effort_from_request_capture(
    request_body: Option<&Value>,
    request_body_state: Option<UsageBodyCaptureState>,
    request_metadata: Option<&Value>,
    metadata_key: &str,
) -> Option<String> {
    if usage_body_capture_is_authoritative(request_body, request_body_state) {
        return extract_provider_reasoning_effort_from_body(request_body);
    }

    // An explicit `none` marker describes the final capture attempt and must win over any stale
    // inline body/metadata left by an earlier candidate. `None` (the absence of a marker) remains
    // the legacy list-query shape, where metadata is the only available representation.
    if request_body_state == Some(UsageBodyCaptureState::None) {
        return None;
    }

    request_metadata
        .and_then(Value::as_object)
        .and_then(|metadata| metadata.get(metadata_key))
        .and_then(Value::as_str)
        .and_then(normalize_provider_reasoning_effort)
}

pub fn resolve_provider_cache_ttl_minutes(
    provider_api_format: Option<&str>,
    provider_model: Option<&str>,
    source_model: Option<&str>,
    provider_request_body: Option<&Value>,
) -> Option<i64> {
    let provider_api_format = provider_api_format?.trim();
    let provider_request_body = provider_request_body?;
    let provider_model = provider_request_body
        .get("model")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .or_else(|| {
            provider_model
                .map(str::trim)
                .filter(|value| !value.is_empty())
        })?;
    let source_model = source_model
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .unwrap_or(provider_model);
    aether_ai_metadata::resolve_openai_prompt_cache_ttl_minutes(
        provider_api_format,
        provider_model,
        source_model,
        provider_request_body,
    )
}

pub fn extract_provider_cache_ttl_minutes_from_metadata(value: Option<&Value>) -> Option<i64> {
    value
        .and_then(Value::as_object)
        .and_then(|metadata| metadata.get(PROVIDER_CACHE_TTL_MINUTES_METADATA_KEY))
        .and_then(|value| {
            value
                .as_i64()
                .or_else(|| value.as_u64().and_then(|value| i64::try_from(value).ok()))
        })
        .filter(|value| *value > 0)
}

/// Joined usage read model assembled from the accounting row plus the newer audit/snapshot
/// satellite tables.
///
/// The canonical owners are split across `public.usage`, `public.usage_http_audits`,
/// `public.usage_body_blobs`, `public.usage_routing_snapshots`, and
/// `public.usage_settlement_snapshots`. Fallback reads from deprecated `public.usage.*` mirror
/// columns still exist for historical rows, but those columns are compatibility-only.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct StoredRequestUsageAudit {
    pub id: String,
    pub request_id: String,
    pub user_id: Option<String>,
    pub api_key_id: Option<String>,
    // Legacy display-cache mirrors from `public.usage`. New writes intentionally avoid treating
    // them as authoritative fields.
    pub username: Option<String>,
    pub api_key_name: Option<String>,
    pub provider_name: String,
    pub model: String,
    pub target_model: Option<String>,
    pub provider_id: Option<String>,
    pub provider_endpoint_id: Option<String>,
    pub provider_api_key_id: Option<String>,
    pub request_type: Option<String>,
    pub api_format: Option<String>,
    pub api_family: Option<String>,
    pub endpoint_kind: Option<String>,
    pub endpoint_api_format: Option<String>,
    pub provider_api_family: Option<String>,
    pub provider_endpoint_kind: Option<String>,
    pub has_format_conversion: bool,
    pub is_stream: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub client_family: Option<String>,
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub total_tokens: u64,
    pub cache_creation_input_tokens: u64,
    pub cache_creation_ephemeral_5m_input_tokens: u64,
    pub cache_creation_ephemeral_1h_input_tokens: u64,
    pub cache_read_input_tokens: u64,
    pub cache_creation_cost_usd: f64,
    pub cache_read_cost_usd: f64,
    pub output_price_per_1m: Option<f64>,
    pub total_cost_usd: f64,
    pub actual_total_cost_usd: f64,
    pub status_code: Option<u16>,
    pub error_message: Option<String>,
    pub error_category: Option<String>,
    pub response_time_ms: Option<u64>,
    pub first_byte_time_ms: Option<u64>,
    pub status: String,
    // Settlement state prefers `public.usage_settlement_snapshots` and only falls back to the
    // deprecated `public.usage.billing_status` mirror for older rows.
    pub billing_status: String,
    // HTTP capture read model. Canonical owners are `public.usage_http_audits` plus
    // `public.usage_body_blobs`; deprecated `public.usage.*headers/*body*` columns are historical
    // fallback only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub request_headers: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub request_body: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub request_body_ref: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub request_body_state: Option<UsageBodyCaptureState>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider_request_headers: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider_request_body: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider_request_body_ref: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider_request_body_state: Option<UsageBodyCaptureState>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub response_headers: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub response_body: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub response_body_ref: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub response_body_state: Option<UsageBodyCaptureState>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub client_response_headers: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub client_response_body: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub client_response_body_ref: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub client_response_body_state: Option<UsageBodyCaptureState>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub candidate_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub candidate_index: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub planner_kind: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub route_family: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub route_kind: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub execution_path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub local_execution_runtime_miss_reason: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub request_metadata: Option<Value>,
    pub created_at_unix_ms: u64,
    pub updated_at_unix_secs: u64,
    pub finalized_at_unix_secs: Option<u64>,
}

impl StoredRequestUsageAudit {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        id: String,
        request_id: String,
        user_id: Option<String>,
        api_key_id: Option<String>,
        username: Option<String>,
        api_key_name: Option<String>,
        provider_name: String,
        model: String,
        target_model: Option<String>,
        provider_id: Option<String>,
        provider_endpoint_id: Option<String>,
        provider_api_key_id: Option<String>,
        request_type: Option<String>,
        api_format: Option<String>,
        api_family: Option<String>,
        endpoint_kind: Option<String>,
        endpoint_api_format: Option<String>,
        provider_api_family: Option<String>,
        provider_endpoint_kind: Option<String>,
        has_format_conversion: bool,
        is_stream: bool,
        input_tokens: i32,
        output_tokens: i32,
        total_tokens: i32,
        total_cost_usd: f64,
        actual_total_cost_usd: f64,
        status_code: Option<i32>,
        _error_message: Option<String>,
        error_category: Option<String>,
        response_time_ms: Option<i32>,
        first_byte_time_ms: Option<i32>,
        status: String,
        billing_status: String,
        created_at_unix_ms: i64,
        updated_at_unix_secs: i64,
        finalized_at_unix_secs: Option<i64>,
    ) -> Result<Self, crate::DataLayerError> {
        if request_id.trim().is_empty() {
            return Err(crate::DataLayerError::UnexpectedValue(
                "usage.request_id is empty".to_string(),
            ));
        }
        if provider_name.trim().is_empty() {
            return Err(crate::DataLayerError::UnexpectedValue(
                "usage.provider_name is empty".to_string(),
            ));
        }
        if model.trim().is_empty() {
            return Err(crate::DataLayerError::UnexpectedValue(
                "usage.model is empty".to_string(),
            ));
        }
        if status.trim().is_empty() {
            return Err(crate::DataLayerError::UnexpectedValue(
                "usage.status is empty".to_string(),
            ));
        }
        if billing_status.trim().is_empty() {
            return Err(crate::DataLayerError::UnexpectedValue(
                "usage.billing_status is empty".to_string(),
            ));
        }
        if !total_cost_usd.is_finite() || total_cost_usd < 0.0 {
            return Err(crate::DataLayerError::UnexpectedValue(
                "usage.total_cost_usd must be finite and non-negative".to_string(),
            ));
        }
        if !actual_total_cost_usd.is_finite() || actual_total_cost_usd < 0.0 {
            return Err(crate::DataLayerError::UnexpectedValue(
                "usage.actual_total_cost_usd must be finite and non-negative".to_string(),
            ));
        }

        Ok(Self {
            id,
            request_id,
            user_id,
            api_key_id,
            username,
            api_key_name,
            provider_name,
            model,
            target_model,
            provider_id,
            provider_endpoint_id,
            provider_api_key_id,
            request_type,
            api_format,
            api_family,
            endpoint_kind,
            endpoint_api_format,
            provider_api_family,
            provider_endpoint_kind,
            has_format_conversion,
            is_stream,
            client_family: None,
            input_tokens: parse_u64(input_tokens, "usage.input_tokens")?,
            output_tokens: parse_u64(output_tokens, "usage.output_tokens")?,
            total_tokens: parse_u64(total_tokens, "usage.total_tokens")?,
            cache_creation_input_tokens: 0,
            cache_creation_ephemeral_5m_input_tokens: 0,
            cache_creation_ephemeral_1h_input_tokens: 0,
            cache_read_input_tokens: 0,
            cache_creation_cost_usd: 0.0,
            cache_read_cost_usd: 0.0,
            output_price_per_1m: None,
            total_cost_usd,
            actual_total_cost_usd,
            status_code: parse_u16(status_code, "usage.status_code")?,
            error_message: None,
            error_category: super::policy::sanitize_usage_error_category(error_category),
            response_time_ms: parse_optional_u64(response_time_ms, "usage.response_time_ms")?,
            first_byte_time_ms: parse_optional_u64(first_byte_time_ms, "usage.first_byte_time_ms")?,
            status,
            billing_status,
            request_headers: None,
            request_body: None,
            request_body_ref: None,
            request_body_state: None,
            provider_request_headers: None,
            provider_request_body: None,
            provider_request_body_ref: None,
            provider_request_body_state: None,
            response_headers: None,
            response_body: None,
            response_body_ref: None,
            response_body_state: None,
            client_response_headers: None,
            client_response_body: None,
            client_response_body_ref: None,
            client_response_body_state: None,
            candidate_id: None,
            candidate_index: None,
            key_name: None,
            planner_kind: None,
            route_family: None,
            route_kind: None,
            execution_path: None,
            local_execution_runtime_miss_reason: None,
            request_metadata: None,
            created_at_unix_ms: parse_timestamp(created_at_unix_ms, "usage.created_at_unix_ms")?,
            updated_at_unix_secs: parse_timestamp(
                updated_at_unix_secs,
                "usage.updated_at_unix_secs",
            )?,
            finalized_at_unix_secs: finalized_at_unix_secs
                .map(|value| parse_timestamp(value, "usage.finalized_at_unix_secs"))
                .transpose()?,
        })
    }

    pub fn with_cache_input_tokens(
        mut self,
        cache_creation_input_tokens: u64,
        cache_read_input_tokens: u64,
    ) -> Self {
        self.cache_creation_input_tokens = cache_creation_input_tokens;
        self.cache_read_input_tokens = cache_read_input_tokens;
        self
    }

    fn request_metadata_object(&self) -> Option<&serde_json::Map<String, Value>> {
        self.request_metadata.as_ref().and_then(Value::as_object)
    }

    fn request_metadata_number(&self, key: &str) -> Option<f64> {
        self.request_metadata_object()
            .and_then(|metadata| metadata.get(key))
            .and_then(Value::as_f64)
            .filter(|value| value.is_finite())
    }

    fn request_metadata_u64(&self, key: &str) -> Option<u64> {
        self.request_metadata_object()
            .and_then(|metadata| metadata.get(key))
            .and_then(|value| {
                value
                    .as_u64()
                    .or_else(|| value.as_i64().and_then(|n| u64::try_from(n).ok()))
            })
    }

    fn request_metadata_bool(&self, key: &str) -> Option<bool> {
        self.request_metadata_object()
            .and_then(|metadata| metadata.get(key))
            .and_then(Value::as_bool)
    }

    fn request_metadata_string(&self, key: &str) -> Option<&str> {
        self.request_metadata_object()
            .and_then(|metadata| metadata.get(key))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|value| !value.is_empty())
    }

    pub fn request_metadata_client_family(&self) -> Option<&str> {
        usage_request_metadata_client_family(self.request_metadata.as_ref())
    }

    pub fn is_websocket(&self) -> bool {
        self.request_metadata_bool(WEBSOCKET_MODE_METADATA_KEY)
            .unwrap_or(false)
    }

    pub fn websocket_transport(&self) -> Option<&str> {
        self.request_metadata_string(WEBSOCKET_TRANSPORT_METADATA_KEY)
    }

    /// Returns whether this row may participate in token/cost accounting.
    /// Missing metadata is treated as available for backward compatibility.
    pub fn usage_available(&self) -> bool {
        self.request_metadata_bool(USAGE_AVAILABLE_METADATA_KEY)
            .unwrap_or(true)
    }

    /// Returns whether token usage can be safely converted into cost. Missing
    /// metadata remains eligible for backward compatibility.
    pub fn usage_pricing_available(&self) -> bool {
        self.request_metadata_bool(USAGE_PRICING_AVAILABLE_METADATA_KEY)
            .unwrap_or(true)
    }

    pub fn realtime_input_audio_tokens(&self) -> Option<u64> {
        self.request_metadata_object()
            .and_then(|metadata| metadata.get(REALTIME_SESSION_METADATA_KEY))
            .and_then(Value::as_object)
            .and_then(|session| session.get("input_audio_tokens"))
            .and_then(Value::as_u64)
    }

    pub fn realtime_output_audio_tokens(&self) -> Option<u64> {
        self.request_metadata_object()
            .and_then(|metadata| metadata.get(REALTIME_SESSION_METADATA_KEY))
            .and_then(Value::as_object)
            .and_then(|session| session.get("output_audio_tokens"))
            .and_then(Value::as_u64)
    }

    fn billing_snapshot_resolved_number(&self, key: &str) -> Option<f64> {
        self.request_metadata_object()
            .and_then(|metadata| metadata.get("billing_snapshot"))
            .and_then(Value::as_object)
            .and_then(|snapshot| snapshot.get("resolved_variables"))
            .and_then(Value::as_object)
            .and_then(|variables| variables.get(key))
            .and_then(Value::as_f64)
            .filter(|value| value.is_finite())
    }

    pub fn settlement_billing_snapshot_schema_version(&self) -> Option<&str> {
        self.request_metadata_string("billing_snapshot_schema_version")
    }

    pub fn settlement_billing_snapshot_status(&self) -> Option<&str> {
        self.request_metadata_string("billing_snapshot_status")
    }

    pub fn settlement_rate_multiplier(&self) -> Option<f64> {
        self.request_metadata_number("rate_multiplier")
    }

    /// Historical requests without a captured multiplier retain the original 1x rate.
    pub fn routing_group_billing_multiplier(&self) -> f64 {
        self.request_metadata_number(ROUTING_GROUP_BILLING_MULTIPLIER_METADATA_KEY)
            .filter(|value| value.is_finite() && *value >= 0.0)
            .unwrap_or(1.0)
    }

    /// Routing factor projection retained for callers inspecting this individual factor.
    pub fn routing_group_billing_cost(&self) -> Option<f64> {
        let cost = self.total_cost_usd * self.routing_group_billing_multiplier();
        cost.is_finite().then_some(cost)
    }

    pub fn billing_multiplier(&self) -> f64 {
        super::billing_multiplier_snapshot(self.request_metadata.as_ref())
            .ok()
            .flatten()
            .map(|snapshot| snapshot.multiplier())
            .unwrap_or(1.0)
    }

    /// Customer charge is independent of upstream Key cost. Legacy rows keep their
    /// original charge; no current configuration is consulted for historical usage.
    pub fn billing_cost(&self) -> Option<f64> {
        super::customer_pricing(self.request_metadata.as_ref())
            .ok()?
            .charge_usd(Some(self.total_cost_usd), Some(self.actual_total_cost_usd))
            .ok()
    }

    pub fn routing_group_id(&self) -> Option<&str> {
        self.request_metadata_string(ROUTING_GROUP_ID_METADATA_KEY)
    }

    pub fn routing_group_name(&self) -> Option<&str> {
        self.request_metadata_string(ROUTING_GROUP_NAME_METADATA_KEY)
    }

    pub fn settlement_is_free_tier(&self) -> Option<bool> {
        self.request_metadata_bool("is_free_tier")
    }

    pub fn settlement_input_price_per_1m(&self) -> Option<f64> {
        self.request_metadata_number("input_price_per_1m")
            .or_else(|| self.billing_snapshot_resolved_number("input_price_per_1m"))
    }

    pub fn settlement_output_price_per_1m(&self) -> Option<f64> {
        self.request_metadata_number("output_price_per_1m")
            .or_else(|| self.billing_snapshot_resolved_number("output_price_per_1m"))
            .or(self.output_price_per_1m)
    }

    pub fn settlement_cache_creation_price_per_1m(&self) -> Option<f64> {
        self.request_metadata_number("cache_creation_price_per_1m")
            .or_else(|| self.billing_snapshot_resolved_number("cache_creation_price_per_1m"))
    }

    pub fn settlement_cache_read_price_per_1m(&self) -> Option<f64> {
        self.request_metadata_number("cache_read_price_per_1m")
            .or_else(|| self.billing_snapshot_resolved_number("cache_read_price_per_1m"))
    }

    pub fn settlement_price_per_request(&self) -> Option<f64> {
        self.request_metadata_number("price_per_request")
            .or_else(|| self.billing_snapshot_resolved_number("price_per_request"))
    }

    pub fn trace_id(&self) -> Option<&str> {
        self.request_metadata_string("trace_id")
    }

    pub fn provider_reasoning_effort(&self) -> Option<String> {
        resolve_reasoning_effort_from_request_capture(
            self.provider_request_body.as_ref(),
            self.provider_request_body_state,
            self.request_metadata.as_ref(),
            PROVIDER_REASONING_EFFORT_METADATA_KEY,
        )
    }

    pub fn requested_reasoning_effort(&self) -> Option<String> {
        resolve_reasoning_effort_from_request_capture(
            self.request_body.as_ref(),
            self.request_body_state,
            self.request_metadata.as_ref(),
            REQUESTED_REASONING_EFFORT_METADATA_KEY,
        )
    }

    pub fn provider_service_tier(&self) -> Option<String> {
        resolve_provider_service_tier_from_request_capture(
            self.provider_request_body.as_ref(),
            self.provider_request_body_state,
            self.request_metadata.as_ref(),
        )
        .or_else(|| {
            // Lightweight list queries intentionally omit bodies and typed capture state. Their
            // request metadata was normalized before persistence and is the only available copy
            // of the final provider-request fact.
            if self.provider_request_body.is_none() && self.provider_request_body_state.is_none() {
                self.request_metadata_string(PROVIDER_SERVICE_TIER_METADATA_KEY)
                    .and_then(normalize_provider_service_tier)
            } else {
                None
            }
        })
    }

    pub fn provider_actual_service_tier(&self) -> Option<String> {
        self.request_metadata_string(PROVIDER_ACTUAL_SERVICE_TIER_METADATA_KEY)
            .and_then(normalize_provider_service_tier)
            .or_else(|| {
                extract_provider_actual_service_tier_from_response(self.response_body.as_ref())
            })
    }

    pub fn provider_response_model(&self) -> Option<String> {
        self.request_metadata_string(PROVIDER_RESPONSE_MODEL_METADATA_KEY)
            .and_then(normalize_provider_response_model)
    }

    pub fn provider_cache_ttl_minutes(&self) -> Option<i64> {
        resolve_provider_cache_ttl_minutes(
            self.endpoint_api_format
                .as_deref()
                .or(self.api_format.as_deref()),
            self.target_model.as_deref().or(Some(self.model.as_str())),
            Some(self.model.as_str()),
            self.provider_request_body.as_ref(),
        )
        .or_else(|| {
            extract_provider_cache_ttl_minutes_from_metadata(self.request_metadata.as_ref())
        })
    }

    pub fn body_ref(&self, field: UsageBodyField) -> Option<&str> {
        match field {
            UsageBodyField::RequestBody => self.request_body_ref.as_deref(),
            UsageBodyField::ProviderRequestBody => self.provider_request_body_ref.as_deref(),
            UsageBodyField::ResponseBody => self.response_body_ref.as_deref(),
            UsageBodyField::ClientResponseBody => self.client_response_body_ref.as_deref(),
        }
    }

    pub fn body_value(&self, field: UsageBodyField) -> Option<&Value> {
        match field {
            UsageBodyField::RequestBody => self.request_body.as_ref(),
            UsageBodyField::ProviderRequestBody => self.provider_request_body.as_ref(),
            UsageBodyField::ResponseBody => self.response_body.as_ref(),
            UsageBodyField::ClientResponseBody => self.client_response_body.as_ref(),
        }
    }

    pub fn body_state(&self, field: UsageBodyField) -> Option<UsageBodyCaptureState> {
        match field {
            UsageBodyField::RequestBody => self.request_body_state,
            UsageBodyField::ProviderRequestBody => self.provider_request_body_state,
            UsageBodyField::ResponseBody => self.response_body_state,
            UsageBodyField::ClientResponseBody => self.client_response_body_state,
        }
    }

    pub fn body_capture_result(
        &self,
        field: UsageBodyField,
        body: Option<&Value>,
    ) -> UsageBodyCaptureResult {
        resolve_usage_body_capture_result(
            self.body_state(field),
            body.is_some(),
            self.body_ref(field).is_some(),
        )
    }

    pub fn body_capture_json_entry(
        &self,
        field: UsageBodyField,
        body: Option<&Value>,
    ) -> serde_json::Map<String, Value> {
        self.body_capture_result(field, body)
            .as_json_entry(self.body_ref(field))
    }

    pub fn request_body_capture_json_entry(&self) -> serde_json::Map<String, Value> {
        let mut entry =
            self.body_capture_json_entry(UsageBodyField::RequestBody, self.request_body.as_ref());
        entry.insert(
            "capture_source".to_string(),
            Value::String(
                self.body_capture_result(UsageBodyField::RequestBody, self.request_body.as_ref())
                    .request_capture_source()
                    .to_string(),
            ),
        );
        entry
    }

    pub fn body_capture_json_object_for_fields(
        &self,
        fields: &[UsageBodyField],
    ) -> serde_json::Map<String, Value> {
        let mut object = serde_json::Map::new();
        for field in fields {
            let entry = match field {
                UsageBodyField::RequestBody => self.request_body_capture_json_entry(),
                other => self.body_capture_json_entry(*other, self.body_value(*other)),
            };
            object.insert(field.as_capture_key().to_string(), Value::Object(entry));
        }
        object
    }

    pub fn body_capture_json_for_fields(&self, fields: &[UsageBodyField]) -> Value {
        Value::Object(self.body_capture_json_object_for_fields(fields))
    }

    pub fn preferred_request_body_source_field(&self) -> Option<UsageBodyField> {
        if self
            .body_capture_result(
                UsageBodyField::ProviderRequestBody,
                self.body_value(UsageBodyField::ProviderRequestBody),
            )
            .available
        {
            Some(UsageBodyField::ProviderRequestBody)
        } else if self
            .body_capture_result(
                UsageBodyField::RequestBody,
                self.body_value(UsageBodyField::RequestBody),
            )
            .available
        {
            Some(UsageBodyField::RequestBody)
        } else {
            None
        }
    }

    pub fn curl_body_source(&self) -> &'static str {
        match self.preferred_request_body_source_field() {
            Some(UsageBodyField::ProviderRequestBody) => "provider_request",
            Some(UsageBodyField::RequestBody) => "request",
            _ => "unavailable",
        }
    }

    pub fn routing_candidate_id(&self) -> Option<&str> {
        self.candidate_id
            .as_deref()
            .or_else(|| self.request_metadata_string("candidate_id"))
    }

    pub fn routing_candidate_index(&self) -> Option<u64> {
        self.candidate_index
            .or_else(|| self.request_metadata_u64("candidate_index"))
    }

    pub fn has_fallback(&self) -> bool {
        self.routing_candidate_index()
            .is_some_and(|index| index > 0)
    }

    pub fn routing_key_name(&self) -> Option<&str> {
        self.key_name
            .as_deref()
            .or_else(|| self.request_metadata_string("key_name"))
    }

    pub fn routing_model_id(&self) -> Option<&str> {
        self.request_metadata_string("model_id")
    }

    pub fn routing_global_model_id(&self) -> Option<&str> {
        self.request_metadata_string("global_model_id")
    }

    pub fn routing_global_model_name(&self) -> Option<&str> {
        self.request_metadata_string("global_model_name")
    }

    pub fn routing_planner_kind(&self) -> Option<&str> {
        self.planner_kind
            .as_deref()
            .or_else(|| self.request_metadata_string("planner_kind"))
    }

    pub fn routing_route_family(&self) -> Option<&str> {
        self.route_family
            .as_deref()
            .or_else(|| self.request_metadata_string("route_family"))
    }

    pub fn routing_route_kind(&self) -> Option<&str> {
        self.route_kind
            .as_deref()
            .or_else(|| self.request_metadata_string("route_kind"))
    }

    pub fn routing_execution_path(&self) -> Option<&str> {
        self.execution_path
            .as_deref()
            .or_else(|| self.request_metadata_string("execution_path"))
    }

    pub fn routing_local_execution_runtime_miss_reason(&self) -> Option<&str> {
        self.local_execution_runtime_miss_reason
            .as_deref()
            .or_else(|| self.request_metadata_string("local_execution_runtime_miss_reason"))
    }

    pub fn routing_candidate_skip_reason(&self) -> Option<&str> {
        self.request_metadata_string(ROUTING_CANDIDATE_SKIP_REASON_METADATA_KEY)
    }

    pub fn routing_failure_diagnostic(&self) -> Option<&Value> {
        self.request_metadata_object()
            .and_then(|metadata| metadata.get(ROUTING_FAILURE_DIAGNOSTIC_METADATA_KEY))
            .filter(|value| value.is_object())
    }
}

#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct StoredProviderUsageWindow {
    pub provider_id: String,
    pub window_start_unix_secs: u64,
    pub total_requests: u64,
    pub successful_requests: u64,
    pub failed_requests: u64,
    pub avg_response_time_ms: f64,
    pub total_cost_usd: f64,
}

impl StoredProviderUsageWindow {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        provider_id: String,
        window_start_unix_secs: i64,
        total_requests: i64,
        successful_requests: i64,
        failed_requests: i64,
        avg_response_time_ms: f64,
        total_cost_usd: f64,
    ) -> Result<Self, crate::DataLayerError> {
        if provider_id.trim().is_empty() {
            return Err(crate::DataLayerError::UnexpectedValue(
                "provider usage window provider_id is empty".to_string(),
            ));
        }
        if !avg_response_time_ms.is_finite() || !total_cost_usd.is_finite() {
            return Err(crate::DataLayerError::UnexpectedValue(
                "provider usage window value is not finite".to_string(),
            ));
        }

        Ok(Self {
            provider_id,
            window_start_unix_secs: parse_timestamp(
                window_start_unix_secs,
                "provider_usage_tracking.window_start_unix_secs",
            )?,
            total_requests: parse_timestamp(
                total_requests,
                "provider_usage_tracking.total_requests",
            )?,
            successful_requests: parse_timestamp(
                successful_requests,
                "provider_usage_tracking.successful_requests",
            )?,
            failed_requests: parse_timestamp(
                failed_requests,
                "provider_usage_tracking.failed_requests",
            )?,
            avg_response_time_ms,
            total_cost_usd,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Default, serde::Serialize, serde::Deserialize)]
pub struct StoredProviderUsageSummary {
    pub total_requests: u64,
    pub successful_requests: u64,
    pub failed_requests: u64,
    pub avg_response_time_ms: f64,
    pub total_cost_usd: f64,
}

#[derive(Debug, Clone, PartialEq, Default, serde::Serialize, serde::Deserialize)]
pub struct StoredProviderApiKeyUsageSummary {
    pub provider_api_key_id: String,
    pub request_count: u64,
    pub total_tokens: u64,
    pub total_cost_usd: f64,
    pub last_used_at_unix_secs: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ProviderApiKeyWindowUsageRequest {
    pub provider_api_key_id: String,
    pub window_code: String,
    pub start_unix_secs: u64,
    pub end_unix_secs: u64,
}

#[derive(Debug, Clone, PartialEq, Default, serde::Serialize, serde::Deserialize)]
pub struct StoredProviderApiKeyWindowUsageSummary {
    pub provider_api_key_id: String,
    pub window_code: String,
    pub request_count: u64,
    pub total_tokens: u64,
    pub total_cost_usd: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UsageBodyCaptureState {
    None,
    Inline,
    Reference,
    Truncated,
    Disabled,
    Unavailable,
}

impl UsageBodyCaptureState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Inline => "inline",
            Self::Reference => "reference",
            Self::Truncated => "truncated",
            Self::Disabled => "disabled",
            Self::Unavailable => "unavailable",
        }
    }

    pub fn from_capture_parts(
        has_inline_body: bool,
        has_reference: bool,
        unavailable: bool,
    ) -> Self {
        if has_inline_body {
            Self::Inline
        } else if has_reference {
            Self::Reference
        } else if unavailable {
            Self::Unavailable
        } else {
            Self::None
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UsageBodyCaptureStorage {
    Inline,
    Reference,
    Truncated,
    Disabled,
    Unavailable,
    None,
    Missing,
}

impl UsageBodyCaptureStorage {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Inline => "inline",
            Self::Reference => "reference",
            Self::Truncated => "truncated",
            Self::Disabled => "disabled",
            Self::Unavailable => "unavailable",
            Self::None => "none",
            Self::Missing => "missing",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct UsageBodyCaptureResult {
    pub available: bool,
    pub storage: UsageBodyCaptureStorage,
    pub state: Option<UsageBodyCaptureState>,
}

impl UsageBodyCaptureResult {
    pub fn state_label(self) -> &'static str {
        self.state
            .map(UsageBodyCaptureState::as_str)
            .unwrap_or("legacy_unknown")
    }

    pub fn as_json_entry(self, body_ref: Option<&str>) -> serde_json::Map<String, Value> {
        let mut entry = serde_json::Map::new();
        entry.insert("available".to_string(), Value::Bool(self.available));
        entry.insert(
            "storage".to_string(),
            Value::String(self.storage.as_str().to_string()),
        );
        entry.insert(
            "state".to_string(),
            Value::String(self.state_label().to_string()),
        );
        if let Some(body_ref) = body_ref {
            entry.insert("body_ref".to_string(), Value::String(body_ref.to_string()));
        }
        entry
    }

    pub fn request_capture_source(self) -> &'static str {
        match self.state {
            Some(UsageBodyCaptureState::Reference) => "stored_reference",
            Some(UsageBodyCaptureState::Inline) => "stored_original",
            Some(UsageBodyCaptureState::Truncated) => "stored_truncated",
            Some(UsageBodyCaptureState::Disabled) => "disabled",
            Some(UsageBodyCaptureState::Unavailable) => "unavailable",
            Some(UsageBodyCaptureState::None) => "not_captured",
            None => match self.storage {
                UsageBodyCaptureStorage::Reference => "stored_reference",
                UsageBodyCaptureStorage::Inline => "stored_original",
                _ => "legacy_unknown",
            },
        }
    }
}

pub fn resolve_usage_body_capture_result(
    state: Option<UsageBodyCaptureState>,
    has_inline_body: bool,
    has_reference: bool,
) -> UsageBodyCaptureResult {
    let (available, storage) = match state {
        Some(UsageBodyCaptureState::Inline) => (true, UsageBodyCaptureStorage::Inline),
        Some(UsageBodyCaptureState::Reference) => (true, UsageBodyCaptureStorage::Reference),
        Some(UsageBodyCaptureState::Truncated) => (true, UsageBodyCaptureStorage::Truncated),
        Some(UsageBodyCaptureState::Disabled) => (false, UsageBodyCaptureStorage::Disabled),
        Some(UsageBodyCaptureState::Unavailable) => (false, UsageBodyCaptureStorage::Unavailable),
        Some(UsageBodyCaptureState::None) => (false, UsageBodyCaptureStorage::None),
        None if has_reference => (true, UsageBodyCaptureStorage::Reference),
        None if has_inline_body => (true, UsageBodyCaptureStorage::Inline),
        None => (false, UsageBodyCaptureStorage::Missing),
    };

    UsageBodyCaptureResult {
        available,
        storage,
        state,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UsageBodyField {
    RequestBody,
    ProviderRequestBody,
    ResponseBody,
    ClientResponseBody,
}

impl UsageBodyField {
    pub fn as_capture_key(&self) -> &'static str {
        match self {
            Self::RequestBody => "request",
            Self::ProviderRequestBody => "provider_request",
            Self::ResponseBody => "response",
            Self::ClientResponseBody => "client_response",
        }
    }

    pub fn as_ref_key(&self) -> &'static str {
        match self {
            Self::RequestBody => "request_body_ref",
            Self::ProviderRequestBody => "provider_request_body_ref",
            Self::ResponseBody => "response_body_ref",
            Self::ClientResponseBody => "client_response_body_ref",
        }
    }

    pub fn as_storage_field(&self) -> &'static str {
        match self {
            Self::RequestBody => "request_body",
            Self::ProviderRequestBody => "provider_request_body",
            Self::ResponseBody => "response_body",
            Self::ClientResponseBody => "client_response_body",
        }
    }

    pub fn from_storage_field(value: &str) -> Option<Self> {
        match value {
            "request_body" => Some(Self::RequestBody),
            "provider_request_body" => Some(Self::ProviderRequestBody),
            "response_body" => Some(Self::ResponseBody),
            "client_response_body" => Some(Self::ClientResponseBody),
            _ => None,
        }
    }
}

pub fn usage_body_ref(request_id: &str, field: UsageBodyField) -> String {
    format!("usage://request/{request_id}/{}", field.as_storage_field())
}

pub fn parse_usage_body_ref(body_ref: &str) -> Option<(String, UsageBodyField)> {
    let body_ref = body_ref.trim();
    let prefix = "usage://request/";
    let suffix = body_ref.strip_prefix(prefix)?;
    let (request_id, field) = suffix.rsplit_once('/')?;
    let request_id = request_id.trim();
    if request_id.is_empty() {
        return None;
    }
    Some((
        request_id.to_string(),
        UsageBodyField::from_storage_field(field.trim())?,
    ))
}

pub fn canonical_usage_body_ref_for(
    body_ref: &str,
    expected_request_id: &str,
    expected_field: UsageBodyField,
) -> Option<String> {
    parse_usage_body_ref(body_ref)
        .filter(|(request_id, field)| request_id == expected_request_id && *field == expected_field)
        .map(|(request_id, field)| usage_body_ref(&request_id, field))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StoredUsageBodyPayload {
    Gzip(Vec<u8>),
    Json(Vec<u8>),
}

/// Repository write model for a single usage aggregate.
///
/// Request/response headers and bodies here are capture inputs that the repository persists into
/// the dedicated HTTP audit/body stores. Deprecated mirror columns on `public.usage` remain in the
/// schema for compatibility only and are not the intended long-term destination for new writes.
#[derive(Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct UpsertUsageRecord {
    pub request_id: String,
    pub user_id: Option<String>,
    pub api_key_id: Option<String>,
    // Legacy display-cache mirrors on `public.usage`. Repository write paths strip these so new
    // values do not keep populating the deprecated columns.
    pub username: Option<String>,
    pub api_key_name: Option<String>,
    pub provider_name: String,
    pub model: String,
    pub target_model: Option<String>,
    pub provider_id: Option<String>,
    pub provider_endpoint_id: Option<String>,
    pub provider_api_key_id: Option<String>,
    pub request_type: Option<String>,
    pub api_format: Option<String>,
    pub api_family: Option<String>,
    pub endpoint_kind: Option<String>,
    pub endpoint_api_format: Option<String>,
    pub provider_api_family: Option<String>,
    pub provider_endpoint_kind: Option<String>,
    pub has_format_conversion: Option<bool>,
    pub is_stream: Option<bool>,
    pub input_tokens: Option<u64>,
    pub output_tokens: Option<u64>,
    pub total_tokens: Option<u64>,
    pub cache_creation_input_tokens: Option<u64>,
    pub cache_creation_ephemeral_5m_input_tokens: Option<u64>,
    pub cache_creation_ephemeral_1h_input_tokens: Option<u64>,
    pub cache_read_input_tokens: Option<u64>,
    pub cache_creation_cost_usd: Option<f64>,
    pub cache_read_cost_usd: Option<f64>,
    pub output_price_per_1m: Option<f64>,
    pub total_cost_usd: Option<f64>,
    pub actual_total_cost_usd: Option<f64>,
    pub status_code: Option<u16>,
    pub error_message: Option<String>,
    pub error_category: Option<String>,
    pub response_time_ms: Option<u64>,
    pub first_byte_time_ms: Option<u64>,
    pub status: String,
    // Settlement state is also projected into `public.usage_settlement_snapshots`; the base usage
    // row mirror exists for compatibility and indexing until a later schema cleanup.
    pub billing_status: String,
    // HTTP capture payload. Canonical persistence goes through `usage_http_audits` and
    // `usage_body_blobs`; any remaining `public.usage` body/header columns are compatibility-only.
    pub request_headers: Option<Value>,
    pub request_body: Option<Value>,
    pub request_body_ref: Option<String>,
    pub request_body_state: Option<UsageBodyCaptureState>,
    pub provider_request_headers: Option<Value>,
    pub provider_request_body: Option<Value>,
    pub provider_request_body_ref: Option<String>,
    pub provider_request_body_state: Option<UsageBodyCaptureState>,
    pub response_headers: Option<Value>,
    pub response_body: Option<Value>,
    pub response_body_ref: Option<String>,
    pub response_body_state: Option<UsageBodyCaptureState>,
    pub client_response_headers: Option<Value>,
    pub client_response_body: Option<Value>,
    pub client_response_body_ref: Option<String>,
    pub client_response_body_state: Option<UsageBodyCaptureState>,
    pub candidate_id: Option<String>,
    pub candidate_index: Option<u64>,
    pub key_name: Option<String>,
    pub planner_kind: Option<String>,
    pub route_family: Option<String>,
    pub route_kind: Option<String>,
    pub execution_path: Option<String>,
    pub local_execution_runtime_miss_reason: Option<String>,
    pub request_metadata: Option<Value>,
    pub finalized_at_unix_secs: Option<u64>,
    pub created_at_unix_ms: Option<u64>,
    pub updated_at_unix_secs: u64,
    #[doc(hidden)]
    #[serde(skip)]
    pub capture_retention: super::UsageCaptureRetention,
}

impl Clone for UpsertUsageRecord {
    fn clone(&self) -> Self {
        let (capture_retention, retain_bodies) = self.capture_retention.clone_for_bodies(|| {
            [
                &self.request_body,
                &self.provider_request_body,
                &self.response_body,
                &self.client_response_body,
            ]
            .into_iter()
            .flatten()
            .fold(0usize, |bytes, body| {
                bytes
                    .saturating_add(std::mem::size_of::<Value>())
                    .saturating_add(super::usage_json_heap_estimate(body))
            })
        });
        let mut cloned = Self {
            request_id: self.request_id.clone(),
            user_id: self.user_id.clone(),
            api_key_id: self.api_key_id.clone(),
            username: self.username.clone(),
            api_key_name: self.api_key_name.clone(),
            provider_name: self.provider_name.clone(),
            model: self.model.clone(),
            target_model: self.target_model.clone(),
            provider_id: self.provider_id.clone(),
            provider_endpoint_id: self.provider_endpoint_id.clone(),
            provider_api_key_id: self.provider_api_key_id.clone(),
            request_type: self.request_type.clone(),
            api_format: self.api_format.clone(),
            api_family: self.api_family.clone(),
            endpoint_kind: self.endpoint_kind.clone(),
            endpoint_api_format: self.endpoint_api_format.clone(),
            provider_api_family: self.provider_api_family.clone(),
            provider_endpoint_kind: self.provider_endpoint_kind.clone(),
            has_format_conversion: self.has_format_conversion,
            is_stream: self.is_stream,
            input_tokens: self.input_tokens,
            output_tokens: self.output_tokens,
            total_tokens: self.total_tokens,
            cache_creation_input_tokens: self.cache_creation_input_tokens,
            cache_creation_ephemeral_5m_input_tokens: self.cache_creation_ephemeral_5m_input_tokens,
            cache_creation_ephemeral_1h_input_tokens: self.cache_creation_ephemeral_1h_input_tokens,
            cache_read_input_tokens: self.cache_read_input_tokens,
            cache_creation_cost_usd: self.cache_creation_cost_usd,
            cache_read_cost_usd: self.cache_read_cost_usd,
            output_price_per_1m: self.output_price_per_1m,
            total_cost_usd: self.total_cost_usd,
            actual_total_cost_usd: self.actual_total_cost_usd,
            status_code: self.status_code,
            error_message: self.error_message.clone(),
            error_category: self.error_category.clone(),
            response_time_ms: self.response_time_ms,
            first_byte_time_ms: self.first_byte_time_ms,
            status: self.status.clone(),
            billing_status: self.billing_status.clone(),
            request_headers: self.request_headers.clone(),
            request_body: retain_bodies.then(|| self.request_body.clone()).flatten(),
            request_body_ref: self.request_body_ref.clone(),
            request_body_state: self.request_body_state,
            provider_request_headers: self.provider_request_headers.clone(),
            provider_request_body: retain_bodies
                .then(|| self.provider_request_body.clone())
                .flatten(),
            provider_request_body_ref: self.provider_request_body_ref.clone(),
            provider_request_body_state: self.provider_request_body_state,
            response_headers: self.response_headers.clone(),
            response_body: retain_bodies.then(|| self.response_body.clone()).flatten(),
            response_body_ref: self.response_body_ref.clone(),
            response_body_state: self.response_body_state,
            client_response_headers: self.client_response_headers.clone(),
            client_response_body: retain_bodies
                .then(|| self.client_response_body.clone())
                .flatten(),
            client_response_body_ref: self.client_response_body_ref.clone(),
            client_response_body_state: self.client_response_body_state,
            candidate_id: self.candidate_id.clone(),
            candidate_index: self.candidate_index,
            key_name: self.key_name.clone(),
            planner_kind: self.planner_kind.clone(),
            route_family: self.route_family.clone(),
            route_kind: self.route_kind.clone(),
            execution_path: self.execution_path.clone(),
            local_execution_runtime_miss_reason: self.local_execution_runtime_miss_reason.clone(),
            request_metadata: self.request_metadata.clone(),
            finalized_at_unix_secs: self.finalized_at_unix_secs,
            created_at_unix_ms: self.created_at_unix_ms,
            updated_at_unix_secs: self.updated_at_unix_secs,
            capture_retention,
        };
        if !retain_bodies {
            for (present, key, state) in [
                (
                    self.request_body.is_some(),
                    "request",
                    &mut cloned.request_body_state,
                ),
                (
                    self.provider_request_body.is_some(),
                    "provider_request",
                    &mut cloned.provider_request_body_state,
                ),
                (
                    self.response_body.is_some(),
                    "response",
                    &mut cloned.response_body_state,
                ),
                (
                    self.client_response_body.is_some(),
                    "client_response",
                    &mut cloned.client_response_body_state,
                ),
            ] {
                if present
                    && !matches!(
                        state,
                        Some(
                            UsageBodyCaptureState::None
                                | UsageBodyCaptureState::Disabled
                                | UsageBodyCaptureState::Unavailable
                        )
                    )
                {
                    *state = Some(UsageBodyCaptureState::Truncated);
                    super::mark_usage_capture_memory_omitted(&mut cloned.request_metadata, key);
                }
            }
        }
        cloned
    }
}

impl UpsertUsageRecord {
    pub fn validate(&self) -> Result<(), crate::DataLayerError> {
        if self.request_id.trim().is_empty() {
            return Err(crate::DataLayerError::InvalidInput(
                "usage upsert request_id cannot be empty".to_string(),
            ));
        }
        if self.provider_name.trim().is_empty() {
            return Err(crate::DataLayerError::InvalidInput(
                "usage upsert provider_name cannot be empty".to_string(),
            ));
        }
        if self.model.trim().is_empty() {
            return Err(crate::DataLayerError::InvalidInput(
                "usage upsert model cannot be empty".to_string(),
            ));
        }
        if !matches!(
            self.status.as_str(),
            "pending" | "streaming" | "completed" | "failed" | "cancelled"
        ) {
            return Err(crate::DataLayerError::InvalidInput(format!(
                "invalid usage upsert status: {}",
                self.status
            )));
        }
        if !matches!(
            self.billing_status.as_str(),
            "pending" | "settled" | "void" | "insufficient_quota"
        ) {
            return Err(crate::DataLayerError::InvalidInput(format!(
                "invalid usage upsert billing_status: {}",
                self.billing_status
            )));
        }
        if let Some(value) = self.total_cost_usd {
            if !value.is_finite() || value < 0.0 {
                return Err(crate::DataLayerError::InvalidInput(
                    "usage upsert total_cost_usd must be finite and non-negative".to_string(),
                ));
            }
        }
        if let Some(value) = self.cache_creation_cost_usd {
            if !value.is_finite() || value < 0.0 {
                return Err(crate::DataLayerError::InvalidInput(
                    "usage upsert cache_creation_cost_usd must be finite and non-negative"
                        .to_string(),
                ));
            }
        }
        if let Some(value) = self.cache_read_cost_usd {
            if !value.is_finite() || value < 0.0 {
                return Err(crate::DataLayerError::InvalidInput(
                    "usage upsert cache_read_cost_usd must be finite and non-negative".to_string(),
                ));
            }
        }
        if let Some(value) = self.output_price_per_1m {
            if !value.is_finite() || value < 0.0 {
                return Err(crate::DataLayerError::InvalidInput(
                    "usage upsert output_price_per_1m must be finite and non-negative".to_string(),
                ));
            }
        }
        if let Some(value) = self.actual_total_cost_usd {
            if !value.is_finite() || value < 0.0 {
                return Err(crate::DataLayerError::InvalidInput(
                    "usage upsert actual_total_cost_usd must be finite and non-negative"
                        .to_string(),
                ));
            }
        }
        Ok(())
    }
}

pub fn usage_request_metadata_client_family(value: Option<&Value>) -> Option<&str> {
    let metadata = value.and_then(Value::as_object)?;
    metadata
        .get("client_session_affinity")
        .and_then(Value::as_object)
        .and_then(|affinity| affinity.get("client_family"))
        .and_then(Value::as_str)
        .or_else(|| metadata.get("client_family").and_then(Value::as_str))
        .map(str::trim)
        .filter(|value| !value.is_empty())
}

fn parse_u64(value: i32, field_name: &str) -> Result<u64, crate::DataLayerError> {
    u64::try_from(value).map_err(|_| {
        crate::DataLayerError::UnexpectedValue(format!("invalid {field_name}: {value}"))
    })
}

fn parse_optional_u64(
    value: Option<i32>,
    field_name: &str,
) -> Result<Option<u64>, crate::DataLayerError> {
    value
        .map(|value| {
            u64::try_from(value).map_err(|_| {
                crate::DataLayerError::UnexpectedValue(format!("invalid {field_name}: {value}"))
            })
        })
        .transpose()
}

fn parse_u16(value: Option<i32>, field_name: &str) -> Result<Option<u16>, crate::DataLayerError> {
    value
        .map(|value| {
            u16::try_from(value).map_err(|_| {
                crate::DataLayerError::UnexpectedValue(format!("invalid {field_name}: {value}"))
            })
        })
        .transpose()
}

fn parse_timestamp(value: i64, field_name: &str) -> Result<u64, crate::DataLayerError> {
    u64::try_from(value).map_err(|_| {
        crate::DataLayerError::UnexpectedValue(format!("invalid {field_name}: {value}"))
    })
}

#[cfg(test)]
mod tests;
