use std::collections::BTreeMap;
use std::io::{self, Write};

use crate::facts::{
    resolve_provider_cache_ttl_minutes, UsageBodyCaptureState,
    PROVIDER_CACHE_TTL_MINUTES_METADATA_KEY, PROVIDER_REASONING_EFFORT_METADATA_KEY,
    PROVIDER_SERVICE_TIER_METADATA_KEY, REQUESTED_REASONING_EFFORT_METADATA_KEY,
};
use aether_data_types::DataLayerError;
use serde::ser::{Impossible, SerializeMap, SerializeStruct};
use serde::{Serialize, Serializer};
use serde_json::Value;

use super::{BorrowedUsageEventEnvelope, UsageEvent, UsageEventData, USAGE_EVENT_VERSION};
use crate::facts::mark_usage_capture_memory_omitted;
use crate::request_metadata::{
    attach_client_request_body_metadata, attach_provider_request_body_metadata,
    attach_provider_response_body_metadata, attach_provider_response_model_metadata,
    clear_client_request_body_metadata, clear_provider_request_body_metadata,
    request_body_derived_facts_action, RequestBodyDerivedFactsAction,
};

const DIAGNOSTIC_FIELDS: [&str; 8] = [
    "request_body",
    "provider_request_body",
    "response_body",
    "client_response_body",
    "request_headers",
    "provider_request_headers",
    "response_headers",
    "client_response_headers",
];
const BODY_STATE_FIELDS: [&str; 4] = [
    "request_body_state",
    "provider_request_body_state",
    "response_body_state",
    "client_response_body_state",
];
const BODY_METADATA_KEYS: [&str; 4] =
    ["request", "provider_request", "response", "client_response"];

#[derive(Debug)]
pub struct EncodedUsageEvent {
    pub fields: BTreeMap<String, String>,
    pub diagnostics_omitted: bool,
}

pub(super) fn encode(
    event: &UsageEvent,
    max_bytes: usize,
) -> Result<EncodedUsageEvent, DataLayerError> {
    let mut writer = BoundedJsonWriter::new(max_bytes);
    if writer.serialize(&envelope(event, &event.data))? {
        return writer.into_event(false);
    }

    // Conservatively reject oversized original metadata before cloning it, even
    // when later fact normalization could make that metadata smaller.
    let core = ProjectedData {
        data: &event.data,
        overrides: None,
    };
    if !writer.serialize(&envelope(event, &core))? {
        return Err(wire_limit_error(max_bytes));
    }

    let overrides = WireOverrides::new(&event.data)?;
    let projected = ProjectedData {
        data: &event.data,
        overrides: Some(&overrides),
    };
    if !writer.serialize(&envelope(event, &projected))? {
        return Err(wire_limit_error(max_bytes));
    }
    writer.into_event(true)
}

fn envelope<'a, T: Serialize + ?Sized>(
    event: &'a UsageEvent,
    data: &'a T,
) -> BorrowedUsageEventEnvelope<'a, T> {
    BorrowedUsageEventEnvelope {
        v: USAGE_EVENT_VERSION,
        event_type: event.event_type,
        request_id: &event.request_id,
        timestamp_ms: event.timestamp_ms,
        data,
    }
}

fn wire_limit_error(max_bytes: usize) -> DataLayerError {
    DataLayerError::InvalidInput(format!(
        "usage event exceeds the {max_bytes}-byte wire limit after omitting diagnostic bodies and headers"
    ))
}

struct BoundedJsonWriter {
    bytes: Vec<u8>,
    max_bytes: usize,
    exceeded: bool,
}

impl BoundedJsonWriter {
    fn new(max_bytes: usize) -> Self {
        Self {
            bytes: Vec::new(),
            max_bytes,
            exceeded: false,
        }
    }

    fn serialize<T: Serialize + ?Sized>(&mut self, value: &T) -> Result<bool, DataLayerError> {
        self.bytes.clear();
        self.exceeded = false;
        match serde_json::to_writer(&mut *self, value) {
            Ok(()) => Ok(true),
            Err(_) if self.exceeded => Ok(false),
            Err(error) => Err(DataLayerError::UnexpectedValue(format!(
                "failed to serialize usage event payload: {error}"
            ))),
        }
    }

