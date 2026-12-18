use crate::execution::serving::api::SseRecordReader;
use aether_contracts::StandardizedUsage;
use aether_data_contracts::repository::usage::extract_provider_actual_service_tier_from_response;
use aether_usage_runtime::{map_usage, map_usage_from_response};
use serde::de::{IgnoredAny, MapAccess, SeqAccess, Visitor};
use serde::{Deserialize, Deserializer};
use serde_json::Value;

use super::commit_policy::find_sse_record_boundary;

/// Retain only the current protocol record and the latest usage signal. This
/// preserves the old captured-body billing fallback when audit capture stops.
pub(super) struct StreamUsageFallback {
    record: Vec<u8>,
    limit: usize,
    dropping_record: bool,
    json_body: Option<bool>,
    latest_usage: Option<StandardizedUsage>,
    latest_service_tier: Option<String>,
    claude_usage: Value,
    claude_usage_observed: bool,
    #[cfg(test)]
    copied_record_bytes: usize,
}

impl StreamUsageFallback {
    pub(super) fn new(limit: usize) -> Self {
        Self {
            record: Vec::new(),
            limit,
            dropping_record: false,
            json_body: None,
            latest_usage: None,
            latest_service_tier: None,
            claude_usage: Value::Object(serde_json::Map::new()),
            claude_usage_observed: false,
            #[cfg(test)]
            copied_record_bytes: 0,
        }
    }

    pub(super) fn observe(&mut self, context: &Value, chunk: &[u8]) {
        self.observe_inner::<true>(context, chunk);
    }

    fn observe_inner<const BORROW_COMPLETE_RECORDS: bool>(
        &mut self,
        context: &Value,
        chunk: &[u8],
    ) {
        if self.json_body.is_none() {
            self.json_body = chunk
                .iter()
                .find(|byte| !byte.is_ascii_whitespace())
                .map(|byte| matches!(byte, b'{' | b'['));
        }
        if self.json_body == Some(true) {
            if self.record.len().saturating_add(chunk.len()) > self.limit {
                self.record = Vec::new();
                self.dropping_record = true;
            } else if !self.dropping_record {
                self.append_record(chunk);
            }
            return;
        }
        let mut remaining = chunk;
        while !remaining.is_empty() {
            if BORROW_COMPLETE_RECORDS && self.record.is_empty() && !self.dropping_record {
                if let Some((end, separator)) = find_sse_record_boundary(remaining) {
                    let mut consumed = end + separator;
                    // The buffered path processes CR and LF separately, so a
                    // final CR already ends the record and leaves its LF behind.
                    // Preserve that boundary and its contribution to the next limit.
                    if remaining[..consumed].ends_with(b"\r\n") {
                        consumed -= 1;
                    }
                    if consumed <= self.limit {
                        self.observe_record(context, &remaining[..consumed]);
                        remaining = &remaining[consumed..];
                        continue;
                    }
                }
            }
            // Only incomplete or oversized records need the original carry path.
            let part_len = remaining
                .iter()
                .position(|byte| matches!(byte, b'\r' | b'\n'))
                .map_or(remaining.len(), |index| index + 1);
            let (part, rest) = remaining.split_at(part_len);
            remaining = rest;
            let scan_start = self.record.len().saturating_sub(3);
            if self.record.len().saturating_add(part.len()) > self.limit {
                self.dropping_record = true;
                let suffix = self.record.len().saturating_sub(3);
                self.record = self.record[suffix..].to_vec();
            }
            if self.dropping_record {
                let boundary = find_sse_record_boundary(&self.record).is_some()
                    || self
                        .record
                        .last()
                        .is_some_and(|byte| matches!(byte, b'\r' | b'\n'))
                        && matches!(part, b"\n" | b"\r" | b"\r\n")
                        && !(self.record.last() == Some(&b'\r') && part == b"\n");
                self.record = part[part.len().saturating_sub(3)..].to_vec();
                if boundary {
                    self.record = Vec::new();
                    self.dropping_record = false;
                }
                continue;
            }
            self.append_record(part);
            if find_sse_record_boundary(&self.record[scan_start..]).is_some() {
                let record = std::mem::take(&mut self.record);
                self.observe_record(context, &record);
            }
        }
    }

