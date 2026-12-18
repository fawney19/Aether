use super::classifier::{
    classify_failure_disposition, classify_local_failover, classify_local_transport_error,
    FailureRetryAction, LocalFailoverClassification, LocalFailoverInput,
    LocalTransportFailoverClassification,
};
use super::LocalFailoverPolicy;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum LocalFailoverDecision {
    UseDefault,
    RetryNextCandidate,
    StopLocalFailover,
}

impl LocalFailoverDecision {
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::UseDefault => "use_default",
            Self::RetryNextCandidate => "retry_next_candidate",
            Self::StopLocalFailover => "stop_local_failover",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct LocalFailoverAnalysis {
    pub(crate) classification: LocalFailoverClassification,
    pub(crate) decision: LocalFailoverDecision,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct LocalTransportFailoverAnalysis {
    pub(crate) classification: LocalTransportFailoverClassification,
    pub(crate) decision: LocalFailoverDecision,
}

impl LocalFailoverAnalysis {
    pub(crate) const fn use_default() -> Self {
        Self {
            classification: LocalFailoverClassification::UseDefault,
            decision: LocalFailoverDecision::UseDefault,
        }
    }
}

pub(crate) fn analyze_local_failover(
    policy: &LocalFailoverPolicy,
    input: LocalFailoverInput<'_>,
) -> LocalFailoverAnalysis {
    let classification = classify_local_failover(policy, input);
    LocalFailoverAnalysis {
        classification,
        decision: decision_from_classification(classification),
    }
}

pub(crate) fn analyze_local_transport_error(
    policy: &LocalFailoverPolicy,
) -> LocalTransportFailoverAnalysis {
    let classification = classify_local_transport_error(policy);
    let decision = match classification {
        LocalTransportFailoverClassification::StopTransportError => {
            LocalFailoverDecision::StopLocalFailover
        }
        LocalTransportFailoverClassification::RetryTransportError => {
            LocalFailoverDecision::RetryNextCandidate
        }
    };
    LocalTransportFailoverAnalysis {
        classification,
        decision,
    }
}

pub(crate) fn apply_provider_failure_disposition(
    provider_api_format: &str,
    status_code: u16,
    analysis: LocalFailoverAnalysis,
) -> LocalFailoverAnalysis {
    if status_code < 400
        && matches!(
            analysis.classification,
            LocalFailoverClassification::UseDefault
        )
    {
        return analysis;
    }

    let disposition =
        classify_failure_disposition(provider_api_format, analysis.classification, status_code);
    let decision = match disposition.retry_action {
        FailureRetryAction::Stop | FailureRetryAction::SameCredential => {
            LocalFailoverDecision::StopLocalFailover
        }
        FailureRetryAction::NextCandidate
        | FailureRetryAction::NextCredential
        | FailureRetryAction::NextEndpoint => LocalFailoverDecision::RetryNextCandidate,
    };

    LocalFailoverAnalysis {
        classification: analysis.classification,
        decision,
    }
}

pub(crate) fn recover_local_failover_decision(
    policy: &LocalFailoverPolicy,
    input: LocalFailoverInput<'_>,
) -> LocalFailoverDecision {
    analyze_local_failover(policy, input).decision
}

const fn decision_from_classification(
    classification: LocalFailoverClassification,
) -> LocalFailoverDecision {
    match classification {
        LocalFailoverClassification::UseDefault => LocalFailoverDecision::UseDefault,
        LocalFailoverClassification::StopStatusCode
        | LocalFailoverClassification::StopErrorPattern
        | LocalFailoverClassification::StopExecutionError
        | LocalFailoverClassification::StopCyberPolicy => LocalFailoverDecision::StopLocalFailover,
        LocalFailoverClassification::RetrySuccessPattern
        | LocalFailoverClassification::RetryStatusCode
        | LocalFailoverClassification::RetryUpstreamFailure => {
            LocalFailoverDecision::RetryNextCandidate
        }
    }
}

#[cfg(test)]
mod tests;
