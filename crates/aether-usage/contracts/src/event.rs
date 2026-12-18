use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use crate::facts::UsageBodyCaptureState;
use aether_data_types::DataLayerError;
use serde::{Deserialize, Serialize};
use serde_json::Value;

pub use crate::event_capture_budget::UsageEventCaptureRetention;
use crate::event_capture_budget::{
    json_heap_estimate, shared_capture_memory_budget, EventCaptureMemoryBudget,
};
use crate::facts::mark_usage_capture_memory_omitted;

pub const USAGE_EVENT_VERSION: u8 = 1;

mod wire;
pub use wire::EncodedUsageEvent;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UsageEventType {
    Pending,
    Streaming,
    Completed,
    Failed,
    Cancelled,
}

#[derive(Debug, PartialEq, Serialize, Deserialize, Default)]
pub struct UsageEventData {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub user_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub api_key_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub username: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub api_key_name: Option<String>,
    pub provider_name: String,
    pub model: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub global_model_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider_endpoint_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider_api_key_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub request_type: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub api_format: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub api_family: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub endpoint_kind: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub endpoint_api_format: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider_api_family: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider_endpoint_kind: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub has_format_conversion: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub is_stream: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub input_tokens: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output_tokens: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub total_tokens: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cache_creation_input_tokens: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cache_creation_ephemeral_5m_input_tokens: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cache_creation_ephemeral_1h_input_tokens: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cache_read_input_tokens: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cache_creation_cost_usd: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cache_read_cost_usd: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output_price_per_1m: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub total_cost_usd: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub actual_total_cost_usd: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status_code: Option<u16>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error_message: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error_category: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub response_time_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub first_byte_time_ms: Option<u64>,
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
    #[doc(hidden)]
    #[serde(skip)]
    pub capture_retention: UsageEventCaptureRetention,
}

impl UsageEventData {
    fn capture_heap_estimate(&self) -> usize {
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
                .saturating_add(json_heap_estimate(body))
        })
    }

    fn captured_fields(&self) -> [bool; 4] {
        [
            self.request_body.is_some(),
            self.provider_request_body.is_some(),
            self.response_body.is_some(),
            self.client_response_body.is_some(),
        ]
    }

    fn mark_capture_omitted(&mut self, captured: [bool; 4]) {
        for (present, key, state) in [
            (captured[0], "request", &mut self.request_body_state),
            (
                captured[1],
                "provider_request",
                &mut self.provider_request_body_state,
            ),
            (captured[2], "response", &mut self.response_body_state),
            (
                captured[3],
                "client_response",
                &mut self.client_response_body_state,
            ),
        ] {
            if present
                && !matches!(
                    *state,
                    Some(
                        UsageBodyCaptureState::None
                            | UsageBodyCaptureState::Disabled
                            | UsageBodyCaptureState::Unavailable
                    )
                )
            {
                *state = Some(UsageBodyCaptureState::Truncated);
                mark_usage_capture_memory_omitted(&mut self.request_metadata, key);
            }
        }
    }

    pub fn apply_capture_memory_budget(
        &mut self,
        budget: std::sync::Arc<EventCaptureMemoryBudget>,
    ) {
        let bytes = self.capture_heap_estimate();
        if self
            .capture_retention
            .reserve(std::sync::Arc::clone(&budget), bytes)
        {
            return;
        }
        let captured = self.captured_fields();
        self.request_body = None;
        self.provider_request_body = None;
        self.response_body = None;
        self.client_response_body = None;
        self.mark_capture_omitted(captured);
        // The previous lease is released only after the owned JSON bodies are gone.
        self.capture_retention.clear(budget);
    }
}

impl Clone for UsageEventData {
    fn clone(&self) -> Self {
        let (capture_retention, retain_bodies) = self
            .capture_retention
            .clone_for_bodies(|| self.capture_heap_estimate());
        // Enumerate every field so additions require an explicit ownership decision.
        let mut cloned = Self {
            user_id: self.user_id.clone(),
            api_key_id: self.api_key_id.clone(),
            username: self.username.clone(),
            api_key_name: self.api_key_name.clone(),
            provider_name: self.provider_name.clone(),
            model: self.model.clone(),
            target_model: self.target_model.clone(),
            model_id: self.model_id.clone(),
            global_model_id: self.global_model_id.clone(),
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
            capture_retention,
        };
        if !retain_bodies {
            cloned.mark_capture_omitted(self.captured_fields());
        }
        cloned
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct UsageEvent {
    pub event_type: UsageEventType,
    pub request_id: String,
    pub timestamp_ms: u64,
    pub data: UsageEventData,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct WireEnvelope {
    v: u8,
    #[serde(rename = "type")]
    event_type: UsageEventType,
    request_id: String,
    timestamp_ms: u64,
    data: UsageEventData,
}

#[derive(Serialize)]
struct BorrowedUsageEventEnvelope<'a, T: ?Sized> {
    v: u8,
    #[serde(rename = "type")]
    event_type: UsageEventType,
    request_id: &'a str,
    timestamp_ms: u64,
    data: &'a T,
}

impl UsageEvent {
    pub fn new(
        event_type: UsageEventType,
        request_id: impl Into<String>,
        data: UsageEventData,
    ) -> Self {
        Self {
            event_type,
            request_id: request_id.into(),
            timestamp_ms: now_ms(),
            data,
        }
    }

    pub fn to_stream_fields(&self) -> Result<BTreeMap<String, String>, DataLayerError> {
        let payload = BorrowedUsageEventEnvelope {
            v: USAGE_EVENT_VERSION,
            event_type: self.event_type,
            request_id: &self.request_id,
            timestamp_ms: self.timestamp_ms,
            data: &self.data,
        };
        let payload = serde_json::to_string(&payload).map_err(|err| {
            DataLayerError::UnexpectedValue(format!(
                "failed to serialize usage event payload: {err}"
            ))
        })?;
        Ok(BTreeMap::from([("payload".to_string(), payload)]))
    }

    pub fn to_bounded_stream_fields(
        &self,
        max_bytes: usize,
    ) -> Result<EncodedUsageEvent, DataLayerError> {
        wire::encode(self, max_bytes)
    }

    pub fn from_stream_fields(fields: &BTreeMap<String, String>) -> Result<Self, DataLayerError> {
        Self::from_stream_fields_with_capture_budget(fields, shared_capture_memory_budget())
    }

    pub fn from_stream_fields_with_capture_budget(
        fields: &BTreeMap<String, String>,
        budget: Arc<EventCaptureMemoryBudget>,
    ) -> Result<Self, DataLayerError> {
        let payload = fields.get("payload").ok_or_else(|| {
            DataLayerError::UnexpectedValue(
                "usage event stream entry missing payload field".to_string(),
            )
        })?;
        let envelope: WireEnvelope = serde_json::from_str(payload).map_err(|err| {
            DataLayerError::UnexpectedValue(format!(
                "failed to deserialize usage event payload: {err}"
            ))
        })?;
        if envelope.v != USAGE_EVENT_VERSION {
            return Err(DataLayerError::UnexpectedValue(format!(
                "unsupported usage event version: {}",
                envelope.v
            )));
        }

        let mut event = Self {
            event_type: envelope.event_type,
            request_id: envelope.request_id,
            timestamp_ms: envelope.timestamp_ms,
            data: envelope.data,
        };
        // The wire format has no ownership lease. Preserve billing facts before a decoded
        // body can be omitted; the raw Redis response and serde allocation are not budgeted here.
        crate::capture::prepare_decoded_event_capture_memory(&mut event, budget);
        Ok(event)
    }
}

pub fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}
#[cfg(test)]
mod tests;