    pub(super) fn finish(&mut self, context: &Value) -> Option<StandardizedUsage> {
        let record = std::mem::take(&mut self.record);
        if !self.dropping_record && !record.is_empty() {
            self.observe_record(context, &record);
        }
        self.latest_usage.take()
    }

    pub(super) fn take_service_tier(&mut self) -> Option<String> {
        self.latest_service_tier.take()
    }

    fn append_record(&mut self, bytes: &[u8]) {
        #[cfg(test)]
        {
            self.copied_record_bytes += bytes.len();
        }
        let required = self.record.len().saturating_add(bytes.len());
        if required > self.record.capacity() {
            let capacity = required
                .max(self.record.capacity().saturating_mul(2))
                .min(self.limit);
            self.record.reserve_exact(capacity - self.record.len());
        }
        self.record.extend_from_slice(bytes);
    }

    fn observe_record(&mut self, context: &Value, record: &[u8]) {
        // Content-only events do not need another JSON parse.
        let image_response = is_openai_image_api(provider_format(context));
        if !record.contains(&b'\\')
            && !record.windows(5).any(|part| {
                matches!(part, b"usage" | b"_tier" | b"speed")
                    || image_response && matches!(part, b"\"data" | b"resul")
            })
        {
            return;
        }
        let Ok(record) = std::str::from_utf8(record) else {
            return;
        };
        let mut data_lines = record
            .split(['\r', '\n'])
            .filter_map(|line| line.trim().strip_prefix("data:").map(str::trim));
        let Some(first) = data_lines.next() else {
            self.observe_json(context, record, None);
            return;
        };
        if data_lines.next().is_none() {
            let event = record
                .split(['\r', '\n'])
                .rev()
                .find_map(|line| line.strip_prefix("event:").map(str::trim));
            self.observe_json(context, first, event);
            return;
        }
        let mut reader = SseRecordReader::new(self.limit);
        let mut bytes = record.as_bytes();
        let parsed = match reader.next_record(&mut bytes) {
            Some(result) => result.ok(),
            None => reader.finish(),
        };
        if let Some(parsed) = parsed {
            if let Some(payload) = parsed
                .data
                .as_deref()
                .and_then(|data| std::str::from_utf8(data).ok())
            {
                self.observe_json(context, payload, parsed.event.as_deref());
            }
        }
    }

    fn observe_json(&mut self, context: &Value, json: &str, declared_event: Option<&str>) {
        // serde ignores text/image/output fields instead of allocating another
        // copy of a large completed response just to recover its usage object.
        let Ok(envelope) = serde_json::from_str::<UsageEnvelope>(json) else {
            return;
        };
        let provider_format = provider_format(context);
        let image_count = is_openai_image_api(provider_format)
            .then(|| envelope.image_count())
            .flatten();
        let envelope = envelope.into_value();
        if let Some(tier) = extract_provider_actual_service_tier_from_response(Some(&envelope)) {
            self.latest_service_tier = Some(tier);
        }
        // Anthropic alone sends partial usage. Keep only fields the mapper reads;
        // unknown fields must not accumulate across the lifetime of the stream.
        let provider_family = provider_format.split(':').next().unwrap_or_default().trim();
        if provider_family.eq_ignore_ascii_case("claude")
            || provider_family.eq_ignore_ascii_case("anthropic")
        {
            let event_type = envelope
                .get("type")
                .and_then(Value::as_str)
                .or(declared_event);
            let raw_usage = match event_type {
                Some("message_start") => {
                    self.claude_usage = Value::Object(serde_json::Map::new());
                    self.claude_usage_observed = false;
                    envelope.pointer("/message/usage")
                }
                Some("message_delta") => envelope.get("usage"),
                _ => None,
            };
            if let Some(raw_usage) = raw_usage.and_then(Value::as_object) {
                self.claude_usage_observed |= !raw_usage.is_empty();
                merge_claude_usage_projection(&mut self.claude_usage, raw_usage);
                let usage = map_usage(&self.claude_usage, provider_format);
                if usage.has_token_signal() || self.claude_usage_observed {
                    self.latest_usage = Some(usage);
                }
                return;
            }
        }
        let mut usage = map_usage_from_response(&envelope, provider_format);
        if let Some(image_count) = image_count {
            usage.request_count = image_count;
            usage
                .dimensions
                .insert("image_count".to_owned(), Value::from(image_count));
        }
        if usage.has_token_signal() || contains_explicit_usage(&envelope) {
            self.latest_usage = Some(usage);
        }
    }
}

