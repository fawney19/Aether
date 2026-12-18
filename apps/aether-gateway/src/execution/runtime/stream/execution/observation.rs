use super::super::usage_fallback::StreamUsageFallback;
use crate::execution::serving::api::StreamingStandardTerminalObserver;
use crate::execution::serving::is_openai_responses_family_format;
use aether_contracts::{ExecutionStreamTerminalSummary, StandardizedUsage};
use async_stream::stream;
use serde_json::Value;

pub(super) struct StreamUsageObservationBuffer {
    fallback: StreamUsageFallback,
    recovered_usage: bool,
}

impl StreamUsageObservationBuffer {
    pub(super) fn new(record_limit: usize) -> Self {
        Self {
            fallback: StreamUsageFallback::new(record_limit),
            recovered_usage: false,
        }
    }
}

pub(super) fn observe_stream_usage_bytes(
    observer: &mut StreamingStandardTerminalObserver,
    report_context: &Value,
    buffer: &mut StreamUsageObservationBuffer,
    chunk: &[u8],
) {
    buffer.fallback.observe(report_context, chunk);
    observer.push_bytes(report_context, chunk);
}

pub(super) fn finalize_stream_usage_observer(
    observer: &mut Option<StreamingStandardTerminalObserver>,
    report_context: Option<&Value>,
    buffer: &mut StreamUsageObservationBuffer,
    confirmed_end: bool,
) -> Option<ExecutionStreamTerminalSummary> {
    let (Some(observer), Some(report_context)) = (observer.as_mut(), report_context) else {
        return None;
    };

    let mut summary = match observer.finish_with_confirmed_end(report_context, confirmed_end) {
        Ok(summary) => summary,
        Err(_err) => {
            observer.disable_with_error("stream usage parsing failed");
            observer.latest_summary().cloned()
        }
    };
    let mut fallback_usage = buffer.fallback.finish(report_context);
    let fallback_tier = buffer.fallback.take_service_tier();
    if let Some(summary) = summary.as_mut() {
        if (summary.parser_error.is_some() || summary.observation_error.is_some())
            && fallback_usage.is_some()
        {
            // A partial observation can retain an earlier usage snapshot. Later
            // complete fallback events remain authoritative even when their
            // signal score is unchanged or an explicit zero reduces it.
            summary.standardized_usage = fallback_usage.take();
            buffer.recovered_usage = true;
        }
        if summary.provider_actual_service_tier.is_none() {
            summary.provider_actual_service_tier = fallback_tier.clone();
        }
    }
    let fallback = fallback_usage.map(|usage| ExecutionStreamTerminalSummary {
        standardized_usage: Some(usage),
        provider_actual_service_tier: summary.is_none().then_some(fallback_tier).flatten(),
        ..ExecutionStreamTerminalSummary::default()
    });
    merge_stream_terminal_summary(summary, fallback)
}

pub(super) fn merge_observed_stream_terminal_summary(
    current: Option<ExecutionStreamTerminalSummary>,
    observed: Option<ExecutionStreamTerminalSummary>,
    usage_buffer: &StreamUsageObservationBuffer,
) -> Option<ExecutionStreamTerminalSummary> {
    let recovered_usage = usage_buffer
        .recovered_usage
        .then(|| {
            observed
                .as_ref()
                .and_then(|summary| summary.standardized_usage.clone())
        })
        .flatten();
    let mut summary = merge_stream_terminal_summary(current, observed);
    if let (Some(summary), Some(usage)) = (summary.as_mut(), recovered_usage) {
        summary.standardized_usage = Some(usage);
    }
    summary
}

pub(super) fn merge_stream_terminal_summary(
    mut current: Option<ExecutionStreamTerminalSummary>,
    observed: Option<ExecutionStreamTerminalSummary>,
) -> Option<ExecutionStreamTerminalSummary> {
    let Some(observed) = observed else {
        return current;
    };

    let Some(current_summary) = current.as_mut() else {
        return Some(observed);
    };

    if should_replace_stream_usage(
        current_summary.standardized_usage.as_ref(),
        observed.standardized_usage.as_ref(),
    ) {
        current_summary.standardized_usage = observed.standardized_usage;
    }
    if current_summary.finish_reason.is_none() {
        current_summary.finish_reason = observed.finish_reason;
    }
    if current_summary.response_id.is_none() {
        current_summary.response_id = observed.response_id;
    }
    if current_summary.model.is_none() {
        current_summary.model = observed.model;
    }
    if observed.provider_actual_service_tier.is_some() {
        current_summary.provider_actual_service_tier = observed.provider_actual_service_tier;
    }
    current_summary.observed_finish |= observed.observed_finish;
    current_summary.unknown_event_count = current_summary
        .unknown_event_count
        .saturating_add(observed.unknown_event_count);
    if current_summary.parser_error.is_none() {
        current_summary.parser_error = observed.parser_error;
    }

    if current_summary.observation_error.is_none() {
        current_summary.observation_error = observed.observation_error;
    }

    current
}

fn should_replace_stream_usage(
    current: Option<&aether_contracts::StandardizedUsage>,
    observed: Option<&aether_contracts::StandardizedUsage>,
) -> bool {
    let Some(observed) = observed else {
        return false;
    };
    let Some(current) = current else {
        return true;
    };

    observed.is_more_complete_than(current)
}

pub(super) fn stream_terminal_summary_missing_observed_finish(
    summary: Option<&ExecutionStreamTerminalSummary>,
) -> bool {
    summary.is_some_and(|summary| {
        !summary.observed_finish
            && !summary
                .standardized_usage
                .as_ref()
                .is_some_and(StandardizedUsage::has_token_signal)
    })
}

fn stream_report_context_format_field<'a>(
    report_context: Option<&'a Value>,
    field: &str,
) -> Option<&'a str> {
    report_context
        .and_then(Value::as_object)
        .and_then(|object| object.get(field))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
}

pub(super) fn stream_requires_observed_terminal_event(
    provider_api_format: &str,
    report_context: Option<&Value>,
) -> bool {
    is_openai_responses_family_format(provider_api_format)
        || [
            "provider_stream_event_api_format",
            "provider_stream_api_format",
            "provider_api_format",
        ]
        .into_iter()
        .filter_map(|field| stream_report_context_format_field(report_context, field))
        .any(is_openai_responses_family_format)
}

pub(super) fn stream_terminal_summary_missing_observed_finish_with_requirement(
    summary: Option<&ExecutionStreamTerminalSummary>,
    requires_observed_terminal_event: bool,
) -> bool {
    if !requires_observed_terminal_event {
        return stream_terminal_summary_missing_observed_finish(summary);
    }

    summary.is_some_and(|summary| !summary.observed_finish)
}

pub(super) fn ensure_stream_terminal_summary_for_missing_observed_finish(
    summary: &mut Option<ExecutionStreamTerminalSummary>,
    requires_observed_terminal_event: bool,
) {
    if !requires_observed_terminal_event {
        return;
    }

    let summary = summary.get_or_insert_with(ExecutionStreamTerminalSummary::default);
    if !summary.observed_finish && summary.parser_error.is_none() {
        summary.parser_error =
            Some("execution runtime stream ended before provider terminal event".to_string());
    }
}

pub(super) fn stream_terminal_summary_represents_failure_with_requirement(
    summary: Option<&ExecutionStreamTerminalSummary>,
    requires_observed_terminal_event: bool,
) -> bool {
    summary.is_some_and(|summary| {
        summary.parser_error.is_some()
            || stream_terminal_summary_missing_observed_finish_with_requirement(
                Some(summary),
                requires_observed_terminal_event,
            )
    })
}
