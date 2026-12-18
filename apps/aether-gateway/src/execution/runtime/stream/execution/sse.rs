use super::super::commit_policy::find_sse_record_boundary;
use aether_contracts::ExecutionPlan;
use async_stream::stream;
use axum::body::Bytes;
use serde_json::Value;
use std::io::Error as IoError;
use std::time::Duration;
use tokio::sync::mpsc;
use tokio::time::MissedTickBehavior;

pub(super) const SSE_KEEPALIVE_INTERVAL: Duration = Duration::from_secs(15);
const SSE_KEEPALIVE_BYTES: &[u8] = b": aether-keepalive\n\n";
const SSE_CONTROL_FILTER_MAX_BUFFER_BYTES: usize = 1024 * 1024;
pub(super) const SSE_TERMINAL_DETECTOR_MAX_LINE_BYTES: usize = 1024 * 1024;
pub(super) const SSE_TERMINAL_DETECTOR_MAX_RECORD_BYTES: usize =
    SSE_TERMINAL_DETECTOR_MAX_LINE_BYTES;

pub(super) fn client_format_allows_proxy_generated_sse_control_blocks(
    plan: &ExecutionPlan,
) -> bool {
    // OpenAI-compatible clients commonly parse every client-visible SSE event as
    // an OpenAI JSON payload or [DONE]. Keep the downstream wire format strict:
    // do not inject proxy-generated comments, pings, or keepalives for openai:*.
    !plan
        .client_api_format
        .trim()
        .to_ascii_lowercase()
        .starts_with("openai:")
}

pub(super) fn build_sse_body_stream(
    prefetched_chunks_for_body: Vec<Bytes>,
    mut rx: mpsc::Receiver<Result<Bytes, IoError>>,
    filter_control_blocks: bool,
    emit_keepalive: bool,
    anthropic_message_stop_terminates_body: bool,
    keepalive_interval: Duration,
) -> impl futures_util::Stream<Item = Result<Bytes, IoError>> + Send + 'static {
    stream! {
        let mut upstream_control_filter = filter_control_blocks.then(SseControlBlockFilter::default);
        let mut anthropic_completion_tracker =
            anthropic_message_stop_terminates_body.then(ClientVisibleStreamCompletionTracker::default);
        let mut sent_prefetched_chunk = false;
        for chunk in prefetched_chunks_for_body {
            if let Some(mut chunk) = filter_upstream_sse_control_chunk(&mut upstream_control_filter, chunk) {
                let completed = truncate_at_anthropic_message_stop(
                    anthropic_completion_tracker.as_mut(),
                    &mut chunk,
                );
                sent_prefetched_chunk = true;
                yield Ok(chunk);
                if completed {
                    return;
                }
            }
        }

        if emit_keepalive {
            if !sent_prefetched_chunk {
                yield Ok(Bytes::from_static(SSE_KEEPALIVE_BYTES));
            }
            let mut keepalive = tokio::time::interval(keepalive_interval);
            keepalive.set_missed_tick_behavior(MissedTickBehavior::Delay);
            keepalive.tick().await;
            loop {
                tokio::select! {
                    biased;
                    item = rx.recv() => {
                        let Some(item) = item else {
                            break;
                        };
                        match item {
                            Ok(chunk) => {
                                if let Some(mut chunk) = filter_upstream_sse_control_chunk(&mut upstream_control_filter, chunk) {
                                    let completed = truncate_at_anthropic_message_stop(
                                        anthropic_completion_tracker.as_mut(),
                                        &mut chunk,
                                    );
                                    yield Ok(chunk);
                                    if completed {
                                        break;
                                    }
                                }
                            }
                            Err(err) => yield Err(err),
                        }
                    }
                    _ = keepalive.tick() => {
                        yield Ok(Bytes::from_static(SSE_KEEPALIVE_BYTES));
                    }
                }
            }
            if !anthropic_completion_tracker
                .as_ref()
                .is_some_and(|tracker| tracker.completed)
            {
                if let Some(chunk) =
                    flush_upstream_sse_control_filter(&mut upstream_control_filter)
                {
                    yield Ok(chunk);
                }
            }
        } else {
            while let Some(item) = rx.recv().await {
                match item {
                    Ok(chunk) => {
                        if let Some(mut chunk) = filter_upstream_sse_control_chunk(&mut upstream_control_filter, chunk) {
                            let completed = truncate_at_anthropic_message_stop(
                                anthropic_completion_tracker.as_mut(),
                                &mut chunk,
                            );
                            yield Ok(chunk);
                            if completed {
                                break;
                            }
                        }
                    }
                    Err(err) => yield Err(err),
                }
            }
            if !anthropic_completion_tracker
                .as_ref()
                .is_some_and(|tracker| tracker.completed)
            {
                if let Some(chunk) =
                    flush_upstream_sse_control_filter(&mut upstream_control_filter)
                {
                    yield Ok(chunk);
                }
            }
        }
    }
}

