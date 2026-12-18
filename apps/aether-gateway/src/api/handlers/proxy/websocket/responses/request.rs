//! Responses WebSocket request normalization and model-selection helpers.
//!
//! These functions translate client protocol events into the HTTP-shaped
//! planning input and provider `response.create` events. They deliberately do
//! not depend on connection state or perform I/O.

use axum::http::header::{AUTHORIZATION, CONNECTION, CONTENT_TYPE, UPGRADE};
use axum::http::Method;
use serde_json::Value;
use sha2::Digest as _;

use crate::api::handlers::proxy::websocket::ingress::WebSocketRequestContext;
use crate::api::headers::request_origin_from_headers_and_remote_addr;
use crate::execution::serving::{AiExecutionDecision, ResponsesWebSocketBodyNormalization};
use crate::privacy::RedactionSessionSlot;

/// Model identifiers are copied into planner diagnostics. Bound them before
/// any planning/logging so a single 16 MiB WebSocket frame cannot amplify into
/// repeated multi-megabyte log records.
pub(super) const MAX_RESPONSES_WEBSOCKET_MODEL_BYTES: usize = 256;
/// Response IDs are opaque, but bounding their wire size prevents an
/// untrusted first frame from creating unbounded registry/hash work.
pub(super) const MAX_RESPONSES_WEBSOCKET_RESPONSE_ID_BYTES: usize = 256;

/// The static Responses Lite prefix already stored in a response chain.
///
/// Codex normally sends only the incremental input on a WebSocket
/// continuation. Some compatible clients repeat the current top-level tools
/// and instructions, while others repeat the Lite synthetic input prefix. We
/// retain the first turn's effective configuration so repeated copies can be
/// removed without silently discarding an actual configuration change.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(super) struct ResponsesLiteStaticConfig {
    tools_sha256: [u8; 32],
    instructions_sha256: [u8; 32],
}

impl Default for ResponsesLiteStaticConfig {
    fn default() -> Self {
        Self {
            tools_sha256: responses_lite_static_value_sha256(&Value::Array(Vec::new())),
            instructions_sha256: responses_lite_static_bytes_sha256(b""),
        }
    }
}

#[derive(Debug, Default)]
struct ResponsesLiteStaticConfigObservation {
    tools: Option<Value>,
    instructions: Option<String>,
    leading_input_items: usize,
}

impl ResponsesLiteStaticConfig {
    pub(super) fn from_response_create(event: &Value) -> Self {
        let observation = observe_responses_lite_static_config(event).unwrap_or_default();
        let tools = observation
            .tools
            .unwrap_or_else(|| Value::Array(Vec::new()));
        let instructions = observation.instructions.unwrap_or_default();
        Self {
            tools_sha256: responses_lite_static_value_sha256(&tools),
            instructions_sha256: responses_lite_static_bytes_sha256(instructions.as_bytes()),
        }
    }
}

fn responses_lite_static_bytes_sha256(value: &[u8]) -> [u8; 32] {
    sha2::Sha256::digest(value).into()
}

fn responses_lite_static_value_sha256(value: &Value) -> [u8; 32] {
    let mut digest = sha2::Sha256::new();
    update_responses_lite_static_digest(&mut digest, value);
    digest.finalize().into()
}

fn update_responses_lite_static_length(digest: &mut sha2::Sha256, length: usize) {
    let length = u64::try_from(length).expect("JSON values cannot exceed the u64 hash domain");
    digest.update(length.to_be_bytes());
}

fn update_responses_lite_static_digest(digest: &mut sha2::Sha256, value: &Value) {
    match value {
        Value::Null => digest.update(b"n"),
        Value::Bool(value) => digest.update(if *value { b"t" } else { b"f" }),
        Value::Number(value) => {
            digest.update(b"d");
            digest.update(value.to_string().as_bytes());
            digest.update(b";");
        }
        Value::String(value) => {
            digest.update(b"s");
            update_responses_lite_static_length(digest, value.len());
            digest.update(value.as_bytes());
        }
        Value::Array(values) => {
            digest.update(b"[");
            update_responses_lite_static_length(digest, values.len());
            for value in values {
                update_responses_lite_static_digest(digest, value);
            }
            digest.update(b"]");
        }
        Value::Object(values) => {
            digest.update(b"{");
            update_responses_lite_static_length(digest, values.len());
            let mut keys = values.keys().collect::<Vec<_>>();
            keys.sort_unstable();
            for key in keys {
                update_responses_lite_static_length(digest, key.len());
                digest.update(key.as_bytes());
                update_responses_lite_static_digest(digest, &values[key]);
            }
            digest.update(b"}");
        }
    }
}

