use super::bodies::{
    json_bind_text, prepare_request_metadata_for_body_storage, prepare_usage_body_storage,
    resolved_write_usage_body_ref, usage_body_capture_state_for_storage,
    usage_http_audit_capture_mode, UsageBodyStorage, UsageHttpAuditRefs, UsageHttpAuditStates,
};
use super::snapshots::{
    usage_routing_snapshot_from_usage, usage_settlement_pricing_snapshot_from_usage,
    UsageRoutingSnapshot, UsageSettlementPricingSnapshot,
};
use aether_data_contracts::repository::usage::{
    sanitize_usage_capture_controls_for_persistence, sanitize_usage_for_persistence,
    sanitize_usage_request_metadata, UpsertUsageRecord, UsageBodyCaptureState, UsageBodyField,
    BILLING_MULTIPLIER_SNAPSHOT_METADATA_KEY, PROVIDER_CACHE_TTL_MINUTES_METADATA_KEY,
    PROVIDER_REASONING_EFFORT_METADATA_KEY, PROVIDER_SERVICE_TIER_METADATA_KEY,
    REQUESTED_REASONING_EFFORT_METADATA_KEY, ROUTING_GROUP_BILLING_MULTIPLIER_METADATA_KEY,
    ROUTING_GROUP_ID_METADATA_KEY, ROUTING_GROUP_NAME_METADATA_KEY,
};
use aether_data_contracts::DataLayerError;
use serde_json::{Map, Value};

#[derive(Debug)]
pub(in crate::usage) struct PreparedUsageUpsert {
    pub(in crate::usage) request_headers_json: Option<String>,
    pub(in crate::usage) provider_request_headers_json: Option<String>,
    pub(in crate::usage) response_headers_json: Option<String>,
    pub(in crate::usage) client_response_headers_json: Option<String>,
    pub(in crate::usage) request_body_storage: UsageBodyStorage,
    pub(in crate::usage) provider_request_body_storage: UsageBodyStorage,
    pub(in crate::usage) response_body_storage: UsageBodyStorage,
    pub(in crate::usage) client_response_body_storage: UsageBodyStorage,
    pub(in crate::usage) http_audit_refs: UsageHttpAuditRefs,
    pub(in crate::usage) http_audit_states: UsageHttpAuditStates,
    pub(in crate::usage) http_audit_capture_mode: &'static str,
    pub(in crate::usage) routing_snapshot: UsageRoutingSnapshot,
    pub(in crate::usage) settlement_pricing_snapshot: UsageSettlementPricingSnapshot,
    pub(in crate::usage) request_metadata_value: Option<Value>,
    pub(in crate::usage) request_metadata_json: Option<String>,
    pub(in crate::usage) replace_client_request_body_facts: bool,
    pub(in crate::usage) replace_provider_request_body_facts: bool,
    pub(in crate::usage) clear_request_body: bool,
    pub(in crate::usage) clear_provider_request_body: bool,
    pub(in crate::usage) clear_response_body: bool,
    pub(in crate::usage) clear_client_response_body: bool,
}

pub(in crate::usage) fn request_body_capture_replaces_derived_facts(
    request_body: Option<&Value>,
    request_body_state: Option<UsageBodyCaptureState>,
) -> bool {
    // A typed capture state belongs to the incoming request snapshot. Metadata derived before a
    // body was externalized, truncated, disabled, or found unavailable is authoritative when
    // present; its absence must clear facts from an older candidate instead of falling through to
    // PostgreSQL's sparse-upsert COALESCE behavior.
    if request_body_state.is_some() {
        return true;
    }

    let Some(request_body) = request_body else {
        return false;
    };

    !request_body.as_object().is_some_and(|body| {
        body.get("truncated").and_then(Value::as_bool) == Some(true)
            && body.get("reason").and_then(Value::as_str) == Some("body_capture_limit_exceeded")
    })
}

pub(in crate::usage) fn clear_previous_request_body_facts(
    previous_metadata: Option<&Value>,
    clear_client_request_body_facts: bool,
    clear_provider_request_body_facts: bool,
) -> Value {
    let mut metadata = previous_metadata
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    if clear_client_request_body_facts {
        metadata.remove(REQUESTED_REASONING_EFFORT_METADATA_KEY);
        metadata.remove("request_body_ref");
    }
    if clear_provider_request_body_facts {
        metadata.remove(PROVIDER_REASONING_EFFORT_METADATA_KEY);
        metadata.remove(PROVIDER_SERVICE_TIER_METADATA_KEY);
        metadata.remove(PROVIDER_CACHE_TTL_MINUTES_METADATA_KEY);
        metadata.remove("provider_request_body_ref");
    }
    // Keep an explicit empty object as a tombstone. Binding SQL NULL here would make the upsert's
    // COALESCE retain the previous candidate's request-derived facts.
    Value::Object(metadata)
}

