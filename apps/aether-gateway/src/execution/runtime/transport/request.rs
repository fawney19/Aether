//! Translate an execution plan into one outbound HTTP request. This module
//! knows the plan wire format and compression rules, but owns no clients,
//! sockets, retry timers, or response streams.
use std::{borrow::Cow, collections::BTreeMap, io::Write};

use aether_contracts::{
    ExecutionPlan, ExecutionResponseBodyMode, EXECUTION_REQUEST_FOLLOW_REDIRECTS_HEADER,
    EXECUTION_REQUEST_HTTP1_ONLY_HEADER, EXECUTION_RESPONSE_BODY_MODE_HEADER,
};
use flate2::{write::GzEncoder, Compression};
use reqwest::header::{HeaderMap, HeaderName, HeaderValue};

use super::{
    decode_base64_body_with_limit, is_hop_by_hop_header, serialize_json_body_with_limit,
    ExecutionRuntimeTransportError, ExecutionTransportControls,
    EXECUTION_RESPONSE_BODY_LIMIT_HEADER,
};

const LEGACY_EXECUTION_REQUEST_ACCEPT_INVALID_CERTS_HEADER: &str =
    "x-aether-execution-accept-invalid-certs";

pub(super) fn plan_plugin_id(plan: &ExecutionPlan) -> Option<&str> {
    plan.target.plugin_id().or_else(|| {
        // A plan serialized by an older gateway only has the reserved marker.
        plan.headers
            .get(crate::providers::plugins::RELAY_ID_HEADER)
            .map(String::as_str)
    })
}

/// Resolve the URL and client options once. Connection prewarming uses this
/// same destination and can skip materializing the headers and body.
pub(super) struct PlanRequest<'a> {
    plan: &'a ExecutionPlan,
    plugin_id: Option<&'a str>,
    pub(super) url: Cow<'a, str>,
    pub(super) controls: ExecutionTransportControls,
}

impl<'a> PlanRequest<'a> {
    pub(super) fn resolve(plan: &'a ExecutionPlan) -> Result<Self, ExecutionRuntimeTransportError> {
        let plugin_id = plan_plugin_id(plan);
        let (url, controls) = if let Some(id) = plugin_id {
            let url = crate::providers::plugins::executor_url(plan, id).map_err(|_| {
                ExecutionRuntimeTransportError::UpstreamRequest(
                    "provider plugin executor host or route is invalid".into(),
                )
            })?;
            (
                Cow::Owned(url.into()),
                ExecutionTransportControls {
                    follow_redirects: Some(false),
                    http1_only: false,
                },
            )
        } else {
            (
                Cow::Borrowed(plan.url.as_str()),
                resolve_execution_transport_controls(&plan.headers),
            )
        };
        Ok(Self {
            plan,
            plugin_id,
            url,
            controls,
        })
    }

    pub(super) fn headers(&self) -> Result<HeaderMap, ExecutionRuntimeTransportError> {
        let plan = self.plan;
        let mut headers = build_request_headers(
            &plan.headers,
            plan.content_encoding.as_deref(),
            plan.body.body_bytes_b64.is_some(),
        )?;
        headers.remove(crate::providers::plugins::TOKEN_HEADER);
        headers.remove(crate::providers::plugins::RELAY_ID_HEADER);
        if self.plugin_id.is_some() {
            let token = crate::providers::plugins::host_token().map_err(|_| {
                ExecutionRuntimeTransportError::UpstreamRequest(
                    "provider plugin executor token is unavailable".into(),
                )
            })?;
            let mut token = HeaderValue::from_str(&token).map_err(|_| {
                ExecutionRuntimeTransportError::InvalidHeaderValue(
                    crate::providers::plugins::TOKEN_HEADER.into(),
                )
            })?;
            token.set_sensitive(true);
            headers.insert(crate::providers::plugins::TOKEN_HEADER, token);
        }
        Ok(headers)
    }
}

