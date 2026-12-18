use super::{StoredRequestUsageAudit, UpsertUsageRecord};
use serde_json::{Map, Value};

const MAX_USAGE_CANDIDATE_INDEX: u64 = i32::MAX as u64;
const MAX_USAGE_CANDIDATE_ID_LEN: usize = 128;
const MAX_USAGE_KEY_NAME_LEN: usize = 255;
const MAX_USAGE_PLANNER_KIND_LEN: usize = 64;
const MAX_USAGE_ROUTE_FAMILY_LEN: usize = 80;
const MAX_USAGE_ROUTE_KIND_LEN: usize = 80;
const MAX_USAGE_EXECUTION_PATH_LEN: usize = 80;
const MAX_USAGE_RUNTIME_MISS_REASON_LEN: usize = 120;

#[derive(Debug, Clone, PartialEq, Default)]
pub struct ApiKeyUsageContribution {
    pub api_key_id: String,
    pub total_requests: i64,
    pub total_tokens: i64,
    pub total_cost_usd: f64,
    pub last_used_at_unix_secs: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct ApiKeyUsageDelta {
    pub total_requests: i64,
    pub total_tokens: i64,
    pub total_cost_usd: f64,
    pub candidate_last_used_at_unix_secs: Option<u64>,
    pub removed_last_used_at_unix_secs: Option<u64>,
}

impl ApiKeyUsageDelta {
    pub fn between(before: &ApiKeyUsageContribution, after: &ApiKeyUsageContribution) -> Self {
        Self {
            total_requests: after.total_requests - before.total_requests,
            total_tokens: after.total_tokens - before.total_tokens,
            total_cost_usd: after.total_cost_usd - before.total_cost_usd,
            candidate_last_used_at_unix_secs: newer_last_used_at(
                before.last_used_at_unix_secs,
                after.last_used_at_unix_secs,
            ),
            removed_last_used_at_unix_secs: None,
        }
    }

    pub fn addition(after: &ApiKeyUsageContribution) -> Self {
        Self {
            total_requests: after.total_requests,
            total_tokens: after.total_tokens,
            total_cost_usd: after.total_cost_usd,
            candidate_last_used_at_unix_secs: after.last_used_at_unix_secs,
            removed_last_used_at_unix_secs: None,
        }
    }

    pub fn removal(before: &ApiKeyUsageContribution) -> Self {
        Self {
            total_requests: -before.total_requests,
            total_tokens: -before.total_tokens,
            total_cost_usd: -before.total_cost_usd,
            candidate_last_used_at_unix_secs: None,
            removed_last_used_at_unix_secs: before.last_used_at_unix_secs,
        }
    }