    fn into_event(self, diagnostics_omitted: bool) -> Result<EncodedUsageEvent, DataLayerError> {
        let payload = String::from_utf8(self.bytes).map_err(|error| {
            DataLayerError::UnexpectedValue(format!("usage event JSON was not UTF-8: {error}"))
        })?;
        Ok(EncodedUsageEvent {
            fields: BTreeMap::from([("payload".to_string(), payload)]),
            diagnostics_omitted,
        })
    }
}

impl Write for BoundedJsonWriter {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        if bytes.len() > self.max_bytes.saturating_sub(self.bytes.len()) {
            self.exceeded = true;
            return Err(io::Error::other("usage event wire limit exceeded"));
        }
        let required = self.bytes.len() + bytes.len();
        if required > self.bytes.capacity() {
            let capacity = required
                .max(self.bytes.capacity().saturating_mul(2))
                .min(self.max_bytes);
            self.bytes
                .try_reserve_exact(capacity - self.bytes.len())
                .map_err(|error| {
                    io::Error::other(format!("usage event wire allocation failed: {error}"))
                })?;
        }
        self.bytes.extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

struct WireOverrides {
    truncated: [bool; 4],
    metadata: Option<Value>,
}

impl WireOverrides {
    fn new(data: &UsageEventData) -> Result<Self, DataLayerError> {
        // The full v1 consumer decodes a JSON null Option<Value> as no body.
        let request_body = data.request_body.as_ref().filter(|body| !body.is_null());
        let provider_request_body = data
            .provider_request_body
            .as_ref()
            .filter(|body| !body.is_null());
        let body_cache_ttl = resolve_provider_cache_ttl_minutes(
            data.endpoint_api_format
                .as_deref()
                .or(data.api_format.as_deref()),
            data.target_model.as_deref().or(Some(data.model.as_str())),
            Some(data.model.as_str()),
            provider_request_body,
        );
        if body_cache_ttl.is_some()
            && data.provider_request_body_state == Some(UsageBodyCaptureState::None)
        {
            return Err(DataLayerError::InvalidInput(
                "usage event cannot omit a provider request body whose cache TTL would be cleared by its explicit none capture state"
                    .to_string(),
            ));
        }
        let mut metadata = data.request_metadata.clone();
        match request_body_derived_facts_action(request_body, data.request_body_state) {
            RequestBodyDerivedFactsAction::Refresh => {
                if request_body.is_some_and(|body| !body.is_object()) {
                    if let Some(Value::Object(object)) = metadata.as_mut() {
                        object.remove(REQUESTED_REASONING_EFFORT_METADATA_KEY);
                    }
                } else {
                    metadata = attach_client_request_body_metadata(metadata, request_body);
                }
            }
            RequestBodyDerivedFactsAction::Clear
                if request_body.is_some() || data.request_body_state.is_some() =>
            {
                metadata = clear_client_request_body_metadata(metadata);
            }
            RequestBodyDerivedFactsAction::Clear | RequestBodyDerivedFactsAction::Preserve => {}
        }
        match request_body_derived_facts_action(
            provider_request_body,
            data.provider_request_body_state,
        ) {
            RequestBodyDerivedFactsAction::Refresh => {
                if provider_request_body.is_some_and(|body| !body.is_object()) {
                    // An authoritative scalar/array has no tier or reasoning,
                    // but billing still falls back to the metadata's cache TTL.
                    if let Some(Value::Object(object)) = metadata.as_mut() {
                        object.remove(PROVIDER_REASONING_EFFORT_METADATA_KEY);
                        object.remove(PROVIDER_SERVICE_TIER_METADATA_KEY);
                    }
                } else {
                    metadata = attach_provider_request_body_metadata(
                        metadata,
                        data.endpoint_api_format
                            .as_deref()
                            .or(data.api_format.as_deref()),
                        data.target_model.as_deref().or(Some(data.model.as_str())),
                        Some(data.model.as_str()),
                        provider_request_body,
                    );
                }
            }
            RequestBodyDerivedFactsAction::Clear
                if provider_request_body.is_some()
                    || data.provider_request_body_state.is_some() =>
            {
                metadata = clear_provider_request_body_metadata(metadata);
            }
            RequestBodyDerivedFactsAction::Clear | RequestBodyDerivedFactsAction::Preserve => {}
        }
        metadata = attach_provider_response_body_metadata(metadata, data.response_body.as_ref());
        metadata = attach_provider_response_model_metadata(
            metadata,
            request_body,
            data.request_body_state,
            data.api_format.as_deref(),
            data.response_body.as_ref(),
            data.response_body_state,
            data.endpoint_api_format.as_deref(),
        );
        // Billing reads raw-body TTL before metadata regardless of capture state.
        // Preserve that precedence independently of reasoning and tier authority.
        if let Some(cache_ttl) = body_cache_ttl {
            let object = metadata
                .get_or_insert_with(|| Value::Object(serde_json::Map::new()))
                .as_object_mut()
                .ok_or_else(|| {
                    DataLayerError::InvalidInput(
                        "usage event cannot preserve provider cache TTL in non-object metadata after omitting diagnostic bodies"
                            .to_string(),
                    )
                })?;
            object.insert(
                PROVIDER_CACHE_TTL_MINUTES_METADATA_KEY.to_string(),
                Value::Number(cache_ttl.into()),
            );
        }
        let truncated = [
            (data.request_body.as_ref(), data.request_body_state),
            (
                data.provider_request_body.as_ref(),
                data.provider_request_body_state,
            ),
            (data.response_body.as_ref(), data.response_body_state),
            (
                data.client_response_body.as_ref(),
                data.client_response_body_state,
            ),
        ]
        .map(|(body, state)| {
            body.is_some_and(|body| !body.is_null())
                && !matches!(
                    state,
                    Some(
                        UsageBodyCaptureState::None
                            | UsageBodyCaptureState::Disabled
                            | UsageBodyCaptureState::Unavailable
                    )
                )
        });
        for (truncated, key) in truncated.into_iter().zip(BODY_METADATA_KEYS) {
            if !truncated {
                continue;
            }
            mark_usage_capture_memory_omitted(&mut metadata, key);
            if let Some(entry) = metadata
                .as_mut()
                .and_then(|value| value.get_mut("body_capture"))
                .and_then(|value| value.get_mut(key))
                .and_then(Value::as_object_mut)
            {
                entry.insert(
                    "reason".to_string(),
                    Value::String("wire_limit_exceeded".to_string()),
                );
            }
        }
        Ok(Self {
            truncated,
            metadata,
        })
    }
}

struct ProjectedData<'a> {
    data: &'a UsageEventData,
    overrides: Option<&'a WireOverrides>,
}