pub(in crate::usage) fn retain_previous_request_audit_metadata(
    previous_metadata: Option<&Value>,
    preserve_client_request_body_facts: bool,
) -> Value {
    let Some(previous_metadata) = previous_metadata.and_then(Value::as_object) else {
        return Value::Object(Map::new());
    };
    let mut retained = Map::new();
    for key in [
        "trace_id",
        "client_ip",
        "user_agent",
        "client_family",
        "client_requested_stream",
        "client_session_affinity",
        "api_key_is_standalone",
        "request_path",
        "request_query_string",
        "request_path_and_query",
        ROUTING_GROUP_BILLING_MULTIPLIER_METADATA_KEY,
        BILLING_MULTIPLIER_SNAPSHOT_METADATA_KEY,
        ROUTING_GROUP_ID_METADATA_KEY,
        ROUTING_GROUP_NAME_METADATA_KEY,
    ] {
        if let Some(value) = previous_metadata.get(key) {
            retained.insert(key.to_string(), value.clone());
        }
    }
    if preserve_client_request_body_facts {
        for key in [REQUESTED_REASONING_EFFORT_METADATA_KEY, "request_body_ref"] {
            if let Some(value) = previous_metadata.get(key) {
                retained.insert(key.to_string(), value.clone());
            }
        }
    }
    Value::Object(retained)
}

pub(in crate::usage) fn project_usage_request_metadata(
    value: Option<Value>,
    preserve_empty_tombstone: bool,
) -> Option<Value> {
    let projected = sanitize_usage_request_metadata(value);
    if preserve_empty_tombstone && projected.is_none() {
        Some(Value::Object(Map::new()))
    } else {
        projected
    }
}

pub(in crate::usage) fn prepare_usage_for_persistence(
    mut usage: UpsertUsageRecord,
) -> (
    UpsertUsageRecord,
    Result<PreparedUsageUpsert, DataLayerError>,
) {
    // Capture controls and accounting metadata have different sanitizers. Move the
    // large payloads out before copying the metadata needed by both projections.
    let request_body = usage.request_body.take();
    let provider_request_body = usage.provider_request_body.take();
    let response_body = usage.response_body.take();
    let client_response_body = usage.client_response_body.take();
    let request_headers = usage.request_headers.take();
    let provider_request_headers = usage.provider_request_headers.take();
    let response_headers = usage.response_headers.take();
    let client_response_headers = usage.client_response_headers.take();
    let mut capture = usage.clone();
    capture.request_body = request_body;
    capture.provider_request_body = provider_request_body;
    capture.response_body = response_body;
    capture.client_response_body = client_response_body;
    capture.request_headers = request_headers;
    capture.provider_request_headers = provider_request_headers;
    capture.response_headers = response_headers;
    capture.client_response_headers = client_response_headers;
    capture.capture_retention = std::mem::take(&mut usage.capture_retention);
    let capture = sanitize_usage_capture_controls_for_persistence(capture);
    let prepared = prepare_usage_upsert_context(&capture);
    (sanitize_usage_for_persistence(usage), prepared)
}