fn is_responses_lite_additional_tools_item(item: &Value) -> bool {
    item.get("type").and_then(Value::as_str) == Some("additional_tools")
        && item.get("role").and_then(Value::as_str) == Some("developer")
        && item.get("tools").is_some_and(Value::is_array)
}

fn responses_lite_instruction_text(item: &Value) -> Option<&str> {
    (item.get("type").and_then(Value::as_str) == Some("message")
        && item.get("role").and_then(Value::as_str) == Some("developer"))
    .then(|| {
        item.get("content")
            .and_then(Value::as_array)
            .filter(|content| content.len() == 1)
            .and_then(|content| content[0].as_object())
            .filter(|content| content.get("type").and_then(Value::as_str) == Some("input_text"))
            .and_then(|content| content.get("text"))
            .and_then(Value::as_str)
    })
    .flatten()
}

fn normalize_responses_lite_tools(value: &Value) -> Result<Value, &'static str> {
    match value {
        Value::Null => Ok(Value::Array(Vec::new())),
        Value::Array(tools) => Ok(Value::Array(
            tools
                .iter()
                .filter(|tool| {
                    crate::execution::serving::codex_responses_lite_tool_is_client_executed(tool)
                })
                .cloned()
                .collect(),
        )),
        _ => Err("invalid_response_create_tools"),
    }
}

fn normalize_responses_lite_instructions(value: &Value) -> Result<String, &'static str> {
    match value {
        Value::Null => Ok(String::new()),
        Value::String(value) => Ok(value.clone()),
        _ => Err("invalid_response_create_instructions"),
    }
}

fn observe_responses_lite_static_config(
    event: &Value,
) -> Result<ResponsesLiteStaticConfigObservation, &'static str> {
    let object = event.as_object().ok_or("invalid_response_create")?;
    let mut observation = ResponsesLiteStaticConfigObservation::default();

    if let Some(tools) = object.get("tools") {
        observation.tools = Some(normalize_responses_lite_tools(tools)?);
    }
    if let Some(instructions) = object.get("instructions") {
        observation.instructions = Some(normalize_responses_lite_instructions(instructions)?);
    }

    let Some(input) = object.get("input").and_then(Value::as_array) else {
        return Ok(observation);
    };
    let mut consumed_leading_instruction = false;
    while input
        .get(observation.leading_input_items)
        .is_some_and(is_responses_lite_additional_tools_item)
    {
        let additional_tools = &input[observation.leading_input_items];
        observation.leading_input_items += 1;
        let tools = normalize_responses_lite_tools(&additional_tools["tools"])?;
        if observation.tools.as_ref().is_some_and(|existing| {
            responses_lite_static_value_sha256(existing)
                != responses_lite_static_value_sha256(&tools)
        }) {
            return Err("responses_lite_static_tools_conflict");
        }
        observation.tools = Some(tools);
        if let Some(instructions) = input
            .get(observation.leading_input_items)
            .and_then(responses_lite_instruction_text)
        {
            observation.leading_input_items += 1;
            consumed_leading_instruction = true;
            if observation
                .instructions
                .as_deref()
                .is_some_and(|existing| existing != instructions)
            {
                return Err("responses_lite_static_instructions_conflict");
            }
            observation.instructions = Some(instructions.to_string());
        }
    }
    // A Lite request may contain instructions without any client-executed
    // tools. Its normalized prefix then starts directly with the synthetic
    // developer message, which must be inherited just like the two-item
    // additional_tools + instructions prefix.
    if !consumed_leading_instruction {
        if let Some(instructions) = input
            .get(observation.leading_input_items)
            .and_then(responses_lite_instruction_text)
        {
            observation.leading_input_items += 1;
            if observation
                .instructions
                .as_deref()
                .is_some_and(|existing| existing != instructions)
            {
                return Err("responses_lite_static_instructions_conflict");
            }
            observation.instructions = Some(instructions.to_string());
        }
    }
    Ok(observation)
}

