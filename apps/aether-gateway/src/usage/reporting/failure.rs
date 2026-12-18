use aether_usage_runtime::{
    stream_report_missing_terminal_event, stream_report_represents_failure,
    sync_report_represents_failure, GatewayStreamReportRequest, GatewaySyncReportRequest,
};
use serde_json::{json, Map, Value};

pub(crate) fn execution_error_analytics_context(
    context: Option<&Value>,
    error: &aether_contracts::ExecutionError,
) -> Option<Value> {
    use aether_contracts::{ExecutionErrorKind as Kind, ExecutionPhase as Phase};
    let stage = match error.phase {
        Phase::Connect => "connect",
        Phase::Handshake => "handshake",
        Phase::Write => "request_write",
        Phase::FirstByte => "first_byte",
        Phase::StreamRead => "stream_read",
        Phase::Decode => "decode",
        Phase::Finalize => "finalize",
    };
    let (origin, reason) = match error.kind {
        Kind::ConnectTimeout => ("transport", "connect_timeout"),
        Kind::FirstByteTimeout => ("upstream", "first_byte_timeout"),
        Kind::ReadTimeout => ("transport", "read_timeout"),
        Kind::TlsError => ("transport", "tls_error"),
        Kind::ProxyError => ("transport", "proxy_error"),
        Kind::Upstream4xx | Kind::Upstream5xx => ("upstream", "upstream_response_error"),
        Kind::ProtocolError => ("upstream", "protocol_error"),
        Kind::Internal => ("gateway", "execution_internal_error"),
        Kind::Cancelled => ("unknown", "execution_cancelled"),
    };
    with_analytics_failure(context, origin, stage, reason)
}

pub(crate) fn with_analytics_failure(
    context: Option<&Value>,
    origin: &'static str,
    stage: &'static str,
    reason: &'static str,
) -> Option<Value> {
    let mut object = context
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    object.insert(
        "analytics_failure".into(),
        json!({
            "origin": origin, "stage": stage, "reason": reason, "schema_version": 1,
        }),
    );
    Some(Value::Object(object))
}

fn normalized_failure_context(context: Option<&Value>, failed: bool) -> Map<String, Value> {
    let mut object = context
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    if !failed {
        // A successful retry supersedes a previous candidate's failure classification.
        object.remove("analytics_failure");
        object.remove("error_flow");
        object.remove("transport_error");
    }
    object
}

fn classify_observed_failure(object: &Map<String, Value>, stage: &'static str) -> Option<Value> {
    if object
        .get("analytics_failure")
        .and_then(Value::as_object)
        .is_some()
    {
        return Some(Value::Object(object.clone()));
    }
    if object.get("transport_error").and_then(Value::as_bool) == Some(true) {
        return with_analytics_failure(
            Some(&Value::Object(object.clone())),
            "transport",
            stage,
            "upstream_transport_error",
        );
    }
    if object.get("error_flow").is_some_and(|flow| {
        flow.get("source").and_then(Value::as_str) == Some("upstream_response")
            && flow
                .get("status_code")
                .and_then(Value::as_u64)
                .is_some_and(|status| status >= 400)
    }) || object
        .get("upstream_response")
        .and_then(|value| value.get("status_code"))
        .and_then(Value::as_u64)
        .is_some_and(|status| status >= 400)
    {
        return with_analytics_failure(
            Some(&Value::Object(object.clone())),
            "upstream",
            stage,
            "upstream_response_error",
        );
    }
    None
}

pub(crate) fn sync_analytics_context(
    context: Option<&Value>,
    payload: &GatewaySyncReportRequest,
) -> Option<Value> {
    let failed = sync_report_represents_failure(payload, None);
    let object = normalized_failure_context(context, failed);
    if !failed {
        return Some(Value::Object(object));
    }
    classify_observed_failure(&object, "response").or(Some(Value::Object(object)))
}

pub(crate) fn stream_analytics_context(
    context: Option<&Value>,
    payload: &GatewayStreamReportRequest,
    downstream_cancelled: bool,
) -> Option<Value> {
    if downstream_cancelled {
        return with_analytics_failure(context, "client", "delivery", "downstream_disconnect");
    }
    let failed = stream_report_represents_failure(payload);
    let object = normalized_failure_context(context, failed);
    if !failed {
        return Some(Value::Object(object));
    }
    if let Some(classified) = classify_observed_failure(&object, "stream_read") {
        return Some(classified);
    }
    if payload
        .terminal_summary
        .as_ref()
        .is_some_and(|summary| summary.parser_error.is_some())
    {
        return with_analytics_failure(
            Some(&Value::Object(object)),
            "gateway",
            "decode",
            "response_decode_error",
        );
    }
    if stream_report_missing_terminal_event(payload) {
        return with_analytics_failure(
            Some(&Value::Object(object)),
            "upstream",
            "stream_read",
            "missing_terminal_event",
        );
    }
    Some(Value::Object(object))
}

pub(crate) fn gateway_error_analytics_context(
    context: Option<&Value>,
    error: &crate::GatewayError,
) -> Option<Value> {
    match error {
        crate::GatewayError::AdmissionTimeout { .. } => {
            with_analytics_failure(context, "gateway", "admission", "gateway_admission_timeout")
        }
        crate::GatewayError::LocalExecutionPlanningTimeout { .. } => {
            with_analytics_failure(context, "gateway", "routing", "planning_timeout")
        }
        crate::GatewayError::PlanUsageLimited(_) => {
            with_analytics_failure(context, "client", "admission", "quota_exceeded")
        }
        crate::GatewayError::UpstreamUnavailable { .. } => {
            with_analytics_failure(context, "upstream", "connect", "upstream_unavailable")
        }
        crate::GatewayError::ControlUnavailable { .. } => {
            with_analytics_failure(context, "gateway", "routing", "control_unavailable")
        }
        crate::GatewayError::Internal(_) => {
            with_analytics_failure(context, "gateway", "finalize", "internal_error")
        }
        _ => context.cloned(),
    }
}

#[cfg(test)]
mod tests;