fn prepare_usage_upsert_context(
    usage: &UpsertUsageRecord,
) -> Result<PreparedUsageUpsert, DataLayerError> {
    let replace_client_request_body_facts = request_body_capture_replaces_derived_facts(
        usage.request_body.as_ref(),
        usage.request_body_state,
    );
    let replace_provider_request_body_facts = request_body_capture_replaces_derived_facts(
        usage.provider_request_body.as_ref(),
        usage.provider_request_body_state,
    );
    let clear_request_body = usage.request_body_state == Some(UsageBodyCaptureState::None);
    let clear_provider_request_body =
        usage.provider_request_body_state == Some(UsageBodyCaptureState::None);
    let clear_response_body = usage.response_body_state == Some(UsageBodyCaptureState::None);
    let clear_client_response_body =
        usage.client_response_body_state == Some(UsageBodyCaptureState::None);
    // A typed `none` marker wins over residual values left on a reused event by an earlier
    // candidate. Do not serialize those values or recreate their detached references.
    let request_body = (!clear_request_body)
        .then_some(usage.request_body.as_ref())
        .flatten();
    let provider_request_body = (!clear_provider_request_body)
        .then_some(usage.provider_request_body.as_ref())
        .flatten();
    let response_body = (!clear_response_body)
        .then_some(usage.response_body.as_ref())
        .flatten();
    let client_response_body = (!clear_client_response_body)
        .then_some(usage.client_response_body.as_ref())
        .flatten();
    let request_body_ref = (!clear_request_body)
        .then_some(usage.request_body_ref.as_deref())
        .flatten();
    let provider_request_body_ref = (!clear_provider_request_body)
        .then_some(usage.provider_request_body_ref.as_deref())
        .flatten();
    let response_body_ref = (!clear_response_body)
        .then_some(usage.response_body_ref.as_deref())
        .flatten();
    let client_response_body_ref = (!clear_client_response_body)
        .then_some(usage.client_response_body_ref.as_deref())
        .flatten();
    let request_headers_json = json_bind_text(usage.request_headers.as_ref())?;
    let request_body_storage = prepare_usage_body_storage(request_body)?;
    let provider_request_headers_json = json_bind_text(usage.provider_request_headers.as_ref())?;
    let provider_request_body_storage = prepare_usage_body_storage(provider_request_body)?;
    let response_headers_json = json_bind_text(usage.response_headers.as_ref())?;
    let response_body_storage = prepare_usage_body_storage(response_body)?;
    let client_response_headers_json = json_bind_text(usage.client_response_headers.as_ref())?;
    let client_response_body_storage = prepare_usage_body_storage(client_response_body)?;
    let http_audit_refs = UsageHttpAuditRefs {
        request_body_ref: resolved_write_usage_body_ref(
            request_body_ref,
            &usage.request_id,
            UsageBodyField::RequestBody,
            request_body_storage.has_detached_blob(),
            None,
        ),
        provider_request_body_ref: resolved_write_usage_body_ref(
            provider_request_body_ref,
            &usage.request_id,
            UsageBodyField::ProviderRequestBody,
            provider_request_body_storage.has_detached_blob(),
            None,
        ),
        response_body_ref: resolved_write_usage_body_ref(
            response_body_ref,
            &usage.request_id,
            UsageBodyField::ResponseBody,
            response_body_storage.has_detached_blob(),
            None,
        ),
        client_response_body_ref: resolved_write_usage_body_ref(
            client_response_body_ref,
            &usage.request_id,
            UsageBodyField::ClientResponseBody,
            client_response_body_storage.has_detached_blob(),
            None,
        ),
    };
    let http_audit_states = UsageHttpAuditStates {
        request_body_state: usage_body_capture_state_for_storage(
            usage.request_body_state,
            &request_body_storage,
            http_audit_refs.request_body_ref.as_deref(),
        ),
        provider_request_body_state: usage_body_capture_state_for_storage(
            usage.provider_request_body_state,
            &provider_request_body_storage,
            http_audit_refs.provider_request_body_ref.as_deref(),
        ),
        response_body_state: usage_body_capture_state_for_storage(
            usage.response_body_state,
            &response_body_storage,
            http_audit_refs.response_body_ref.as_deref(),
        ),
        client_response_body_state: usage_body_capture_state_for_storage(
            usage.client_response_body_state,
            &client_response_body_storage,
            http_audit_refs.client_response_body_ref.as_deref(),
        ),
    };
    let mut request_metadata_value = prepare_request_metadata_for_body_storage(
        usage.request_metadata.clone(),
        [
            (
                UsageBodyField::RequestBody,
                &request_body_storage,
                request_body,
                request_body_ref,
            ),
            (
                UsageBodyField::ProviderRequestBody,
                &provider_request_body_storage,
                provider_request_body,
                provider_request_body_ref,
            ),
            (
                UsageBodyField::ResponseBody,
                &response_body_storage,
                response_body,
                response_body_ref,
            ),
            (
                UsageBodyField::ClientResponseBody,
                &client_response_body_storage,
                client_response_body,
                client_response_body_ref,
            ),
        ],
    );
    if request_metadata_value.is_some() && (clear_request_body || clear_provider_request_body) {
        request_metadata_value = Some(clear_previous_request_body_facts(
            request_metadata_value.as_ref(),
            clear_request_body,
            clear_provider_request_body,
        ));
    }
    // The raw event is used above to build the capture and billing snapshots, but only the
    // allow-listed metadata may reach the accounting row.  Keep an explicit empty object when a
    // body `none` marker cleared the last derived fact: PostgreSQL's sparse upsert uses COALESCE
    // and would otherwise resurrect the previous candidate's provider metadata from NULL.
    let preserve_empty_metadata_tombstone =
        (clear_request_body || clear_provider_request_body) && request_metadata_value.is_some();
    request_metadata_value =
        project_usage_request_metadata(request_metadata_value, preserve_empty_metadata_tombstone);
    let http_audit_capture_mode = usage_http_audit_capture_mode(
        &http_audit_refs,
        [
            request_body,
            provider_request_body,
            response_body,
            client_response_body,
        ],
    );
    let routing_snapshot =
        usage_routing_snapshot_from_usage(usage, request_metadata_value.as_ref());
    let settlement_pricing_snapshot =
        usage_settlement_pricing_snapshot_from_usage(usage, request_metadata_value.as_ref())?;
    let request_metadata_json = json_bind_text(request_metadata_value.as_ref())?;

    Ok(PreparedUsageUpsert {
        request_headers_json,
        provider_request_headers_json,
        response_headers_json,
        client_response_headers_json,
        request_body_storage,
        provider_request_body_storage,
        response_body_storage,
        client_response_body_storage,
        http_audit_refs,
        http_audit_states,
        http_audit_capture_mode,
        routing_snapshot,
        settlement_pricing_snapshot,
        request_metadata_value,
        request_metadata_json,
        replace_client_request_body_facts,
        replace_provider_request_body_facts,
        clear_request_body,
        clear_provider_request_body,
        clear_response_body,
        clear_client_response_body,
    })
}