/// Removes a repeated Responses Lite static prefix from a continuation.
///
/// A changed prefix cannot safely be appended to the stored history: doing so
/// is the context-growth bug this path prevents, and the Lite backend has no
/// request primitive that erases the previous synthetic item. Match Codex's
/// own transport behavior by requiring a new response chain when request
/// properties change instead of silently retaining stale tools/instructions.
pub(super) fn prepare_responses_lite_continuation(
    event: &Value,
    stored: &ResponsesLiteStaticConfig,
) -> Result<Value, &'static str> {
    let observation = observe_responses_lite_static_config(event)?;
    if observation
        .tools
        .as_ref()
        .is_some_and(|tools| responses_lite_static_value_sha256(tools) != stored.tools_sha256)
        || observation
            .instructions
            .as_ref()
            .is_some_and(|instructions| {
                responses_lite_static_bytes_sha256(instructions.as_bytes())
                    != stored.instructions_sha256
            })
    {
        return Err("responses_lite_continuation_static_config_changed");
    }

    let mut prepared = event.clone();
    let object = prepared.as_object_mut().ok_or("invalid_response_create")?;
    object.remove("tools");
    object.remove("instructions");
    if observation.leading_input_items > 0 {
        let input = object
            .get_mut("input")
            .and_then(Value::as_array_mut)
            .ok_or("invalid_response_create_input")?;
        input.drain(..observation.leading_input_items);
    }
    Ok(prepared)
}

pub(super) fn validated_response_create_model(value: &Value) -> Result<&str, &'static str> {
    let Some(model) = value
        .as_str()
        .map(str::trim)
        .filter(|model| !model.is_empty())
    else {
        return Err("invalid_response_create_model");
    };
    if model.len() > MAX_RESPONSES_WEBSOCKET_MODEL_BYTES {
        return Err("invalid_response_create_model");
    }
    Ok(model)
}

/// 把一条 WebSocket turn 还原成 planner 需要的 HTTP 形状请求头部。
///
/// 这里必须和 HTTP 前门（`api/handlers/proxy/mod.rs`）保持同一份 extension 契约：
/// planner 只在 `parts.extensions` 里拿到 `RedactionSessionSlot` 时才做请求脱敏
/// （`execution/serving/planner/redaction.rs`），少插这一项等于整条 WS 链路静默绕过
/// 已启用的 PII 脱敏。
pub(super) fn build_planning_parts(context: &WebSocketRequestContext) -> http::request::Parts {
    let mut request = http::Request::builder()
        .method(Method::POST)
        .uri(context.uri.clone())
        .body(())
        .expect("a validated request URI should build planning request parts");
    let headers = request.headers_mut();
    *headers = context.headers.clone();
    headers.remove(AUTHORIZATION);
    headers.remove("x-api-key");
    headers.remove("api-key");
    headers.remove("x-goog-api-key");
    headers.remove(CONNECTION);
    headers.remove(UPGRADE);
    headers.remove("sec-websocket-key");
    headers.remove("sec-websocket-version");
    headers.remove("sec-websocket-protocol");
    headers.remove("sec-websocket-extensions");
    headers.insert(
        CONTENT_TYPE,
        http::HeaderValue::from_static("application/json"),
    );
    request
        .extensions_mut()
        .insert(request_origin_from_headers_and_remote_addr(
            &context.headers,
            &context.remote_addr,
        ));
    // slot 必须每个 turn 新建，不能按连接复用：planner 侧的请求脱敏缓存键是
    // `{format:?}:{body_json 指针地址}`（`execution/serving/planner/redaction.rs`），
    // 连接级复用同一个 slot 时，上一轮 client_event 释放后这一轮的 `Value` 很可能
    // 落在同一地址，会命中上一轮缓存，把上一轮的脱敏 body 当成这一轮的发出去。
    // 每个 `response.create` 本身就是独立计费/审计请求，per-turn 也正好对应
    // HTTP 前门「一个请求一个 slot」的语义。
    request
        .extensions_mut()
        .insert(RedactionSessionSlot::default());
    request.into_parts().0
}