fn truncate_at_anthropic_message_stop(
    tracker: Option<&mut ClientVisibleStreamCompletionTracker>,
    chunk: &mut Bytes,
) -> bool {
    let Some(tracker) = tracker else {
        return false;
    };
    if let Some(terminal_end) = tracker.observe_anthropic_message_stop_terminal_end(chunk.as_ref())
    {
        chunk.truncate(terminal_end);
        return true;
    }
    false
}

#[derive(Default)]
pub(super) struct SseControlBlockFilter {
    buffered: Vec<u8>,
    emitted_len: usize,
    passthrough_current_block: bool,
}

impl SseControlBlockFilter {
    pub(super) fn push_chunk(&mut self, chunk: &[u8]) -> Vec<u8> {
        if chunk.is_empty() {
            return Vec::new();
        }

        self.buffered.extend_from_slice(chunk);
        let mut output = Vec::new();
        while let Some((block_end, separator_len)) = find_sse_block_boundary(&self.buffered) {
            let block_len = block_end + separator_len;
            let block = self.buffered.drain(..block_len).collect::<Vec<_>>();
            if self.passthrough_current_block {
                let emitted_len = self.emitted_len.min(block.len());
                output.extend_from_slice(&block[emitted_len..]);
            } else if sse_block_has_data_line(&block) {
                output.extend_from_slice(&block);
            }
            self.emitted_len = 0;
            self.passthrough_current_block = false;
        }

        if self.passthrough_current_block {
            if self.buffered.len() > self.emitted_len {
                output.extend_from_slice(&self.buffered[self.emitted_len..]);
                self.emitted_len = self.buffered.len();
            }
        } else if sse_buffer_has_data_line(&self.buffered) {
            self.passthrough_current_block = true;
            output.extend_from_slice(&self.buffered);
            self.emitted_len = self.buffered.len();
        }

        if self.buffered.len() > SSE_CONTROL_FILTER_MAX_BUFFER_BYTES {
            let buffered = std::mem::take(&mut self.buffered);
            if self.passthrough_current_block {
                let emitted_len = self.emitted_len.min(buffered.len());
                output.extend_from_slice(&buffered[emitted_len..]);
            } else {
                output.extend(buffered);
            }
            self.emitted_len = 0;
            self.passthrough_current_block = false;
        }

        output
    }

    pub(super) fn finish(&mut self) -> Vec<u8> {
        if self.buffered.is_empty() {
            return Vec::new();
        }

        let block = std::mem::take(&mut self.buffered);
        let emitted_len = self.emitted_len.min(block.len());
        let passthrough_current_block = self.passthrough_current_block;
        self.emitted_len = 0;
        self.passthrough_current_block = false;
        if passthrough_current_block {
            block[emitted_len..].to_vec()
        } else if sse_block_has_data_line(&block) {
            block
        } else {
            Vec::new()
        }
    }
}

pub(super) fn filter_upstream_sse_control_chunk(
    filter: &mut Option<SseControlBlockFilter>,
    chunk: Bytes,
) -> Option<Bytes> {
    let Some(filter) = filter.as_mut() else {
        return Some(chunk);
    };

    let filtered = filter.push_chunk(chunk.as_ref());
    (!filtered.is_empty()).then(|| Bytes::from(filtered))
}

pub(super) fn flush_upstream_sse_control_filter(
    filter: &mut Option<SseControlBlockFilter>,
) -> Option<Bytes> {
    let filtered = filter.as_mut()?.finish();
    (!filtered.is_empty()).then(|| Bytes::from(filtered))
}

fn find_sse_block_boundary(buffer: &[u8]) -> Option<(usize, usize)> {
    find_sse_record_boundary(buffer)
}

