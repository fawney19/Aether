use aether_contracts::ResponseBody;
use serde_json::Value;
use std::collections::BTreeMap;

use crate::execution::runtime::transport::{
    decode_base64_body_with_limit,
    serialize_json_body_with_limit as serialize_transport_json_body_with_limit,
};
use crate::GatewayError;

type DecodedBody = (Vec<u8>, Option<serde_json::Value>, Option<String>);

fn serialize_json_body_with_limit(body: &Value, limit: usize) -> Result<Vec<u8>, GatewayError> {
    serialize_transport_json_body_with_limit(body, limit)
        .map_err(|error| GatewayError::Internal(error.to_string()))
}

pub(super) fn decode_execution_result_body(
    body: Option<ResponseBody>,
    headers: &mut BTreeMap<String, String>,
) -> Result<DecodedBody, GatewayError> {
    decode_execution_result_body_with_limit(
        body,
        headers,
        crate::api::headers::max_internal_buffered_body_bytes(),
    )
}

pub(super) fn decode_execution_result_body_with_limit(
    body: Option<ResponseBody>,
    headers: &mut BTreeMap<String, String>,
    body_limit: usize,
) -> Result<DecodedBody, GatewayError> {
    let Some(body) = body else {
        return Ok((Vec::new(), None, None));
    };
    let ResponseBody {
        json_body,
        body_bytes_b64,
    } = body;
    if let Some(body_bytes_b64) = body_bytes_b64 {
        let bytes = decode_base64_body_with_limit(&body_bytes_b64, body_limit)
            .map_err(|err| GatewayError::Internal(err.to_string()))?;
        return Ok((bytes, json_body, Some(body_bytes_b64)));
    }

    if let Some(json_body) = json_body {
        remove_header_case_insensitive(headers, "content-encoding");
        remove_header_case_insensitive(headers, "content-length");
        headers
            .entry("content-type".to_string())
            .or_insert_with(|| "application/json".to_string());
        let bytes = serialize_json_body_with_limit(&json_body, body_limit)?;
        headers.insert("content-length".to_string(), bytes.len().to_string());
        return Ok((bytes, Some(json_body), None));
    }

    Ok((Vec::new(), None, None))
}

fn remove_header_case_insensitive(headers: &mut BTreeMap<String, String>, name: &str) {
    if let Some(existing_key) = headers
        .keys()
        .find(|key| key.eq_ignore_ascii_case(name))
        .cloned()
    {
        headers.remove(&existing_key);
    }
}

#[cfg(test)]
mod tests;