pub(super) fn planned_response_create_event(
    decision: &AiExecutionDecision,
    normalization: &ResponsesWebSocketBodyNormalization,
    fallback: &Value,
) -> Result<String, &'static str> {
    let event = decision
        .provider_request_body
        .clone()
        .unwrap_or_else(|| fallback.clone());
    finish_response_create_event(event, fallback, normalization)
}

/// Restores the WebSocket protocol framing that provider-body normalization is
/// not aware of.
///
/// `previous_response_id` is on the Codex unsupported-field list, Codex HTTP
/// normalization may force `store`, and `generate` is not an HTTP body option
/// at all. Those fields are WebSocket protocol state. `store` and `generate`
/// may still be owned by an endpoint body rule, but lineage is security state:
/// the final `previous_response_id` must be exactly the client value whose
/// ownership the session validated. A body rule may neither replace nor inject
/// an opaque response ID after that check.
/// `stream`/`background` go the other way: the normalizer inserts `stream`, and
/// the WebSocket protocol has no use for it. Named `stream_id` lanes are not
/// yet exposed by Aether, so provider rules cannot inject one behind the
/// default-lane validator.
fn finish_response_create_event(
    mut event: Value,
    client_event: &Value,
    normalization: &ResponsesWebSocketBodyNormalization,
) -> Result<String, &'static str> {
    let object = event
        .as_object_mut()
        .ok_or("responses_websocket_request_invalid")?;
    object.insert(
        "type".to_string(),
        Value::String("response.create".to_string()),
    );
    for field in ["store", "generate"] {
        if !normalization.body_rules_handle_websocket_field(client_event, field) {
            if let Some(value) = client_event.get(field) {
                object.insert(field.to_string(), value.clone());
            }
        }
    }
    match client_event.get("previous_response_id") {
        Some(value) => {
            object.insert("previous_response_id".to_string(), value.clone());
        }
        None => {
            object.remove("previous_response_id");
        }
    }
    object.remove("stream");
    object.remove("background");
    object.remove("stream_id");
    serde_json::to_string(&event).map_err(|_| "responses_websocket_request_invalid")
}

pub(super) fn response_create_has_previous_response_id(event: &Value) -> bool {
    event
        .get("previous_response_id")
        .and_then(Value::as_str)
        .is_some_and(|value| !value.trim().is_empty())
}

pub(super) fn validate_response_create_previous_response_id(
    event: &Value,
) -> Result<(), &'static str> {
    match event.get("previous_response_id") {
        None | Some(Value::Null) => Ok(()),
        Some(Value::String(value))
            if !value.trim().is_empty()
                && value.len() <= MAX_RESPONSES_WEBSOCKET_RESPONSE_ID_BYTES =>
        {
            Ok(())
        }
        Some(_) => Err("invalid_response_create_previous_response_id"),
    }
}

/// Returns a named lane only after the complete public `stream_id` grammar has
/// been checked. This is the sole source for reflecting a request-scoped lane
/// into gateway-generated error events.
pub(super) fn validated_named_stream_id(event: &Value) -> Option<&str> {
    let stream_id = event.get("stream_id")?.as_str()?;
    (!stream_id.is_empty()
        && stream_id.len() <= 256
        && stream_id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-' | b'.')))
    .then_some(stream_id)
}

/// Aether currently owns one logical turn for each physical Responses socket.
///
/// OpenAI's named `stream_id` lanes require per-lane turn state, FIFO queues,
/// usage settlement, timeouts, and gateway-generated error routing. Silently
/// dropping the field would merge independent conversations into the default
/// lane, so fail closed until that complete multiplexing contract is present.
pub(super) fn validate_response_create_stream_id_support(
    event: &Value,
) -> Result<(), &'static str> {
    if event.get("stream_id").is_none() {
        return Ok(());
    }
    if validated_named_stream_id(event).is_none() {
        return Err("invalid_response_create_stream_id");
    }
    Err("responses_websocket_named_stream_unsupported")
}