impl Serialize for ProjectedData<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        self.data.serialize(FieldProjectionSerializer {
            map: serializer.serialize_map(None)?,
            overrides: self.overrides,
        })
    }
}

// Reuse UsageEventData's derived field traversal, including future fields and
// skip_serializing_if rules. Only diagnostic fields and explicit overrides differ.
struct FieldProjectionSerializer<'a, M> {
    map: M,
    overrides: Option<&'a WireOverrides>,
}

impl<M: SerializeMap> SerializeStruct for FieldProjectionSerializer<'_, M> {
    type Ok = M::Ok;
    type Error = M::Error;

    fn serialize_field<T: Serialize + ?Sized>(
        &mut self,
        key: &'static str,
        value: &T,
    ) -> Result<(), Self::Error> {
        if DIAGNOSTIC_FIELDS.contains(&key) {
            return Ok(());
        }
        if let Some(overrides) = self.overrides {
            if key == "request_metadata"
                || BODY_STATE_FIELDS
                    .iter()
                    .zip(overrides.truncated)
                    .any(|(state, truncated)| *state == key && truncated)
            {
                return Ok(());
            }
        }
        self.map.serialize_entry(key, value)
    }

    fn end(mut self) -> Result<Self::Ok, Self::Error> {
        if let Some(overrides) = self.overrides {
            for (key, truncated) in BODY_STATE_FIELDS.into_iter().zip(overrides.truncated) {
                if truncated {
                    self.map
                        .serialize_entry(key, &UsageBodyCaptureState::Truncated)?;
                }
            }
            if let Some(metadata) = overrides.metadata.as_ref() {
                self.map.serialize_entry("request_metadata", metadata)?;
            }
        }
        self.map.end()
    }
}