    pub fn is_noop(&self) -> bool {
        self.total_requests == 0
            && self.total_tokens == 0
            && self.total_cost_usd == 0.0
            && self.candidate_last_used_at_unix_secs.is_none()
            && self.removed_last_used_at_unix_secs.is_none()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ModelUsageContribution {
    pub model: String,
    pub request_count: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ModelUsageDelta {
    pub request_count: i64,
}

impl ModelUsageDelta {
    pub fn between(before: &ModelUsageContribution, after: &ModelUsageContribution) -> Self {
        Self {
            request_count: after.request_count - before.request_count,
        }
    }

    pub fn addition(after: &ModelUsageContribution) -> Self {
        Self {
            request_count: after.request_count,
        }
    }

    pub fn removal(before: &ModelUsageContribution) -> Self {
        Self {
            request_count: -before.request_count,
        }
    }

    pub fn is_noop(&self) -> bool {
        self.request_count == 0
    }
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct ProviderApiKeyUsageContribution {
    pub key_id: String,
    pub request_count: i64,
    pub success_count: i64,
    pub error_count: i64,
    pub total_tokens: i64,
    pub total_cost_usd: f64,
    pub total_response_time_ms: i64,
    pub last_used_at_unix_secs: Option<u64>,
    pub usage_created_at_unix_secs: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct ProviderApiKeyUsageDelta {
    pub request_count: i64,
    pub success_count: i64,
    pub error_count: i64,
    pub total_tokens: i64,
    pub total_cost_usd: f64,
    pub total_response_time_ms: i64,
    pub candidate_last_used_at_unix_secs: Option<u64>,
    pub removed_last_used_at_unix_secs: Option<u64>,
    pub usage_created_at_unix_secs: Option<u64>,
}

impl ProviderApiKeyUsageDelta {
    pub fn between(
        before: &ProviderApiKeyUsageContribution,
        after: &ProviderApiKeyUsageContribution,
    ) -> Self {
        Self {
            request_count: after.request_count - before.request_count,
            success_count: after.success_count - before.success_count,
            error_count: after.error_count - before.error_count,
            total_tokens: after.total_tokens - before.total_tokens,
            total_cost_usd: after.total_cost_usd - before.total_cost_usd,
            total_response_time_ms: after.total_response_time_ms - before.total_response_time_ms,
            candidate_last_used_at_unix_secs: newer_last_used_at(
                before.last_used_at_unix_secs,
                after.last_used_at_unix_secs,
            ),
            removed_last_used_at_unix_secs: None,
            usage_created_at_unix_secs: after.usage_created_at_unix_secs,
        }
    }

    pub fn addition(after: &ProviderApiKeyUsageContribution) -> Self {
        Self {
            request_count: after.request_count,
            success_count: after.success_count,
            error_count: after.error_count,
            total_tokens: after.total_tokens,
            total_cost_usd: after.total_cost_usd,
            total_response_time_ms: after.total_response_time_ms,
            candidate_last_used_at_unix_secs: after.last_used_at_unix_secs,
            removed_last_used_at_unix_secs: None,
            usage_created_at_unix_secs: after.usage_created_at_unix_secs,
        }
    }

    pub fn removal(before: &ProviderApiKeyUsageContribution) -> Self {
        Self {
            request_count: -before.request_count,
            success_count: -before.success_count,
            error_count: -before.error_count,
            total_tokens: -before.total_tokens,
            total_cost_usd: -before.total_cost_usd,
            total_response_time_ms: -before.total_response_time_ms,
            candidate_last_used_at_unix_secs: None,
            removed_last_used_at_unix_secs: before.last_used_at_unix_secs,
            usage_created_at_unix_secs: before.usage_created_at_unix_secs,
        }
    }

    pub fn is_noop(&self) -> bool {
        self.request_count == 0
            && self.success_count == 0
            && self.error_count == 0
            && self.total_tokens == 0
            && self.total_cost_usd == 0.0
            && self.total_response_time_ms == 0
            && self.candidate_last_used_at_unix_secs.is_none()
            && self.removed_last_used_at_unix_secs.is_none()
    }
}

pub fn incoming_usage_can_recover_terminal_failure(
    incoming_status: &str,
    incoming_billing_status: &str,
) -> bool {
    incoming_billing_status == "pending" && incoming_status == "completed"
}

pub fn usage_can_recover_terminal_failure(
    existing_status: &str,
    existing_billing_status: &str,
    incoming_status: &str,
    incoming_billing_status: &str,
) -> bool {
    existing_billing_status == "void"
        && matches!(existing_status, "failed" | "cancelled")
        && incoming_usage_can_recover_terminal_failure(incoming_status, incoming_billing_status)
}

/// Decide whether an incoming lifecycle event may replace an existing usage revision.
///
/// `updated_at_unix_secs` is authoritative. `finalized_at_unix_secs` breaks ties when writers
/// observe multiple transitions in the same second. Equal pending revisions may still progress to
/// streaming or terminal states, while every terminal replay requires a strictly newer revision.
/// The explicit void-failure recovery remains available at an equal revision, but never for an
/// older event.
#[allow(clippy::too_many_arguments)]
pub fn usage_lifecycle_update_allowed(
    existing_status: &str,
    existing_billing_status: &str,
    existing_updated_at_unix_secs: u64,
    existing_finalized_at_unix_secs: Option<u64>,
    incoming_status: &str,
    incoming_billing_status: &str,
    incoming_updated_at_unix_secs: u64,
    incoming_finalized_at_unix_secs: Option<u64>,
) -> bool {
    let existing_revision = (
        existing_updated_at_unix_secs,
        existing_finalized_at_unix_secs.unwrap_or_default(),
    );
    let incoming_revision = (
        incoming_updated_at_unix_secs,
        incoming_finalized_at_unix_secs.unwrap_or_default(),
    );
    if incoming_revision < existing_revision {
        return false;
    }

    let can_recover = usage_can_recover_terminal_failure(
        existing_status,
        existing_billing_status,
        incoming_status,
        incoming_billing_status,
    );
    let existing_is_terminal = matches!(existing_status, "completed" | "failed" | "cancelled");
    let incoming_is_terminal = matches!(incoming_status, "completed" | "failed" | "cancelled");
    if existing_is_terminal && !incoming_is_terminal {
        return false;
    }
    if existing_status == "streaming" && incoming_status == "pending" {
        return false;
    }
    if incoming_revision == existing_revision && existing_is_terminal && incoming_is_terminal {
        return can_recover;
    }

    true
}

pub fn strip_deprecated_usage_display_fields(mut usage: UpsertUsageRecord) -> UpsertUsageRecord {
    usage.username = None;
    usage.api_key_name = None;
    usage
}

fn sanitize_usage_record_metadata(mut usage: UpsertUsageRecord) -> UpsertUsageRecord {
    usage = strip_deprecated_usage_display_fields(usage);
    sanitize_usage_routing_fields(&mut usage, None);
    usage.error_message = None;
    usage.error_category = sanitize_usage_error_category(usage.error_category);
    if usage.error_category.is_none() && usage.status == "failed" {
        usage.error_category = usage
            .status_code
            .map(usage_error_category_for_status_code)
            .map(str::to_string);
    }
    usage.request_metadata = super::sanitize_usage_request_metadata(usage.request_metadata);
    usage
}

pub fn sanitize_usage_for_persistence(usage: UpsertUsageRecord) -> UpsertUsageRecord {
    let mut usage = sanitize_usage_record_metadata(usage);
    usage.request_headers = None;
    usage.request_body = None;
    usage.request_body_ref = None;
    usage.request_body_state = None;
    usage.provider_request_headers = None;
    usage.provider_request_body = None;
    usage.provider_request_body_ref = None;
    usage.provider_request_body_state = None;
    usage.response_headers = None;
    usage.response_body = None;
    usage.response_body_ref = None;
    usage.response_body_state = None;
    usage.client_response_headers = None;
    usage.client_response_body = None;
    usage.client_response_body_ref = None;
    usage.client_response_body_state = None;
    usage
}

pub fn sanitize_usage_capture_controls_for_persistence(
    mut usage: UpsertUsageRecord,
) -> UpsertUsageRecord {
    let metadata = usage
        .request_metadata
        .as_ref()
        .and_then(Value::as_object)
        .cloned();
    sanitize_usage_routing_fields(&mut usage, metadata.as_ref());
    let mut usage = sanitize_usage_record_metadata(usage);
    for headers in [
        &mut usage.request_headers,
        &mut usage.provider_request_headers,
        &mut usage.response_headers,
        &mut usage.client_response_headers,
    ] {
        *headers = sanitize_usage_headers_for_persistence(headers.take());
    }
    for (field, body, body_ref, state) in [
        (
            super::UsageBodyField::RequestBody,
            &mut usage.request_body,
            &mut usage.request_body_ref,
            usage.request_body_state,
        ),
        (
            super::UsageBodyField::ProviderRequestBody,
            &mut usage.provider_request_body,
            &mut usage.provider_request_body_ref,
            usage.provider_request_body_state,
        ),
        (
            super::UsageBodyField::ResponseBody,
            &mut usage.response_body,
            &mut usage.response_body_ref,
            usage.response_body_state,
        ),
        (
            super::UsageBodyField::ClientResponseBody,
            &mut usage.client_response_body,
            &mut usage.client_response_body_ref,
            usage.client_response_body_state,
        ),
    ] {
        if matches!(
            state,
            Some(
                super::UsageBodyCaptureState::None
                    | super::UsageBodyCaptureState::Disabled
                    | super::UsageBodyCaptureState::Unavailable
            )
        ) {
            *body = None;
            *body_ref = None;
        } else {
            *body_ref = body_ref.as_deref().and_then(|value| {
                super::canonical_usage_body_ref_for(value, &usage.request_id, field)
            });
        }
    }
    usage
}

pub fn sanitize_usage_headers_for_persistence(value: Option<Value>) -> Option<Value> {
    let mut headers = value?;
    headers
        .as_object_mut()?
        .retain(|name, _| !name.eq_ignore_ascii_case("x-aether-plugin-token"));
    Some(headers)
}

fn sanitize_usage_routing_fields(
    usage: &mut UpsertUsageRecord,
    metadata: Option<&Map<String, Value>>,
) {
    usage.candidate_id = sanitize_usage_routing_string_with_metadata(
        usage.candidate_id.take(),
        metadata,
        "candidate_id",
        MAX_USAGE_CANDIDATE_ID_LEN,
        false,
    );
    usage.candidate_index =
        sanitize_usage_routing_index_with_metadata(usage.candidate_index.take(), metadata);
    usage.key_name = sanitize_usage_routing_string_with_metadata(
        usage.key_name.take(),
        metadata,
        "key_name",
        MAX_USAGE_KEY_NAME_LEN,
        true,
    );
    usage.planner_kind = sanitize_usage_routing_string_with_metadata(
        usage.planner_kind.take(),
        metadata,
        "planner_kind",
        MAX_USAGE_PLANNER_KIND_LEN,
        false,
    );
    usage.route_family = sanitize_usage_routing_string_with_metadata(
        usage.route_family.take(),
        metadata,
        "route_family",
        MAX_USAGE_ROUTE_FAMILY_LEN,
        false,
    );
    usage.route_kind = sanitize_usage_routing_string_with_metadata(
        usage.route_kind.take(),
        metadata,
        "route_kind",
        MAX_USAGE_ROUTE_KIND_LEN,
        false,
    );
    usage.execution_path = sanitize_usage_routing_string_with_metadata(
        usage.execution_path.take(),
        metadata,
        "execution_path",
        MAX_USAGE_EXECUTION_PATH_LEN,
        false,
    );
    usage.local_execution_runtime_miss_reason = sanitize_usage_routing_string_with_metadata(
        usage.local_execution_runtime_miss_reason.take(),
        metadata,
        "local_execution_runtime_miss_reason",
        MAX_USAGE_RUNTIME_MISS_REASON_LEN,
        false,
    );
}

fn sanitize_usage_routing_string_with_metadata(
    typed: Option<String>,
    metadata: Option<&Map<String, Value>>,
    key: &str,
    max_len: usize,
    allow_spaces: bool,
) -> Option<String> {
    match typed {
        Some(value) => sanitize_usage_routing_string(Some(value), max_len, allow_spaces),
        None => metadata_routing_string(metadata, key, max_len, allow_spaces),
    }
}

fn sanitize_usage_routing_index_with_metadata(
    typed: Option<u64>,
    metadata: Option<&Map<String, Value>>,
) -> Option<u64> {
    match typed {
        Some(value) => sanitize_usage_routing_index(Some(value)),
        None => metadata
            .and_then(|object| object.get("candidate_index"))
            .and_then(|value| {
                value
                    .as_u64()
                    .or_else(|| value.as_i64().and_then(|value| u64::try_from(value).ok()))
                    .filter(|value| *value <= MAX_USAGE_CANDIDATE_INDEX)
            }),
    }
}

fn metadata_routing_string(
    metadata: Option<&Map<String, Value>>,
    key: &str,
    max_len: usize,
    allow_spaces: bool,
) -> Option<String> {
    metadata
        .and_then(|object| object.get(key))
        .and_then(Value::as_str)
        .and_then(|value| {
            sanitize_usage_routing_string(Some(value.to_string()), max_len, allow_spaces)
        })
}

fn sanitize_usage_routing_index(value: Option<u64>) -> Option<u64> {
    value.filter(|value| *value <= MAX_USAGE_CANDIDATE_INDEX)
}

fn sanitize_usage_routing_string(
    value: Option<String>,
    max_len: usize,
    allow_spaces: bool,
) -> Option<String> {
    let value = value?;
    let value = value.trim();
    if value.is_empty() || value.len() > max_len {
        return None;
    }
    if !value.bytes().all(|byte| {
        byte.is_ascii_alphanumeric() || b"._:/@+-".contains(&byte) || (allow_spaces && byte == b' ')
    }) {
        return None;
    }
    Some(value.to_string())
}

pub(crate) fn sanitize_usage_error_category(value: Option<String>) -> Option<String> {
    let value = value?.trim().to_ascii_lowercase();
    let category = match value.as_str() {
        "auth"
        | "cancelled"
        | "client_error"
        | "http_error"
        | "non_success_status"
        | "provider_error"
        | "rate_limit"
        | "redirect"
        | "server_error"
        | "stream_missing_terminal_event"
        | "stream_terminal_error"
        | "upstream_error" => value,
        "" => return None,
        _ => "other_error".to_string(),
    };
    Some(category)
}

/// Return the bounded error category represented by an HTTP status code.
///
/// Stale-request cleanup may have only a candidate status code available.  Do
/// not persist provider-supplied diagnostic text in that case; derive one of
/// the same fixed categories used by the usage writer instead.
pub fn usage_error_category_for_status_code(status_code: u16) -> &'static str {
    if status_code >= 500 {
        "server_error"
    } else if status_code >= 400 {
        "client_error"
    } else if status_code >= 300 {
        "redirect"
    } else {
        "non_success_status"
    }
}

pub fn provider_api_key_usage_is_success(
    status: &str,
    status_code: Option<u16>,
    error_message: Option<&str>,
) -> bool {
    matches!(
        status,
        "completed" | "success" | "ok" | "billed" | "settled"
    ) && status_code.is_none_or(|code| code < 400)
        && error_message.is_none_or(|value| value.trim().is_empty())
}

pub fn provider_api_key_usage_is_error(
    status: &str,
    status_code: Option<u16>,
    error_message: Option<&str>,
) -> bool {
    !matches!(status, "pending" | "streaming")
        && !provider_api_key_usage_is_success(status, status_code, error_message)
}

pub fn provider_api_key_usage_contribution(
    usage: &StoredRequestUsageAudit,
) -> Option<ProviderApiKeyUsageContribution> {
    let key_id = usage
        .provider_api_key_id
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())?
        .to_string();
    let is_in_flight = matches!(usage.status.as_str(), "pending" | "streaming");
    let is_success = provider_api_key_usage_is_success(
        usage.status.as_str(),
        usage.status_code,
        usage.error_message.as_deref(),
    );
    let is_error = provider_api_key_usage_is_error(
        usage.status.as_str(),
        usage.status_code,
        usage.error_message.as_deref(),
    );

    Some(ProviderApiKeyUsageContribution {
        key_id,
        request_count: 1,
        success_count: i64::from(is_success),
        error_count: i64::from(is_error),
        total_tokens: if is_in_flight || !usage.usage_available() {
            0
        } else {
            i64::try_from(usage.total_tokens).unwrap_or(i64::MAX)
        },
        total_cost_usd: if is_in_flight
            || !usage.usage_available()
            || !usage.usage_pricing_available()
        {
            0.0
        } else if usage.total_cost_usd.is_finite() {
            usage.total_cost_usd.max(0.0)
        } else {
            0.0
        },
        total_response_time_ms: if is_success {
            usage
                .response_time_ms
                .and_then(|value| i64::try_from(value).ok())
                .unwrap_or_default()
        } else {
            0
        },
        last_used_at_unix_secs: Some(usage.created_at_unix_ms),
        usage_created_at_unix_secs: Some(usage.created_at_unix_ms),
    })
}

pub fn model_usage_contribution(usage: &StoredRequestUsageAudit) -> Option<ModelUsageContribution> {
    if matches!(usage.status.as_str(), "pending" | "streaming") {
        return None;
    }
    let model = usage.model.trim();
    if model.is_empty() {
        return None;
    }
    Some(ModelUsageContribution {
        model: model.to_string(),
        request_count: 1,
    })
}

pub fn api_key_usage_contribution(
    usage: &StoredRequestUsageAudit,
) -> Option<ApiKeyUsageContribution> {
    if matches!(usage.status.as_str(), "pending" | "streaming") {
        return None;
    }
    let api_key_id = usage
        .api_key_id
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())?
        .to_string();
    Some(ApiKeyUsageContribution {
        api_key_id,
        total_requests: 1,
        total_tokens: if usage.usage_available() {
            i64::try_from(usage.total_tokens).unwrap_or(i64::MAX)
        } else {
            0
        },
        total_cost_usd: if !usage.usage_available() || !usage.usage_pricing_available() {
            0.0
        } else if usage.total_cost_usd.is_finite() {
            usage.total_cost_usd.max(0.0)
        } else {
            0.0
        },
        last_used_at_unix_secs: Some(usage.created_at_unix_ms),
    })
}

fn newer_last_used_at(before: Option<u64>, after: Option<u64>) -> Option<u64> {
    match (before, after) {
        (Some(before), Some(after)) if after > before => Some(after),
        (None, Some(after)) => Some(after),
        _ => None,
    }
}

#[cfg(test)]
mod tests;
