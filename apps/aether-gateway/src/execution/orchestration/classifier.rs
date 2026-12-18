use regex::Regex;
use serde_json::Value;

use super::{LocalFailoverPolicy, LocalFailoverRegexRule};

#[derive(Debug, Clone, PartialEq, Eq, Default)]
struct ParsedLocalErrorResponse {
    message: Option<String>,
    reason: Option<String>,
    raw: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct LocalFailoverInput<'a> {
    pub(crate) status_code: u16,
    pub(crate) response_text: Option<&'a str>,
}

impl<'a> LocalFailoverInput<'a> {
    pub(crate) fn new(status_code: u16, response_text: Option<&'a str>) -> Self {
        Self {
            status_code,
            response_text: response_text
                .map(str::trim)
                .filter(|value| !value.is_empty()),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum LocalFailoverClassification {
    UseDefault,
    StopStatusCode,
    StopErrorPattern,
    StopExecutionError,
    StopCyberPolicy,
    RetrySuccessPattern,
    RetryStatusCode,
    RetryUpstreamFailure,
}

impl LocalFailoverClassification {
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::UseDefault => "use_default",
            Self::StopStatusCode => "stop_status_code",
            Self::StopErrorPattern => "stop_error_pattern",
            Self::StopExecutionError => "stop_execution_error",
            Self::StopCyberPolicy => "stop_cyber_policy",
            Self::RetrySuccessPattern => "retry_success_pattern",
            Self::RetryStatusCode => "retry_status_code",
            Self::RetryUpstreamFailure => "retry_upstream_failure",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum LocalTransportFailoverClassification {
    StopTransportError,
    RetryTransportError,
}

impl LocalTransportFailoverClassification {
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::StopTransportError => "stop_transport_error",
            Self::RetryTransportError => "retry_transport_error",
        }
    }
}

pub(crate) const fn classify_local_transport_error(
    policy: &LocalFailoverPolicy,
) -> LocalTransportFailoverClassification {
    if policy.stop_on_transport_errors {
        LocalTransportFailoverClassification::StopTransportError
    } else {
        LocalTransportFailoverClassification::RetryTransportError
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum FailureRetryAction {
    Stop,
    SameCredential,
    NextCandidate,
    NextCredential,
    NextEndpoint,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum FailureScope {
    None,
    Credential,
    CredentialModel,
    Endpoint,
    Provider,
}

impl FailureScope {
    pub(crate) const fn affects_credential(self) -> bool {
        matches!(self, Self::Credential | Self::CredentialModel)
    }

    pub(crate) const fn allows_key_wide_effects(self) -> bool {
        matches!(self, Self::None | Self::Credential)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum FailureTokenAction {
    None,
    ForceRefresh,
    #[allow(dead_code)]
    Quarantine,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct FailureDisposition {
    pub(crate) retry_action: FailureRetryAction,
    pub(crate) failure_scope: FailureScope,
    pub(crate) token_action: FailureTokenAction,
    pub(crate) preserve_upstream_error: bool,
}

impl FailureDisposition {
    const fn new(
        retry_action: FailureRetryAction,
        failure_scope: FailureScope,
        token_action: FailureTokenAction,
        preserve_upstream_error: bool,
    ) -> Self {
        Self {
            retry_action,
            failure_scope,
            token_action,
            preserve_upstream_error,
        }
    }
}

pub(crate) const fn failure_disposition_from_local_classification(
    classification: LocalFailoverClassification,
    status_code: u16,
) -> FailureDisposition {
    match classification {
        LocalFailoverClassification::StopStatusCode
        | LocalFailoverClassification::StopErrorPattern
        | LocalFailoverClassification::StopExecutionError
        | LocalFailoverClassification::StopCyberPolicy => FailureDisposition::new(
            FailureRetryAction::Stop,
            FailureScope::None,
            FailureTokenAction::None,
            true,
        ),
        LocalFailoverClassification::UseDefault => FailureDisposition::new(
            FailureRetryAction::Stop,
            FailureScope::None,
            FailureTokenAction::None,
            status_code >= 400,
        ),
        LocalFailoverClassification::RetrySuccessPattern => FailureDisposition::new(
            FailureRetryAction::NextCandidate,
            FailureScope::None,
            FailureTokenAction::None,
            false,
        ),
        LocalFailoverClassification::RetryStatusCode
        | LocalFailoverClassification::RetryUpstreamFailure => FailureDisposition::new(
            FailureRetryAction::NextCandidate,
            FailureScope::None,
            FailureTokenAction::None,
            false,
        ),
    }
}

pub(crate) const fn classify_anthropic_failure_disposition(
    classification: LocalFailoverClassification,
    status_code: u16,
) -> FailureDisposition {
    if matches!(
        classification,
        LocalFailoverClassification::StopStatusCode
            | LocalFailoverClassification::StopErrorPattern
            | LocalFailoverClassification::StopExecutionError
            | LocalFailoverClassification::StopCyberPolicy
    ) {
        let generic = failure_disposition_from_local_classification(classification, status_code);
        return match status_code {
            401 => FailureDisposition::new(
                generic.retry_action,
                FailureScope::Credential,
                FailureTokenAction::ForceRefresh,
                generic.preserve_upstream_error,
            ),
            403 => FailureDisposition::new(
                generic.retry_action,
                FailureScope::Credential,
                FailureTokenAction::None,
                generic.preserve_upstream_error,
            ),
            404 => FailureDisposition::new(
                generic.retry_action,
                FailureScope::Endpoint,
                FailureTokenAction::None,
                generic.preserve_upstream_error,
            ),
            429 => FailureDisposition::new(
                generic.retry_action,
                FailureScope::CredentialModel,
                FailureTokenAction::None,
                generic.preserve_upstream_error,
            ),
            529 => FailureDisposition::new(
                generic.retry_action,
                FailureScope::Provider,
                FailureTokenAction::None,
                generic.preserve_upstream_error,
            ),
            500..=599 => FailureDisposition::new(
                generic.retry_action,
                FailureScope::Endpoint,
                FailureTokenAction::None,
                generic.preserve_upstream_error,
            ),
            _ => generic,
        };
    }

    match status_code {
        400 => FailureDisposition::new(
            FailureRetryAction::Stop,
            FailureScope::None,
            FailureTokenAction::None,
            true,
        ),
        401 => FailureDisposition::new(
            FailureRetryAction::NextCredential,
            FailureScope::Credential,
            FailureTokenAction::ForceRefresh,
            true,
        ),
        403 => FailureDisposition::new(
            FailureRetryAction::NextCredential,
            FailureScope::Credential,
            FailureTokenAction::None,
            true,
        ),
        404 => FailureDisposition::new(
            FailureRetryAction::NextEndpoint,
            FailureScope::Endpoint,
            FailureTokenAction::None,
            true,
        ),
        413 => FailureDisposition::new(
            FailureRetryAction::Stop,
            FailureScope::None,
            FailureTokenAction::None,
            true,
        ),
        429 => FailureDisposition::new(
            FailureRetryAction::NextCredential,
            FailureScope::CredentialModel,
            FailureTokenAction::None,
            true,
        ),
        529 => FailureDisposition::new(
            FailureRetryAction::NextEndpoint,
            FailureScope::Provider,
            FailureTokenAction::None,
            true,
        ),
        500..=599 => FailureDisposition::new(
            FailureRetryAction::NextEndpoint,
            FailureScope::Endpoint,
            FailureTokenAction::None,
            true,
        ),
        _ => failure_disposition_from_local_classification(classification, status_code),
    }
}

pub(crate) fn classify_failure_disposition(
    provider_api_format: &str,
    classification: LocalFailoverClassification,
    status_code: u16,
) -> FailureDisposition {
    if provider_api_format
        .trim()
        .eq_ignore_ascii_case("claude:messages")
    {
        classify_anthropic_failure_disposition(classification, status_code)
    } else {
        failure_disposition_from_local_classification(classification, status_code)
    }
}

pub(crate) fn classify_local_failover(
    policy: &LocalFailoverPolicy,
    input: LocalFailoverInput<'_>,
) -> LocalFailoverClassification {
    if input.status_code >= 400
        && policy.routing_rules.error_stop_patterns.iter().any(|rule| {
            failover_pattern_matches(
                &rule.pattern,
                &rule.status_codes,
                input.response_text,
                input.status_code,
            )
        })
    {
        return LocalFailoverClassification::StopErrorPattern;
    }
    if input.status_code == 200
        && policy
            .routing_rules
            .success_failover_patterns
            .iter()
            .any(|rule| {
                failover_pattern_matches(
                    &rule.pattern,
                    &rule.status_codes,
                    input.response_text,
                    input.status_code,
                )
            })
    {
        return LocalFailoverClassification::RetrySuccessPattern;
    }
    if policy.stop_status_codes.contains(&input.status_code) {
        return LocalFailoverClassification::StopStatusCode;
    }

    if policy.stop_cyber_policy_errors
        && input.status_code >= 400
        && local_error_response_has_cyber_policy_code(input.response_text)
    {
        return LocalFailoverClassification::StopCyberPolicy;
    }

    if input.status_code >= 400
        && policy.error_stop_patterns.iter().any(|rule| {
            local_failover_regex_rule_matches(rule, input.response_text, input.status_code)
        })
    {
        return LocalFailoverClassification::StopErrorPattern;
    }

    if input.status_code == 200
        && input.response_text.is_some_and(|text| {
            policy
                .success_failover_patterns
                .iter()
                .any(|rule| local_failover_regex_rule_matches(rule, Some(text), input.status_code))
        })
    {
        return LocalFailoverClassification::RetrySuccessPattern;
    }

    if policy.continue_status_codes.contains(&input.status_code) {
        return LocalFailoverClassification::RetryStatusCode;
    }

    if should_failover_local_upstream_status(
        input.status_code,
        policy.retry_client_errors_by_default,
    ) {
        return LocalFailoverClassification::RetryUpstreamFailure;
    }

    LocalFailoverClassification::UseDefault
}

pub(crate) fn local_failover_error_message(response_text: Option<&str>) -> Option<String> {
    let parsed = parse_local_error_response(response_text);
    parsed
        .message
        .or(parsed.reason)
        .or(parsed.raw)
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
}

fn should_failover_local_upstream_status(
    status_code: u16,
    retry_client_errors_by_default: bool,
) -> bool {
    status_code >= 500 || status_code >= 400 && retry_client_errors_by_default
}

fn local_error_response_has_cyber_policy_code(response_text: Option<&str>) -> bool {
    let Some(response_text) = response_text else {
        return false;
    };
    let Ok(value) = serde_json::from_str::<Value>(response_text) else {
        return false;
    };
    json_value_has_cyber_policy_code(&value, 0)
}

fn json_value_has_cyber_policy_code(value: &Value, depth: usize) -> bool {
    if depth > 16 {
        return false;
    }
    match value {
        Value::Object(object) => object.iter().any(|(key, value)| {
            (key.eq_ignore_ascii_case("code") && value.as_str().is_some_and(is_cyber_policy_code))
                || json_value_has_cyber_policy_code(value, depth + 1)
        }),
        Value::Array(values) => values
            .iter()
            .any(|value| json_value_has_cyber_policy_code(value, depth + 1)),
        Value::String(text) => {
            let text = text.trim_start();
            if !text.starts_with('{') && !text.starts_with('[') {
                return false;
            }
            serde_json::from_str::<Value>(text)
                .ok()
                .is_some_and(|value| json_value_has_cyber_policy_code(&value, depth + 1))
        }
        _ => false,
    }
}

fn is_cyber_policy_code(code: &str) -> bool {
    let code = code.trim();
    code.eq_ignore_ascii_case("cyber_policy") || code.eq_ignore_ascii_case("cyber_policy_violation")
}

fn parse_local_error_response(response_text: Option<&str>) -> ParsedLocalErrorResponse {
    let raw = response_text
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(ToOwned::to_owned);
    let Some(raw_text) = raw.clone() else {
        return ParsedLocalErrorResponse::default();
    };

    let mut parsed = ParsedLocalErrorResponse {
        raw: Some(raw_text.clone()),
        ..ParsedLocalErrorResponse::default()
    };
    let Ok(value) = serde_json::from_str::<Value>(&raw_text) else {
        parsed.message = Some(raw_text);
        return parsed;
    };

    let body_object = value.as_object();
    let error_object = body_object
        .and_then(|object| object.get("error"))
        .and_then(Value::as_object);

    parsed.message = first_non_empty_json_text(error_object, &["message", "detail", "reason"])
        .or_else(|| first_non_empty_json_text(body_object, &["errorMessage"]))
        .or_else(|| {
            body_object
                .and_then(|object| object.get("error"))
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .map(ToOwned::to_owned)
        })
        .or_else(|| first_non_empty_json_text(body_object, &["message", "detail", "reason"]));
    parsed.reason = first_non_empty_json_text(error_object, &["reason", "code", "status"])
        .or_else(|| first_non_empty_json_text(body_object, &["reason", "code", "status"]));

    let Some(message) = parsed.message.clone() else {
        return parsed;
    };
    if !message.starts_with('{') {
        return parsed;
    }

    let Ok(nested) = serde_json::from_str::<Value>(&message) else {
        return parsed;
    };
    let nested_object = nested.as_object();
    let nested_error_object = nested_object
        .and_then(|object| object.get("error"))
        .and_then(Value::as_object);
    parsed.message =
        first_non_empty_json_text(nested_error_object, &["message", "detail", "reason"])
            .or_else(|| first_non_empty_json_text(nested_object, &["message", "detail", "reason"]))
            .or(parsed.message);
    parsed.reason = parsed
        .reason
        .or_else(|| first_non_empty_json_text(nested_error_object, &["reason", "code", "status"]))
        .or_else(|| first_non_empty_json_text(nested_object, &["reason", "code", "status"]));

    parsed
}

fn first_non_empty_json_text(
    object: Option<&serde_json::Map<String, Value>>,
    keys: &[&str],
) -> Option<String> {
    let object = object?;
    for key in keys {
        let Some(value) = object.get(*key) else {
            continue;
        };
        match value {
            Value::String(text) if !text.trim().is_empty() => return Some(text.trim().to_string()),
            Value::Number(number) => return Some(number.to_string()),
            _ => {}
        }
    }
    None
}

fn local_failover_regex_rule_matches(
    rule: &LocalFailoverRegexRule,
    response_text: Option<&str>,
    status_code: u16,
) -> bool {
    failover_pattern_matches(
        &rule.pattern,
        &rule.status_codes,
        response_text,
        status_code,
    )
}

fn failover_pattern_matches(
    pattern: &str,
    status_codes: &std::collections::BTreeSet<u16>,
    response_text: Option<&str>,
    status_code: u16,
) -> bool {
    if !status_codes.is_empty() && !status_codes.contains(&status_code) {
        return false;
    }

    let pattern = pattern.trim();
    if pattern.is_empty() {
        return !status_codes.is_empty();
    }

    let Some(response_text) = response_text else {
        return false;
    };

    Regex::new(pattern)
        .ok()
        .is_some_and(|regex| regex.is_match(response_text))
}

#[cfg(test)]
mod tests;