fn sse_block_has_data_line(block: &[u8]) -> bool {
    let Ok(text) = std::str::from_utf8(block) else {
        return true;
    };

    text.split(['\r', '\n'])
        .any(|line| line.trim_start().starts_with("data:"))
}

fn sse_buffer_has_data_line(buffer: &[u8]) -> bool {
    let Ok(text) = std::str::from_utf8(buffer) else {
        return true;
    };

    text.split(['\r', '\n'])
        .any(|line| line.trim_start().starts_with("data:"))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SseTerminalPolicy {
    AnyKnown,
    AnthropicMessageStop,
}

pub(crate) struct ClientVisibleStreamCompletionTracker {
    records: crate::execution::serving::api::SseRecordReader,
    pub(super) completed: bool,
    successfully_completed: bool,
}

impl Default for ClientVisibleStreamCompletionTracker {
    fn default() -> Self {
        Self {
            records: crate::execution::serving::api::SseRecordReader::new(
                SSE_TERMINAL_DETECTOR_MAX_RECORD_BYTES,
            ),
            completed: false,
            successfully_completed: false,
        }
    }
}

impl ClientVisibleStreamCompletionTracker {
    pub(crate) fn observe_chunk(&mut self, chunk: &[u8]) -> bool {
        self.observe_chunk_terminal_end(chunk);
        self.completed
    }

    pub(crate) fn successful_completion(&self) -> bool {
        self.successfully_completed
    }

    pub(crate) fn observed_terminal(&self) -> bool {
        self.completed
    }

    pub(super) fn observe_chunk_terminal_end(&mut self, chunk: &[u8]) -> Option<usize> {
        self.observe_chunk_terminal_end_with_policy(chunk, SseTerminalPolicy::AnyKnown)
    }

    pub(super) fn observe_anthropic_message_stop(&mut self, chunk: &[u8]) -> bool {
        self.observe_anthropic_message_stop_terminal_end(chunk);
        self.completed
    }

    pub(super) fn observe_anthropic_message_stop_terminal_end(
        &mut self,
        chunk: &[u8],
    ) -> Option<usize> {
        self.observe_chunk_terminal_end_with_policy(chunk, SseTerminalPolicy::AnthropicMessageStop)
    }

    fn observe_chunk_terminal_end_with_policy(
        &mut self,
        chunk: &[u8],
        policy: SseTerminalPolicy,
    ) -> Option<usize> {
        if self.completed {
            return None;
        }
        let mut remaining = chunk;
        while let Some(record) = self.records.next_record(&mut remaining) {
            let Ok(record) = record else { continue };
            let event = record.event.as_deref();
            let data = record.data.as_deref().unwrap_or_default().trim_ascii();
            let payload = serde_json::from_slice::<Value>(data).ok();
            let kind = payload
                .as_ref()
                .and_then(|p| p.get("type"))
                .and_then(Value::as_str);
            let done = data == b"[DONE]";
            self.completed = match policy {
                SseTerminalPolicy::AnthropicMessageStop => {
                    kind == Some("message_stop") && event.is_none_or(|e| e == "message_stop")
                }
                SseTerminalPolicy::AnyKnown => {
                    done || event.is_some_and(is_terminal_sse_event_type)
                        || kind.is_some_and(is_terminal_sse_event_type)
                }
            };
            if self.completed {
                let failed = [event, kind]
                    .into_iter()
                    .flatten()
                    .any(|e| matches!(e, "response.failed" | "response.incomplete" | "error"))
                    || payload
                        .as_ref()
                        .and_then(|p| p.pointer("/response/status"))
                        .and_then(Value::as_str)
                        .is_some_and(|s| s != "completed");
                self.successfully_completed = !failed
                    && (done
                        || matches!(kind.or(event), Some("message_stop" | "response.completed")));
                return Some(chunk.len() - remaining.len());
            }
        }
        None
    }
}

fn is_terminal_sse_event_type(event_type: &str) -> bool {
    matches!(
        event_type,
        "message_stop" | "response.completed" | "response.failed" | "response.incomplete" | "error"
    )
}

pub(super) fn stream_chunk_contains_sse_done(chunk: &[u8]) -> bool {
    let mut tracker = ClientVisibleStreamCompletionTracker::default();
    tracker.observe_chunk(chunk)
}
