//! Resolve stream completion, error and format-conversion signals.

use super::context::{context_bool, context_string};
use super::UsageTerminalState;
use crate::{stream_capture_terminal_state, StreamCapturedTerminalState};
use aether_data_contracts::repository::usage::UsageBodyCaptureState;
use serde_json::{Map, Value};

pub(super) fn infer_sync_terminal_state(
    report_kind: &str,
    status_code: u16,
    provider_response: Option<&Value>,
) -> UsageTerminalState {
    if status_code == 499 || report_kind.contains("cancel") {
        UsageTerminalState::Cancelled
    } else if !(200..300).contains(&status_code)
        || provider_response
            .and_then(|value| value.get("error"))
            .is_some_and(|value| !value.is_null())
    {
        UsageTerminalState::Failed
    } else {
        UsageTerminalState::Completed
    }
}

pub(super) fn infer_stream_terminal_state(
    report_kind: &str,
    status_code: u16,
    cancelled: bool,
    missing_observed_finish: bool,
    terminal_error: bool,
) -> UsageTerminalState {
    if cancelled || status_code == 499 || report_kind.contains("cancel") {
        UsageTerminalState::Cancelled
    } else if !(200..300).contains(&status_code) || missing_observed_finish || terminal_error {
        UsageTerminalState::Failed
    } else {
        UsageTerminalState::Completed
    }
}

pub(super) fn captured_stream_terminal_state(
    report_kind: &str,
    client_contract: &str,
    provider_contract: &str,
    provider_response: Option<&Value>,
    provider_response_body_state: Option<UsageBodyCaptureState>,
    client_response: Option<&Value>,
    client_response_body_state: Option<UsageBodyCaptureState>,
) -> Option<StreamCapturedTerminalState> {
    let report_kind_requires_terminal_event =
        stream_report_kind_requires_observed_terminal_event(report_kind);
    let provider_contract_requires_terminal_event =
        is_openai_responses_family_format_alias(provider_contract);
    let client_contract_requires_terminal_event =
        is_openai_responses_family_format_alias(client_contract);
    let fallback_requires_terminal_event = report_kind_requires_terminal_event
        && !provider_contract_requires_terminal_event
        && !client_contract_requires_terminal_event;

    combine_stream_capture_terminal_states(
        (provider_contract_requires_terminal_event || fallback_requires_terminal_event)
            .then(|| {
                captured_stream_terminal_state_from_body(
                    provider_response,
                    provider_response_body_state,
                )
            })
            .flatten(),
        (client_contract_requires_terminal_event || fallback_requires_terminal_event)
            .then(|| {
                captured_stream_terminal_state_from_body(
                    client_response,
                    client_response_body_state,
                )
            })
            .flatten(),
    )
}

fn captured_stream_terminal_state_from_body(
    response: Option<&Value>,
    body_state: Option<UsageBodyCaptureState>,
) -> Option<StreamCapturedTerminalState> {
    let state = response.and_then(stream_capture_terminal_state);
    match state {
        Some(StreamCapturedTerminalState::Missing)
            if !stream_body_capture_can_prove_missing_terminal(body_state) =>
        {
            None
        }
        other => other,
    }
}

fn stream_body_capture_can_prove_missing_terminal(
    body_state: Option<UsageBodyCaptureState>,
) -> bool {
    matches!(
        body_state,
        None | Some(UsageBodyCaptureState::Inline) | Some(UsageBodyCaptureState::None)
    )
}

fn combine_stream_capture_terminal_states(
    current: Option<StreamCapturedTerminalState>,
    next: Option<StreamCapturedTerminalState>,
) -> Option<StreamCapturedTerminalState> {
    match (current, next) {
        (Some(StreamCapturedTerminalState::Failed), _)
        | (_, Some(StreamCapturedTerminalState::Failed)) => {
            Some(StreamCapturedTerminalState::Failed)
        }
        (Some(StreamCapturedTerminalState::Missing), _)
        | (_, Some(StreamCapturedTerminalState::Missing)) => {
            Some(StreamCapturedTerminalState::Missing)
        }
        (Some(StreamCapturedTerminalState::Completed), _)
        | (_, Some(StreamCapturedTerminalState::Completed)) => {
            Some(StreamCapturedTerminalState::Completed)
        }
        (None, None) => None,
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn stream_empty_required_captures_missing_terminal(
    report_kind: &str,
    client_contract: &str,
    provider_contract: &str,
    provider_response: Option<&Value>,
    provider_response_body_state: Option<UsageBodyCaptureState>,
    client_response: Option<&Value>,
    client_response_body_state: Option<UsageBodyCaptureState>,
) -> bool {
    let report_kind_requires_terminal_event =
        stream_report_kind_requires_observed_terminal_event(report_kind);
    let provider_contract_requires_terminal_event =
        is_openai_responses_family_format_alias(provider_contract);
    let client_contract_requires_terminal_event =
        is_openai_responses_family_format_alias(client_contract);
    let fallback_requires_terminal_event = report_kind_requires_terminal_event
        && !provider_contract_requires_terminal_event
        && !client_contract_requires_terminal_event;
    let provider_requires_terminal =
        provider_contract_requires_terminal_event || fallback_requires_terminal_event;
    let client_requires_terminal =
        client_contract_requires_terminal_event || fallback_requires_terminal_event;

    let mut has_required_capture = false;
    let mut all_required_captures_empty = true;

    if provider_requires_terminal {
        has_required_capture = true;
        all_required_captures_empty &= provider_response.is_none()
            && provider_response_body_state == Some(UsageBodyCaptureState::None);
    }

    if client_requires_terminal {
        has_required_capture = true;
        all_required_captures_empty &= client_response.is_none()
            && client_response_body_state == Some(UsageBodyCaptureState::None);
    }

    has_required_capture && all_required_captures_empty
}

fn stream_report_kind_requires_observed_terminal_event(report_kind: &str) -> bool {
    let report_kind = report_kind.trim().to_ascii_lowercase();
    report_kind.starts_with("openai_responses_")
        || report_kind.starts_with("openai_compact_")
        || report_kind.starts_with("openai_cli_")
}

pub(super) fn stream_usage_requires_observed_terminal_event(
    report_kind: &str,
    client_contract: &str,
    provider_contract: &str,
) -> bool {
    stream_report_kind_requires_observed_terminal_event(report_kind)
        || is_openai_responses_family_format_alias(client_contract)
        || is_openai_responses_family_format_alias(provider_contract)
}

fn is_openai_responses_family_format_alias(value: &str) -> bool {
    let normalized = value.trim().to_ascii_lowercase().replace('_', ":");
    aether_ai_formats::is_openai_responses_family_format(normalized.as_str())
}

pub(super) fn resolve_has_format_conversion(
    context: Option<&Map<String, Value>>,
    client_contract: &str,
    provider_contract: &str,
) -> bool {
    match context_string(context, "conversion_mode").as_deref() {
        Some("none") => false,
        Some("request_only" | "response_only" | "bidirectional") => true,
        _ if context_bool(context, "needs_conversion").unwrap_or(false) => true,
        _ if client_contract != provider_contract => true,
        _ => false,
    }
}
