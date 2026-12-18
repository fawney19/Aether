use std::collections::{BTreeMap, BTreeSet};

use aether_data_contracts::repository::{
    candidates::{RequestCandidateStatus, StoredRequestCandidate},
    usage::StoredRequestUsageAudit,
};

use crate::{AppState, GatewayError};

#[derive(Clone, Debug, Default)]
pub(crate) struct UsageAttemptFlags {
    pub(crate) has_fallback: bool,
    pub(crate) has_retry: bool,
    /// 是否存在"被调度跳过"的候选（调度阶段判定本次不可用，从未向上游发起请求）。
    ///
    /// 这是与 has_fallback 正交的信号：has_fallback 表示"更靠前的候选真的失败并被换掉"，
    /// 而本字段表示"更靠前的候选压根没被发出去"。两者在日志列表里观感都是"换了提供商"，
    /// 但用户拿不到 has_fallback 小图标时容易误判为调度错误，故单独暴露。
    pub(crate) has_skipped_candidate: bool,
    /// 跳过原因（去重、保持出现顺序），用于前端 tooltip 直接说明"为什么没用它"。
    pub(crate) skipped_candidate_reasons: Vec<String>,
}

pub(crate) fn attempt_status_filter(status: Option<&str>) -> Option<&'static str> {
    match status?.trim().to_ascii_lowercase().as_str() {
        "has_fallback" => Some("has_fallback"),
        "has_retry" => Some("has_retry"),
        "has_skipped_candidate" => Some("has_skipped_candidate"),
        _ => None,
    }
}

fn candidate_failed_before_fallback(candidate: &StoredRequestCandidate) -> bool {
    candidate.status.is_attempted(candidate.started_at_unix_ms)
        && (matches!(
            candidate.status,
            RequestCandidateStatus::Failed | RequestCandidateStatus::Cancelled
        ) || candidate.status_code.is_some_and(|code| code >= 400))
}

fn candidate_was_retried(candidate: &StoredRequestCandidate) -> bool {
    candidate.retry_index > 0 && candidate.status.is_attempted(candidate.started_at_unix_ms)
}

fn final_candidate_index(
    item: &StoredRequestUsageAudit,
    candidates: &[StoredRequestCandidate],
) -> Option<u64> {
    if let Some(candidate_id) = item.routing_candidate_id() {
        if let Some(candidate) = candidates
            .iter()
            .find(|candidate| candidate.id == candidate_id)
        {
            return Some(u64::from(candidate.candidate_index));
        }
    }

    item.routing_candidate_index().or_else(|| {
        candidates
            .iter()
            .filter(|candidate| candidate.status.is_attempted(candidate.started_at_unix_ms))
            .max_by(|left, right| {
                left.candidate_index
                    .cmp(&right.candidate_index)
                    .then(left.retry_index.cmp(&right.retry_index))
            })
            .map(|candidate| u64::from(candidate.candidate_index))
    })
}

pub(crate) fn attempt_flags_from_candidates(
    item: &StoredRequestUsageAudit,
    candidates: &[StoredRequestCandidate],
) -> UsageAttemptFlags {
    let final_candidate_index = final_candidate_index(item, candidates);
    let has_fallback = final_candidate_index.is_some_and(|final_index| {
        candidates.iter().any(|candidate| {
            u64::from(candidate.candidate_index) < final_index
                && candidate_failed_before_fallback(candidate)
        })
    });
    let has_retry = candidates.iter().any(candidate_was_retried);
    let skipped_candidate_reasons = skipped_candidate_reasons(candidates);

    UsageAttemptFlags {
        has_fallback,
        has_retry,
        has_skipped_candidate: !skipped_candidate_reasons.is_empty(),
        skipped_candidate_reasons,
    }
}

/// 收集被跳过候选的原因，去重并保持候选顺序（决定性的在前，便于阅读）。
pub(crate) fn skipped_candidate_reasons(candidates: &[StoredRequestCandidate]) -> Vec<String> {
    let mut reasons = Vec::new();
    for candidate in candidates
        .iter()
        .filter(|candidate| candidate.status == RequestCandidateStatus::Skipped)
    {
        let Some(reason) = candidate
            .skip_reason
            .as_deref()
            .map(str::trim)
            .filter(|reason| !reason.is_empty())
        else {
            continue;
        };
        if !reasons.iter().any(|existing| existing == reason) {
            reasons.push(reason.to_string());
        }
    }
    reasons
}

pub(crate) fn attempt_flags_for_item(
    item: &StoredRequestUsageAudit,
    flags_by_usage_id: &BTreeMap<String, UsageAttemptFlags>,
    request_candidate_reader_available: bool,
) -> UsageAttemptFlags {
    flags_by_usage_id.get(&item.id).cloned().unwrap_or_else(|| {
        if request_candidate_reader_available {
            UsageAttemptFlags::default()
        } else {
            UsageAttemptFlags {
                has_fallback: item.has_fallback(),
                has_retry: false,
                has_skipped_candidate: false,
                skipped_candidate_reasons: Vec::new(),
            }
        }
    })
}

impl UsageAttemptFlags {
    pub(crate) fn matches(&self, status: &str) -> bool {
        match status {
            "has_fallback" => self.has_fallback,
            "has_retry" => self.has_retry,
            "has_skipped_candidate" => self.has_skipped_candidate,
            _ => true,
        }
    }
}

/// Only read attempts for usage rows already scoped to this account or report.
pub(crate) async fn resolve_attempt_flags_by_usage_id(
    state: &AppState,
    items: &[StoredRequestUsageAudit],
) -> Result<BTreeMap<String, UsageAttemptFlags>, GatewayError> {
    let mut result = BTreeMap::new();
    if !state.has_request_candidate_data_reader() {
        return Ok(result);
    }
    for page in items.chunks(256) {
        let request_ids = page
            .iter()
            .map(|item| item.request_id.clone())
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect::<Vec<_>>();
        let mut by_request = BTreeMap::<String, Vec<StoredRequestCandidate>>::new();
        for candidate in state
            .read_request_candidates_by_request_ids(&request_ids)
            .await?
        {
            by_request
                .entry(candidate.request_id.clone())
                .or_default()
                .push(candidate);
        }
        for item in page {
            let candidates = by_request
                .get(&item.request_id)
                .map_or(&[][..], Vec::as_slice);
            result.insert(
                item.id.clone(),
                attempt_flags_from_candidates(item, candidates),
            );
        }
    }
    Ok(result)
}
