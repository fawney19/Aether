use super::snapshots::metadata_usage_body_ref_value;
#[cfg(test)]
use super::snapshots::{maybe_insert_string_value, metadata_ref_value};
use crate::error::SqlxResultExt;
use aether_data_contracts::repository::usage::{
    canonical_usage_body_ref_for, read_decompressed_usage_json, usage_body_ref,
    UsageBodyCaptureState, UsageBodyField,
};
use aether_data_contracts::DataLayerError;
use flate2::read::GzDecoder;
use flate2::write::GzEncoder;
use flate2::Compression;
use serde_json::{Map, Value};
use sqlx::Row;
use std::io::{BufWriter, Write};

// Legacy inline body columns on public.usage are deprecated. Keep the threshold at zero so
// newly captured bodies always spill to usage_body_blobs and resolve through usage_http_audits.
pub(in crate::usage) const MAX_INLINE_USAGE_BODY_BYTES: usize = 0;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(in crate::usage) struct UsageBodyStorage {
    pub(in crate::usage) inline_json: Option<String>,
    pub(in crate::usage) detached_blob_bytes: Option<Vec<u8>>,
}

impl UsageBodyStorage {
    pub(in crate::usage) fn has_detached_blob(&self) -> bool {
        self.detached_blob_bytes.is_some()
    }
}

