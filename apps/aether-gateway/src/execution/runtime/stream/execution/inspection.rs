use super::sse::SSE_TERMINAL_DETECTOR_MAX_LINE_BYTES;
use crate::execution::serving::api::extract_provider_private_stream_error_body;
use async_stream::stream;
use serde_json::Value;

pub(super) const PROVIDER_STREAM_ERROR_INSPECTION_MAX_BYTES: usize =
    SSE_TERMINAL_DETECTOR_MAX_LINE_BYTES;

/// Retains the incomplete tail needed to recognize provider error events split across transport
/// chunks without retaining an unbounded copy of the stream.
#[derive(Default)]
pub(super) struct ProviderStreamErrorInspection {
    buffered: Vec<u8>,
}

impl ProviderStreamErrorInspection {
    pub(super) fn observe(
        &mut self,
        report_context: Option<&Value>,
        chunk: &[u8],
    ) -> Option<Value> {
        if chunk.is_empty() {
            return None;
        }

        // A transport implementation may deliver a very large chunk. Keep
        // every parser invocation bounded: inspect the prefix (including the
        // previous rolling tail for events split across chunks) and suffix,
        // while retaining only the bounded suffix for the next observation.
        // The middle of an oversized chunk is deliberately skipped because
        // this observer is best-effort and must never duplicate the client
        // stream or turn a single upstream read into an unbounded parse.
        if chunk.len() > PROVIDER_STREAM_ERROR_INSPECTION_MAX_BYTES {
            let prefix_len = PROVIDER_STREAM_ERROR_INSPECTION_MAX_BYTES
                .saturating_sub(self.buffered.len())
                .min(chunk.len());
            let mut boundary = Vec::with_capacity(
                self.buffered
                    .len()
                    .saturating_add(prefix_len)
                    .min(PROVIDER_STREAM_ERROR_INSPECTION_MAX_BYTES),
            );
            boundary.extend_from_slice(&self.buffered);
            boundary.extend_from_slice(&chunk[..prefix_len]);
            if let Some(error_body) =
                extract_provider_private_stream_error_body(report_context, &boundary)
            {
                return Some(error_body);
            }

            let prefix = &chunk[..PROVIDER_STREAM_ERROR_INSPECTION_MAX_BYTES];
            if let Some(error_body) =
                extract_provider_private_stream_error_body(report_context, prefix)
            {
                return Some(error_body);
            }

            let suffix_start = chunk.len() - PROVIDER_STREAM_ERROR_INSPECTION_MAX_BYTES;
            if let Some(error_body) =
                extract_provider_private_stream_error_body(report_context, &chunk[suffix_start..])
            {
                return Some(error_body);
            }
        } else if let Some(error_body) =
            extract_provider_private_stream_error_body(report_context, chunk)
        {
            return Some(error_body);
        }

        self.append_rolling(chunk);
        let error_body = extract_provider_private_stream_error_body(report_context, &self.buffered);
        if error_body.is_none() {
            self.trim_completed_sse_events();
        }
        error_body
    }

    fn append_rolling(&mut self, chunk: &[u8]) {
        if chunk.len() >= PROVIDER_STREAM_ERROR_INSPECTION_MAX_BYTES {
            self.buffered.clear();
            self.buffered.extend_from_slice(
                &chunk[chunk.len() - PROVIDER_STREAM_ERROR_INSPECTION_MAX_BYTES..],
            );
            return;
        }

        let overflow = self
            .buffered
            .len()
            .saturating_add(chunk.len())
            .saturating_sub(PROVIDER_STREAM_ERROR_INSPECTION_MAX_BYTES);
        if overflow > 0 {
            self.buffered.drain(..overflow);
        }
        self.buffered.extend_from_slice(chunk);
    }

    fn trim_completed_sse_events(&mut self) {
        let Ok(text) = std::str::from_utf8(&self.buffered) else {
            return;
        };
        if !text.lines().any(|line| {
            let line = line.trim_start();
            line.starts_with("event:") || line.starts_with("data:") || line.starts_with(':')
        }) {
            return;
        }

        let lf_end = self
            .buffered
            .windows(2)
            .rposition(|window| window == b"\n\n")
            .map(|index| index + 2);
        let crlf_end = self
            .buffered
            .windows(4)
            .rposition(|window| window == b"\r\n\r\n")
            .map(|index| index + 4);
        if let Some(event_end) = lf_end.into_iter().chain(crlf_end).max() {
            self.buffered.drain(..event_end);
        }
    }
}