fn provider_format(context: &Value) -> &str {
    [
        "provider_stream_event_api_format",
        "provider_stream_api_format",
        "provider_api_format",
    ]
    .into_iter()
    .filter_map(|field| context.get(field).and_then(Value::as_str))
    .map(str::trim)
    .find(|value| !value.is_empty())
    .unwrap_or_default()
}

fn is_openai_image_api(api_format: &str) -> bool {
    let mut parts = api_format.split(':').map(str::trim);
    parts
        .next()
        .is_some_and(|part| part.eq_ignore_ascii_case("openai"))
        && parts
            .next()
            .is_some_and(|part| part.eq_ignore_ascii_case("image"))
}

fn merge_claude_usage_projection(target: &mut Value, incoming: &serde_json::Map<String, Value>) {
    let target = target.as_object_mut().expect("Claude usage is an object");
    for key in [
        "input_tokens",
        "output_tokens",
        "cache_creation_input_tokens",
        "cache_read_input_tokens",
        "total_tokens",
    ] {
        if let Some(value) = incoming.get(key) {
            target.insert(key.to_owned(), usage_integer_or_null(value));
        }
    }
    if let Some(value) = incoming.get("cache_creation") {
        let projected = value.as_object().map(|object| {
            ["ephemeral_5m_input_tokens", "ephemeral_1h_input_tokens"]
                .into_iter()
                .filter_map(|key| {
                    object
                        .get(key)
                        .map(|value| (key.to_owned(), usage_integer_or_null(value)))
                })
                .collect::<serde_json::Map<_, _>>()
        });
        // The original merge replaces this whole subobject, including an empty
        // or malformed replacement. Do not merge its leaves with older values.
        target.insert(
            "cache_creation".to_owned(),
            projected.map(Value::Object).unwrap_or(Value::Null),
        );
    }
}

fn usage_integer_or_null(value: &Value) -> Value {
    value.as_i64().map(Value::from).unwrap_or(Value::Null)
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct UsageEnvelope {
    #[serde(rename = "type")]
    event_type: Option<String>,
    #[serde(deserialize_with = "deserialize_present_usage")]
    usage: Option<Value>,
    #[serde(
        rename = "usageMetadata",
        deserialize_with = "deserialize_present_usage"
    )]
    usage_metadata: Option<Value>,
    service_tier: Option<Value>,
    speed: Option<Value>,
    #[serde(deserialize_with = "deserialize_nested_usage")]
    response: Option<Box<UsageEnvelope>>,
    #[serde(deserialize_with = "deserialize_nested_usage")]
    message: Option<Box<UsageEnvelope>>,
    #[serde(deserialize_with = "deserialize_nested_usage")]
    item: Option<Box<UsageEnvelope>>,
    #[serde(deserialize_with = "deserialize_usage_array")]
    candidates: Option<Vec<UsageEnvelope>>,
    #[serde(deserialize_with = "deserialize_usage_array")]
    chunks: Option<Vec<UsageEnvelope>>,
    data: ImageResponseCount,
    result: ImageResponseCount,
}

fn deserialize_present_usage<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<Value>, D::Error> {
    // A present null stops the mapper's search through nested or older usage.
    // Missing fields still use the envelope's default None.
    Value::deserialize(deserializer).map(Some)
}