#[derive(Debug, Clone, PartialEq)]
pub(in crate::usage) struct UsageBodyColumn {
    pub(in crate::usage) value: Option<Value>,
    pub(in crate::usage) has_compressed_storage: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(in crate::usage) struct UsageHttpAuditRefs {
    pub(in crate::usage) request_body_ref: Option<String>,
    pub(in crate::usage) provider_request_body_ref: Option<String>,
    pub(in crate::usage) response_body_ref: Option<String>,
    pub(in crate::usage) client_response_body_ref: Option<String>,
}

impl UsageHttpAuditRefs {
    pub(in crate::usage) fn any_present(&self) -> bool {
        self.request_body_ref.is_some()
            || self.provider_request_body_ref.is_some()
            || self.response_body_ref.is_some()
            || self.client_response_body_ref.is_some()
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(in crate::usage) struct UsageHttpAuditStates {
    pub(in crate::usage) request_body_state: Option<UsageBodyCaptureState>,
    pub(in crate::usage) provider_request_body_state: Option<UsageBodyCaptureState>,
    pub(in crate::usage) response_body_state: Option<UsageBodyCaptureState>,
    pub(in crate::usage) client_response_body_state: Option<UsageBodyCaptureState>,
}

impl UsageHttpAuditStates {
    pub(in crate::usage) fn any_present(&self) -> bool {
        self.request_body_state.is_some()
            || self.provider_request_body_state.is_some()
            || self.response_body_state.is_some()
            || self.client_response_body_state.is_some()
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(in crate::usage) struct UsageHttpAuditHeaders<'a> {
    pub(in crate::usage) request_headers_json: Option<&'a str>,
    pub(in crate::usage) provider_request_headers_json: Option<&'a str>,
    pub(in crate::usage) response_headers_json: Option<&'a str>,
    pub(in crate::usage) client_response_headers_json: Option<&'a str>,
}

impl UsageHttpAuditHeaders<'_> {
    pub(in crate::usage) fn any_present(&self) -> bool {
        self.request_headers_json.is_some()
            || self.provider_request_headers_json.is_some()
            || self.response_headers_json.is_some()
            || self.client_response_headers_json.is_some()
    }
}

pub(in crate::usage) fn usage_capture_update_allowed(
    previous_usage: Option<(&str, &str)>,
    incoming_status: &str,
) -> bool {
    let Some((previous_status, previous_billing_status)) = previous_usage else {
        return true;
    };
    if previous_billing_status != "pending" {
        return false;
    }

    let previous_is_terminal = matches!(previous_status, "completed" | "failed" | "cancelled");
    let incoming_is_non_terminal = matches!(incoming_status, "pending" | "streaming");
    if previous_is_terminal && incoming_is_non_terminal {
        return false;
    }

    !(previous_status == "streaming" && incoming_status == "pending")
}

pub(in crate::usage) fn prepare_usage_body_storage(
    value: Option<&Value>,
) -> Result<UsageBodyStorage, DataLayerError> {
    let Some(value) = value else {
        return Ok(UsageBodyStorage {
            inline_json: None,
            detached_blob_bytes: None,
        });
    };
    let mut encoder = GzEncoder::new(Vec::new(), Compression::new(6));
    if MAX_INLINE_USAGE_BODY_BYTES == 0 {
        // Coalesce serde's punctuation/escape writes without allocating a full JSON buffer.
        let mut writer = BufWriter::with_capacity(8 * 1024, &mut encoder);
        serde_json::to_writer(&mut writer, value).map_err(|err| {
            let operation = if err.is_io() { "compress" } else { "serialize" };
            DataLayerError::UnexpectedValue(format!("failed to {operation} usage json: {err}"))
        })?;
        writer.into_inner().map_err(|err| {
            DataLayerError::UnexpectedValue(format!("failed to compress usage json: {err}"))
        })?;
    } else {
        let bytes = serde_json::to_vec(value).map_err(|err| {
            DataLayerError::UnexpectedValue(format!("failed to serialize usage json: {err}"))
        })?;
        if bytes.len() == MAX_INLINE_USAGE_BODY_BYTES {
            return Ok(UsageBodyStorage {
                inline_json: Some(String::from_utf8(bytes).map_err(|err| {
                    DataLayerError::UnexpectedValue(format!(
                        "failed to encode inline usage body as utf-8: {err}"
                    ))
                })?),
                detached_blob_bytes: None,
            });
        }
        encoder.write_all(&bytes).map_err(|err| {
            DataLayerError::UnexpectedValue(format!("failed to compress usage json: {err}"))
        })?;
    }
    let detached_blob_bytes = encoder.finish().map_err(|err| {
        DataLayerError::UnexpectedValue(format!("failed to finish usage json compression: {err}"))
    })?;
    Ok(UsageBodyStorage {
        inline_json: None,
        detached_blob_bytes: Some(detached_blob_bytes),
    })
}

pub(in crate::usage) fn usage_body_capture_state_for_storage(
    incoming_state: Option<UsageBodyCaptureState>,
    storage: &UsageBodyStorage,
    body_ref: Option<&str>,
) -> Option<UsageBodyCaptureState> {
    if matches!(
        incoming_state,
        Some(
            UsageBodyCaptureState::Disabled
                | UsageBodyCaptureState::Unavailable
                | UsageBodyCaptureState::None
        )
    ) {
        return incoming_state;
    }
    if storage.has_detached_blob() || body_ref.is_some() {
        return Some(UsageBodyCaptureState::Reference);
    }
    incoming_state
}

pub(in crate::usage) fn json_bind_text(
    value: Option<&Value>,
) -> Result<Option<String>, DataLayerError> {
    value
        .map(|value| {
            serde_json::to_string(value).map_err(|err| {
                DataLayerError::UnexpectedValue(format!("failed to serialize usage json: {err}"))
            })
        })
        .transpose()
}

pub(in crate::usage) fn usage_body_capture_state_bind_text(
    value: Option<UsageBodyCaptureState>,
) -> Option<&'static str> {
    value.map(UsageBodyCaptureState::as_str)
}

pub(in crate::usage) fn parse_usage_body_capture_state(
    value: &str,
) -> Option<UsageBodyCaptureState> {
    match value.trim() {
        "none" => Some(UsageBodyCaptureState::None),
        "inline" => Some(UsageBodyCaptureState::Inline),
        "reference" => Some(UsageBodyCaptureState::Reference),
        "truncated" => Some(UsageBodyCaptureState::Truncated),
        "disabled" => Some(UsageBodyCaptureState::Disabled),
        "unavailable" => Some(UsageBodyCaptureState::Unavailable),
        _ => None,
    }
}

#[cfg(test)]
pub(in crate::usage) fn usage_http_audit_body_refs(metadata: Option<&Value>) -> UsageHttpAuditRefs {
    let object = metadata.and_then(Value::as_object);
    UsageHttpAuditRefs {
        request_body_ref: metadata_ref_value(object, "request_body_ref"),
        provider_request_body_ref: metadata_ref_value(object, "provider_request_body_ref"),
        response_body_ref: metadata_ref_value(object, "response_body_ref"),
        client_response_body_ref: metadata_ref_value(object, "client_response_body_ref"),
    }
}

pub(in crate::usage) fn resolved_read_usage_body_ref(
    explicit_ref: Option<&str>,
    metadata: Option<&serde_json::Map<String, Value>>,
    request_id: &str,
    field: UsageBodyField,
    has_compressed_storage: bool,
    http_audit_ref: Option<&str>,
) -> Option<String> {
    explicit_ref
        .and_then(|body_ref| canonical_usage_body_ref_for(body_ref, request_id, field))
        .or_else(|| {
            http_audit_ref
                .and_then(|body_ref| canonical_usage_body_ref_for(body_ref, request_id, field))
        })
        .or_else(|| has_compressed_storage.then(|| usage_body_ref(request_id, field)))
        .or_else(|| metadata_usage_body_ref_value(metadata, request_id, field))
}

pub(in crate::usage) fn resolved_write_usage_body_ref(
    explicit_ref: Option<&str>,
    request_id: &str,
    field: UsageBodyField,
    has_compressed_storage: bool,
    http_audit_ref: Option<&str>,
) -> Option<String> {
    explicit_ref
        .and_then(|body_ref| canonical_usage_body_ref_for(body_ref, request_id, field))
        .or_else(|| has_compressed_storage.then(|| usage_body_ref(request_id, field)))
        .or_else(|| {
            http_audit_ref
                .and_then(|body_ref| canonical_usage_body_ref_for(body_ref, request_id, field))
        })
}

pub(in crate::usage) fn usage_http_audit_capture_mode(
    refs: &UsageHttpAuditRefs,
    body_values: [Option<&Value>; 4],
) -> &'static str {
    if refs.any_present() {
        return "ref_backed";
    }
    if body_values.iter().any(Option::is_some) {
        return "inline_legacy";
    }
    "none"
}

pub(in crate::usage) fn usage_json_column(
    row: &sqlx::postgres::PgRow,
    inline_column: &str,
    compressed_column: &str,
    resolve_compressed: bool,
) -> Result<UsageBodyColumn, DataLayerError> {
    let inline = row
        .try_get::<Option<Value>, _>(inline_column)
        .map_postgres_err()?;
    if inline.is_some() {
        return Ok(UsageBodyColumn {
            value: inline,
            has_compressed_storage: false,
        });
    }
    let compressed = row
        .try_get::<Option<Vec<u8>>, _>(compressed_column)
        .map_postgres_err()?;
    let has_compressed_storage = compressed.is_some();
    let value = if resolve_compressed {
        compressed
            .map(|bytes| inflate_usage_json_value(&bytes))
            .transpose()?
    } else {
        None
    };
    Ok(UsageBodyColumn {
        value,
        has_compressed_storage,
    })
}

pub(in crate::usage) fn inflate_usage_json_value(bytes: &[u8]) -> Result<Value, DataLayerError> {
    let json_bytes = read_decompressed_usage_json(GzDecoder::new(bytes))?;
    serde_json::from_slice(&json_bytes).map_err(|err| {
        DataLayerError::UnexpectedValue(format!("failed to parse decompressed usage json: {err}"))
    })
}

#[cfg(test)]
pub(in crate::usage) fn attach_compressed_body_refs(
    request_id: &str,
    metadata: Option<Value>,
    has_request_body_compressed: bool,
    has_provider_request_body_compressed: bool,
    has_response_body_compressed: bool,
    has_client_response_body_compressed: bool,
) -> Option<Value> {
    let mut metadata = match metadata {
        Some(Value::Object(object)) => object,
        Some(value) => return Some(value),
        None => Map::new(),
    };
    maybe_insert_usage_body_ref(
        &mut metadata,
        "request_body_ref",
        request_id,
        "request_body",
        has_request_body_compressed,
    );
    maybe_insert_usage_body_ref(
        &mut metadata,
        "provider_request_body_ref",
        request_id,
        "provider_request_body",
        has_provider_request_body_compressed,
    );
    maybe_insert_usage_body_ref(
        &mut metadata,
        "response_body_ref",
        request_id,
        "response_body",
        has_response_body_compressed,
    );
    maybe_insert_usage_body_ref(
        &mut metadata,
        "client_response_body_ref",
        request_id,
        "client_response_body",
        has_client_response_body_compressed,
    );
    (!metadata.is_empty()).then_some(Value::Object(metadata))
}

#[cfg(test)]
pub(in crate::usage) fn attach_usage_http_audit_body_refs(
    metadata: Option<Value>,
    refs: &UsageHttpAuditRefs,
) -> Option<Value> {
    if !refs.any_present() {
        return metadata;
    }

    let mut metadata = match metadata {
        Some(Value::Object(object)) => object,
        Some(value) => return Some(value),
        None => Map::new(),
    };
    maybe_insert_string_value(
        &mut metadata,
        "request_body_ref",
        refs.request_body_ref.as_deref(),
    );
    maybe_insert_string_value(
        &mut metadata,
        "provider_request_body_ref",
        refs.provider_request_body_ref.as_deref(),
    );
    maybe_insert_string_value(
        &mut metadata,
        "response_body_ref",
        refs.response_body_ref.as_deref(),
    );
    maybe_insert_string_value(
        &mut metadata,
        "client_response_body_ref",
        refs.client_response_body_ref.as_deref(),
    );
    (!metadata.is_empty()).then_some(Value::Object(metadata))
}

pub(in crate::usage) fn prepare_request_metadata_for_body_storage<const N: usize>(
    metadata: Option<Value>,
    body_fields: [(
        UsageBodyField,
        &UsageBodyStorage,
        Option<&Value>,
        Option<&str>,
    ); N],
) -> Option<Value> {
    let mut metadata = match metadata {
        Some(Value::Object(object)) => object,
        Some(value) => {
            let mut object = Map::new();
            object.insert("request_metadata".to_string(), value);
            object
        }
        None => Map::new(),
    };
    let should_replace = !metadata.is_empty()
        || body_fields.iter().any(|(_, storage, value, explicit_ref)| {
            storage.has_detached_blob() || value.is_some() || explicit_ref.is_some()
        });
    if !should_replace {
        return None;
    }

    for (field, storage, value, explicit_ref) in body_fields {
        if storage.has_detached_blob() || value.is_some() || explicit_ref.is_some() {
            let ref_key = field.as_ref_key();
            metadata.remove(ref_key);
        }
    }

    Some(Value::Object(metadata))
}

#[cfg(test)]
fn maybe_insert_usage_body_ref(
    metadata: &mut Map<String, Value>,
    key: &str,
    request_id: &str,
    field: &str,
    should_insert: bool,
) {
    if !should_insert || metadata.contains_key(key) {
        return;
    }
    metadata.insert(
        key.to_string(),
        Value::String(usage_body_ref(
            request_id,
            UsageBodyField::from_storage_field(field).expect("known usage body field"),
        )),
    );
}

pub(in crate::usage) fn usage_body_sql_columns(
    field: UsageBodyField,
) -> (&'static str, &'static str) {
    match field {
        UsageBodyField::RequestBody => ("request_body", "request_body_compressed"),
        UsageBodyField::ProviderRequestBody => {
            ("provider_request_body", "provider_request_body_compressed")
        }
        UsageBodyField::ResponseBody => ("response_body", "response_body_compressed"),
        UsageBodyField::ClientResponseBody => {
            ("client_response_body", "client_response_body_compressed")
        }
    }
}