pub(super) fn changed_followup_response_create_model(
    event: &Value,
    current_client_model: &str,
) -> Result<Option<String>, &'static str> {
    let Some(object) = event.as_object() else {
        return Err("invalid_response_create");
    };
    let Some(model) = object.get("model") else {
        return Ok(None);
    };
    let model = validated_response_create_model(model)?;
    if model.eq_ignore_ascii_case(current_client_model) {
        Ok(None)
    } else {
        Ok(Some(model.to_string()))
    }
}

pub(super) fn response_create_model_or_current(
    event: &mut Value,
    current_client_model: &str,
) -> Result<String, &'static str> {
    let Some(object) = event.as_object_mut() else {
        return Err("invalid_response_create");
    };
    let Some(model) = object.get("model") else {
        object.insert(
            "model".to_string(),
            Value::String(current_client_model.to_string()),
        );
        return Ok(current_client_model.to_string());
    };
    let model = validated_response_create_model(model)?;
    let model = model.to_string();
    object.insert("model".to_string(), Value::String(model.clone()));
    Ok(model)
}

pub(super) fn provider_model_from_decision(decision: &AiExecutionDecision) -> Option<String> {
    decision
        .provider_request_body
        .as_ref()
        .and_then(|body| body.get("model"))
        .and_then(Value::as_str)
        .or(decision.mapped_model.as_deref())
        .map(str::trim)
        .filter(|model| !model.is_empty())
        .map(str::to_string)
}

/// Returns the effective Codex contract after body rules, routing mutations,
/// model directives, and terminal header convergence have all run.
///
/// Model capability alone is insufficient: a non-null `context_management`
/// request deliberately disables Responses Lite for that turn. The protected
/// Lite header is emitted from the final provider body, so it is the stable
/// contract marker retained by a WebSocket binding.
pub(super) fn planned_request_uses_codex_responses_lite(
    decision: &AiExecutionDecision,
    normalization: &ResponsesWebSocketBodyNormalization,
) -> bool {
    let decision_is_codex_responses = decision
        .provider_type
        .as_deref()
        .is_some_and(|value| value.trim().eq_ignore_ascii_case("codex"))
        && decision
            .provider_api_format
            .as_deref()
            .is_some_and(crate::execution::serving::is_openai_responses_family_format);
    let final_body_supports_lite = decision
        .provider_request_body
        .as_ref()
        .is_none_or(|body| body.get("context_management").is_none_or(Value::is_null));
    decision_is_codex_responses
        && normalization.uses_codex_responses_lite()
        && final_body_supports_lite
        && decision
            .provider_request_headers
            .iter()
            .any(|(name, value)| {
                name.eq_ignore_ascii_case(crate::execution::serving::CODEX_RESPONSES_LITE_HEADER)
                    && value.trim().eq_ignore_ascii_case("true")
            })
}

/// Prepares a continuation `response.create` for the already-bound upstream.
///
/// The turn cannot be re-planned without risking a different provider key, so
/// the binding's retained normalizer is replayed instead. That keeps model
/// directives, endpoint body rules and the Codex body contract applied on every
/// turn rather than only on the one that bound the socket.
pub(super) fn normalize_followup_response_create(
    event: &Value,
    provider_model: &str,
    normalization: &ResponsesWebSocketBodyNormalization,
) -> Result<String, &'static str> {
    if event.as_object().is_none() {
        return Err("invalid_response_create");
    }
    if event.get("type").and_then(Value::as_str) != Some("response.create") {
        return Err("invalid_response_create");
    }
    validate_response_create_previous_response_id(event)?;
    // Never fall back to the raw event. That would bypass endpoint rules and
    // the Responses Lite de-duplication exactly when normalization rejected a
    // malformed request, potentially re-appending static configuration.
    let mut normalized = normalization
        .normalize_response_create(event)
        .ok_or("responses_websocket_request_normalization_failed")?;
    let Some(object) = normalized.as_object_mut() else {
        return Err("invalid_response_create");
    };
    // A continuation must never switch models mid-socket, and normalization is
    // allowed to rewrite `model` (the Codex image-tool path does).
    object.insert(
        "model".to_string(),
        Value::String(provider_model.to_string()),
    );
    finish_response_create_event(normalized, event, normalization)
        .map_err(|_| "response_create_serialization_failed")
}

#[cfg(test)]
mod tests;