fn expected_struct<E: serde::ser::Error, T>() -> Result<T, E> {
    Err(E::custom("usage event data must serialize as a struct"))
}

macro_rules! reject_scalar_serialization {
    ($($name:ident($value:ident: $ty:ty)),* $(,)?) => {
        $(fn $name(self, $value: $ty) -> Result<Self::Ok, Self::Error> {
            let _ = $value;
            expected_struct()
        })*
    };
}

impl<M: SerializeMap> Serializer for FieldProjectionSerializer<'_, M> {
    type Ok = M::Ok;
    type Error = M::Error;
    type SerializeSeq = Impossible<Self::Ok, Self::Error>;
    type SerializeTuple = Impossible<Self::Ok, Self::Error>;
    type SerializeTupleStruct = Impossible<Self::Ok, Self::Error>;
    type SerializeTupleVariant = Impossible<Self::Ok, Self::Error>;
    type SerializeMap = Impossible<Self::Ok, Self::Error>;
    type SerializeStruct = Self;
    type SerializeStructVariant = Impossible<Self::Ok, Self::Error>;

    reject_scalar_serialization! {
        serialize_bool(value: bool), serialize_i8(value: i8), serialize_i16(value: i16),
        serialize_i32(value: i32), serialize_i64(value: i64), serialize_i128(value: i128),
        serialize_u8(value: u8), serialize_u16(value: u16), serialize_u32(value: u32),
        serialize_u64(value: u64), serialize_u128(value: u128), serialize_f32(value: f32),
        serialize_f64(value: f64), serialize_char(value: char), serialize_str(value: &str),
        serialize_bytes(value: &[u8]),
    }

    fn serialize_none(self) -> Result<Self::Ok, Self::Error> {
        expected_struct()
    }
    fn serialize_some<T: Serialize + ?Sized>(self, _: &T) -> Result<Self::Ok, Self::Error> {
        expected_struct()
    }
    fn serialize_unit(self) -> Result<Self::Ok, Self::Error> {
        expected_struct()
    }
    fn serialize_unit_struct(self, _: &'static str) -> Result<Self::Ok, Self::Error> {
        expected_struct()
    }
    fn serialize_unit_variant(
        self,
        _: &'static str,
        _: u32,
        _: &'static str,
    ) -> Result<Self::Ok, Self::Error> {
        expected_struct()
    }
    fn serialize_newtype_struct<T: Serialize + ?Sized>(
        self,
        _: &'static str,
        _: &T,
    ) -> Result<Self::Ok, Self::Error> {
        expected_struct()
    }
    fn serialize_newtype_variant<T: Serialize + ?Sized>(
        self,
        _: &'static str,
        _: u32,
        _: &'static str,
        _: &T,
    ) -> Result<Self::Ok, Self::Error> {
        expected_struct()
    }
    fn serialize_seq(self, _: Option<usize>) -> Result<Self::SerializeSeq, Self::Error> {
        expected_struct()
    }
    fn serialize_tuple(self, _: usize) -> Result<Self::SerializeTuple, Self::Error> {
        expected_struct()
    }
    fn serialize_tuple_struct(
        self,
        _: &'static str,
        _: usize,
    ) -> Result<Self::SerializeTupleStruct, Self::Error> {
        expected_struct()
    }
    fn serialize_tuple_variant(
        self,
        _: &'static str,
        _: u32,
        _: &'static str,
        _: usize,
    ) -> Result<Self::SerializeTupleVariant, Self::Error> {
        expected_struct()
    }
    fn serialize_map(self, _: Option<usize>) -> Result<Self::SerializeMap, Self::Error> {
        expected_struct()
    }
    fn serialize_struct(
        self,
        _: &'static str,
        _: usize,
    ) -> Result<Self::SerializeStruct, Self::Error> {
        Ok(self)
    }
    fn serialize_struct_variant(
        self,
        _: &'static str,
        _: u32,
        _: &'static str,
        _: usize,
    ) -> Result<Self::SerializeStructVariant, Self::Error> {
        expected_struct()
    }
}
#[cfg(test)]
mod tests;