#[derive(Default)]
enum ImageResponseCount {
    #[default]
    Empty,
    Array(usize),
    Single,
}

impl<'de> Deserialize<'de> for ImageResponseCount {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct ImageCountVisitor;

        impl<'de> Visitor<'de> for ImageCountVisitor {
            type Value = ImageResponseCount;

            fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str("an image response result")
            }

            fn visit_seq<A: SeqAccess<'de>>(
                self,
                mut sequence: A,
            ) -> Result<Self::Value, A::Error> {
                let mut count = 0;
                while sequence.next_element::<IgnoredAny>()?.is_some() {
                    count += 1;
                }
                Ok(ImageResponseCount::Array(count))
            }

            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
                let mut nonempty = false;
                while map.next_entry::<IgnoredAny, IgnoredAny>()?.is_some() {
                    nonempty = true;
                }
                Ok(if nonempty {
                    ImageResponseCount::Single
                } else {
                    ImageResponseCount::Empty
                })
            }

            fn visit_str<E: serde::de::Error>(self, text: &str) -> Result<Self::Value, E> {
                Ok(if text.trim().is_empty() {
                    ImageResponseCount::Empty
                } else {
                    ImageResponseCount::Single
                })
            }

            fn visit_unit<E: serde::de::Error>(self) -> Result<Self::Value, E> {
                Ok(ImageResponseCount::Empty)
            }

            fn visit_bool<E: serde::de::Error>(self, _: bool) -> Result<Self::Value, E> {
                Ok(ImageResponseCount::Empty)
            }

            fn visit_i64<E: serde::de::Error>(self, _: i64) -> Result<Self::Value, E> {
                Ok(ImageResponseCount::Empty)
            }

            fn visit_u64<E: serde::de::Error>(self, _: u64) -> Result<Self::Value, E> {
                Ok(ImageResponseCount::Empty)
            }

            fn visit_f64<E: serde::de::Error>(self, _: f64) -> Result<Self::Value, E> {
                Ok(ImageResponseCount::Empty)
            }
        }

        deserializer.deserialize_any(ImageCountVisitor)
    }
}

enum UsageValue {
    Object(UsageEnvelope),
    Array(Vec<UsageEnvelope>),
    Ignored,
}

impl<'de> Deserialize<'de> for UsageValue {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct UsageValueVisitor;

        impl<'de> Visitor<'de> for UsageValueVisitor {
            type Value = UsageValue;

            fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str("an optional usage envelope")
            }

            fn visit_map<A: MapAccess<'de>>(self, map: A) -> Result<Self::Value, A::Error> {
                UsageEnvelope::deserialize(serde::de::value::MapAccessDeserializer::new(map))
                    .map(UsageValue::Object)
            }

            fn visit_seq<A: SeqAccess<'de>>(
                self,
                mut sequence: A,
            ) -> Result<Self::Value, A::Error> {
                let mut first = None;
                let mut envelopes = Vec::new();
                while let Some(value) = sequence.next_element::<UsageValue>()? {
                    let envelope = match value {
                        UsageValue::Object(envelope) => envelope,
                        UsageValue::Array(_) | UsageValue::Ignored => UsageEnvelope::default(),
                    };
                    if first.is_none() && envelopes.is_empty() {
                        first = Some(envelope);
                    } else if !envelope.is_empty() {
                        // Only candidates[0] is positional in the usage mapper.
                        // Keep that slot even if empty; subsequent empty slots
                        // cannot contribute usage, explicit-zero signals or tier.
                        if let Some(first) = first.take() {
                            envelopes.push(first);
                        }
                        envelopes.push(envelope);
                    }
                }
                if let Some(first) = first.filter(|first| !first.is_empty()) {
                    envelopes.push(first);
                }
                Ok(UsageValue::Array(envelopes))
            }

            fn visit_unit<E: serde::de::Error>(self) -> Result<Self::Value, E> {
                Ok(UsageValue::Ignored)
            }

            fn visit_bool<E: serde::de::Error>(self, _: bool) -> Result<Self::Value, E> {
                Ok(UsageValue::Ignored)
            }

            fn visit_i64<E: serde::de::Error>(self, _: i64) -> Result<Self::Value, E> {
                Ok(UsageValue::Ignored)
            }

            fn visit_u64<E: serde::de::Error>(self, _: u64) -> Result<Self::Value, E> {
                Ok(UsageValue::Ignored)
            }

            fn visit_f64<E: serde::de::Error>(self, _: f64) -> Result<Self::Value, E> {
                Ok(UsageValue::Ignored)
            }

            fn visit_str<E: serde::de::Error>(self, _: &str) -> Result<Self::Value, E> {
                Ok(UsageValue::Ignored)
            }
        }

        deserializer.deserialize_any(UsageValueVisitor)
    }
}