pub(crate) fn build_request_headers(
    headers: &BTreeMap<String, String>,
    content_encoding: Option<&str>,
    allow_passthrough_content_encoding: bool,
) -> Result<HeaderMap, ExecutionRuntimeTransportError> {
    let mut out = HeaderMap::new();
    let connection_declared = aether_http::connection_declared_header_names(
        headers
            .iter()
            .filter(|(name, _)| name.eq_ignore_ascii_case(http::header::CONNECTION.as_str()))
            .map(|(_, value)| value.as_str()),
    );
    let normalized_content_encoding = normalize_content_encoding(content_encoding);
    if let Some(encoding) = normalized_content_encoding.as_deref() {
        if !matches!(encoding, "gzip" | "zstd") && !allow_passthrough_content_encoding {
            return Err(ExecutionRuntimeTransportError::UnsupportedContentEncoding(
                encoding.to_string(),
            ));
        }
    }
    for (key, value) in headers {
        let normalized_key = key.trim().to_ascii_lowercase();
        if crate::api::headers::should_skip_request_header(&normalized_key)
            || is_hop_by_hop_header(&normalized_key)
            || connection_declared.contains(&normalized_key)
            || normalized_key == "content-encoding"
            || normalized_key == EXECUTION_REQUEST_FOLLOW_REDIRECTS_HEADER
            || normalized_key == EXECUTION_REQUEST_HTTP1_ONLY_HEADER
            || normalized_key == LEGACY_EXECUTION_REQUEST_ACCEPT_INVALID_CERTS_HEADER
            || normalized_key == EXECUTION_RESPONSE_BODY_MODE_HEADER
            || normalized_key == EXECUTION_RESPONSE_BODY_LIMIT_HEADER
        {
            continue;
        }

        let header_name = HeaderName::from_bytes(key.as_bytes())
            .map_err(|_| ExecutionRuntimeTransportError::InvalidHeaderName(key.clone()))?;
        let header_value = HeaderValue::from_str(value)
            .map_err(|_| ExecutionRuntimeTransportError::InvalidHeaderValue(key.clone()))?;
        out.insert(header_name, header_value);
    }
    if let Some(encoding) = normalized_content_encoding {
        out.insert(
            reqwest::header::CONTENT_ENCODING,
            HeaderValue::from_str(&encoding).map_err(|_| {
                ExecutionRuntimeTransportError::InvalidHeaderValue("content-encoding".into())
            })?,
        );
    }
    Ok(out)
}

pub(super) fn resolve_execution_transport_controls(
    headers: &BTreeMap<String, String>,
) -> ExecutionTransportControls {
    ExecutionTransportControls {
        follow_redirects: execution_transport_header_value(
            headers,
            EXECUTION_REQUEST_FOLLOW_REDIRECTS_HEADER,
        )
        .and_then(|value| parse_execution_transport_bool(value)),
        http1_only: execution_transport_header_value(headers, EXECUTION_REQUEST_HTTP1_ONLY_HEADER)
            .and_then(|value| parse_execution_transport_bool(value))
            .unwrap_or(false),
    }
}

pub(crate) fn execution_response_body_mode(plan: &ExecutionPlan) -> ExecutionResponseBodyMode {
    if plan.stream
        || plan.body.body_bytes_b64.is_none()
        || !plan
            .client_api_format
            .trim()
            .eq_ignore_ascii_case(plan.provider_api_format.trim())
    {
        return ExecutionResponseBodyMode::StructuredJson;
    }

    ExecutionResponseBodyMode::from_header_value(execution_transport_header_value(
        &plan.headers,
        EXECUTION_RESPONSE_BODY_MODE_HEADER,
    ))
}

pub(super) fn execution_transport_header_value<'a>(
    headers: &'a BTreeMap<String, String>,
    target: &str,
) -> Option<&'a str> {
    headers
        .iter()
        .find(|(name, _)| name.eq_ignore_ascii_case(target))
        .map(|(_, value)| value.as_str())
}

fn parse_execution_transport_bool(value: &str) -> Option<bool> {
    match value.trim().to_ascii_lowercase().as_str() {
        "1" | "true" | "yes" | "on" => Some(true),
        "0" | "false" | "no" | "off" => Some(false),
        _ => None,
    }
}

pub(crate) fn build_request_body(
    plan: &ExecutionPlan,
) -> Result<Vec<u8>, ExecutionRuntimeTransportError> {
    if plan.body.json_body.is_some() && plan.body.body_bytes_b64.is_some() {
        return Err(ExecutionRuntimeTransportError::RequestBodyAmbiguous);
    }
    let body_limit = crate::api::headers::max_internal_buffered_body_bytes();
    let mut body_bytes = if let Some(json_body) = plan.body.json_body.as_ref() {
        serialize_json_body_with_limit(json_body, body_limit)?
    } else if let Some(body_b64) = plan.body.body_bytes_b64.as_deref() {
        decode_base64_body_with_limit(body_b64, body_limit)?
    } else {
        Vec::new()
    };

    if plan.body.json_body.is_some() {
        body_bytes = match normalize_content_encoding(plan.content_encoding.as_deref()).as_deref() {
            Some("gzip") => gzip_bytes(&body_bytes)?,
            Some("zstd") => zstd_bytes(&body_bytes)?,
            _ => body_bytes,
        };
    }

    Ok(body_bytes)
}

fn normalize_content_encoding(value: Option<&str>) -> Option<String> {
    value
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(|value| value.to_ascii_lowercase())
}

fn gzip_bytes(body_bytes: &[u8]) -> Result<Vec<u8>, ExecutionRuntimeTransportError> {
    let mut encoder = GzEncoder::new(Vec::new(), Compression::default());
    encoder
        .write_all(body_bytes)
        .map_err(|err| ExecutionRuntimeTransportError::RelayError(err.to_string()))?;
    encoder
        .finish()
        .map_err(|err| ExecutionRuntimeTransportError::RelayError(err.to_string()))
}

fn zstd_bytes(body_bytes: &[u8]) -> Result<Vec<u8>, ExecutionRuntimeTransportError> {
    zstd::stream::encode_all(std::io::Cursor::new(body_bytes), 3)
        .map_err(|err| ExecutionRuntimeTransportError::RelayError(err.to_string()))
}