fn deserialize_nested_usage<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<Box<UsageEnvelope>>, D::Error> {
    match UsageValue::deserialize(deserializer)? {
        UsageValue::Object(envelope) => Ok(Some(Box::new(envelope))),
        UsageValue::Array(_) | UsageValue::Ignored => Ok(None),
    }
}

fn deserialize_usage_array<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<Vec<UsageEnvelope>>, D::Error> {
    match UsageValue::deserialize(deserializer)? {
        UsageValue::Array(envelopes) => Ok(Some(envelopes)),
        UsageValue::Object(_) | UsageValue::Ignored => Ok(None),
    }
}

impl UsageEnvelope {
    fn image_count(&self) -> Option<i64> {
        match self.data {
            ImageResponseCount::Array(count) if count > 0 => Some(count as i64),
            _ => match self.result {
                ImageResponseCount::Array(count) if count > 0 => Some(count as i64),
                ImageResponseCount::Single => Some(1),
                _ => None,
            },
        }
    }

    fn is_empty(&self) -> bool {
        self.event_type.is_none()
            && self.usage.is_none()
            && self.usage_metadata.is_none()
            && self.service_tier.is_none()
            && self.speed.is_none()
            && [&self.response, &self.message, &self.item]
                .into_iter()
                .all(|value| value.as_ref().is_none_or(|value| value.is_empty()))
            && [&self.candidates, &self.chunks].into_iter().all(|values| {
                values
                    .as_ref()
                    .is_none_or(|values| values.iter().all(Self::is_empty))
            })
    }

    fn into_value(self) -> Value {
        let mut object = serde_json::Map::new();
        if let Some(event_type) = self.event_type {
            object.insert("type".to_string(), Value::String(event_type));
        }
        for (key, value) in [
            ("usage", self.usage),
            ("usageMetadata", self.usage_metadata),
            ("service_tier", self.service_tier),
            ("speed", self.speed),
        ] {
            if let Some(value) = value {
                object.insert(key.to_string(), value);
            }
        }
        for (key, value) in [
            ("response", self.response),
            ("message", self.message),
            ("item", self.item),
        ] {
            if let Some(value) = value {
                object.insert(key.to_string(), value.into_value());
            }
        }
        for (key, values) in [("candidates", self.candidates), ("chunks", self.chunks)] {
            if let Some(values) = values.filter(|values| !values.is_empty()) {
                object.insert(
                    key.to_string(),
                    Value::Array(values.into_iter().map(Self::into_value).collect()),
                );
            }
        }
        Value::Object(object)
    }
}

fn contains_explicit_usage(value: &Value) -> bool {
    ["usage", "usageMetadata"].into_iter().any(|key| {
        value
            .get(key)
            .and_then(Value::as_object)
            .is_some_and(|value| !value.is_empty())
    }) || ["response", "message", "item"]
        .into_iter()
        .any(|key| value.get(key).is_some_and(contains_explicit_usage))
        || ["candidates", "chunks"].into_iter().any(|key| {
            value
                .get(key)
                .and_then(Value::as_array)
                .is_some_and(|values| values.iter().any(contains_explicit_usage))
        })
}

#[cfg(test)]
mod tests;
