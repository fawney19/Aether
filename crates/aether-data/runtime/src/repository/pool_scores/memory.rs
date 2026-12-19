use std::collections::BTreeMap;
use std::sync::RwLock;

use async_trait::async_trait;

use super::{
    score_with_delta, GetPoolMemberScoresByIdsQuery, ListPoolMemberProbeCandidatesQuery,
    ListPoolMemberScoresQuery, ListRankedPoolMembersQuery, PoolMemberHardState, PoolMemberIdentity,
    PoolMemberProbeAttempt, PoolMemberProbeResult, PoolMemberProbeStatus,
    PoolMemberScheduleFeedback, PoolMemberScoreUpsertMode, PoolMemberScoreWriteRepository,
    PoolScoreReadRepository, PoolScoreScope, StoredPoolMemberScore, UpsertPoolMemberScore,
};
use crate::repository::pool_scores::merge_score_reason_patch;
use crate::DataLayerError;

#[derive(Debug, Default)]
pub struct InMemoryPoolMemberScoreRepository {
    scores: RwLock<BTreeMap<String, StoredPoolMemberScore>>,
}

impl InMemoryPoolMemberScoreRepository {
    pub fn seed<I>(scores: I) -> Self
    where
        I: IntoIterator<Item = StoredPoolMemberScore>,
    {
        Self {
            scores: RwLock::new(
                scores
                    .into_iter()
                    .map(|score| (score.id.clone(), score))
                    .collect(),
            ),
        }
    }

    fn matches_identity(score: &StoredPoolMemberScore, identity: &PoolMemberIdentity) -> bool {
        score.pool_kind == identity.pool_kind
            && score.pool_id == identity.pool_id
            && score.member_kind == identity.member_kind
            && score.member_id == identity.member_id
    }

    fn matches_scope(score: &StoredPoolMemberScore, scope: Option<&PoolScoreScope>) -> bool {
        let Some(scope) = scope else {
            return true;
        };
        score.capability == scope.capability
            && score.scope_kind == scope.scope_kind
            && score.scope_id == scope.scope_id
    }

    fn ranked_page(
        mut matches: Vec<&StoredPoolMemberScore>,
        offset: usize,
        limit: usize,
    ) -> Vec<StoredPoolMemberScore> {
        if offset >= matches.len() {
            return Vec::new();
        }
        let order = |left: &&StoredPoolMemberScore, right: &&StoredPoolMemberScore| {
            right
                .score
                .partial_cmp(&left.score)
                .unwrap_or_else(|| right.score.total_cmp(&left.score))
                .then_with(|| right.last_ranked_at.cmp(&left.last_ranked_at))
                .then_with(|| left.member_id.cmp(&right.member_id))
                .then_with(|| left.id.cmp(&right.id))
        };
        // Only compare references and clone the actual page. The selection
        // boundary is exclusive, with member and score IDs breaking ties.
        let end = offset.saturating_add(limit.max(1));
        if end < matches.len() {
            matches.select_nth_unstable_by(end, order);
            matches.truncate(end);
        }
        if offset > 0 {
            matches.select_nth_unstable_by(offset, order);
        }
        let page = &mut matches[offset..];
        page.sort_unstable_by(order);
        page.iter().copied().cloned().collect()
    }

    fn sort_probe(scores: &mut [StoredPoolMemberScore]) {
        scores.sort_by(|left, right| {
            probe_priority(left)
                .cmp(&probe_priority(right))
                .then_with(|| right.probe_failure_count.cmp(&left.probe_failure_count))
                .then_with(|| {
                    left.last_probe_success_at
                        .unwrap_or(0)
                        .cmp(&right.last_probe_success_at.unwrap_or(0))
                })
                .then_with(|| {
                    left.last_scheduled_at
                        .unwrap_or(0)
                        .cmp(&right.last_scheduled_at.unwrap_or(0))
                        .reverse()
                })
                .then_with(|| left.member_id.cmp(&right.member_id))
        });
    }
}

#[async_trait]
impl PoolScoreReadRepository for InMemoryPoolMemberScoreRepository {
    async fn list_ranked_pool_members(
        &self,
        query: &ListRankedPoolMembersQuery,
    ) -> Result<Vec<StoredPoolMemberScore>, DataLayerError> {
        let hard_states = query
            .hard_states
            .iter()
            .copied()
            .collect::<std::collections::BTreeSet<_>>();
        let probe_statuses = query.probe_statuses.as_ref().map(|items| {
            items
                .iter()
                .copied()
                .collect::<std::collections::BTreeSet<_>>()
        });
        let scores = self
            .scores
            .read()
            .expect("pool member score repository lock");
        let matches = scores
            .values()
            .filter(|score| {
                score.pool_kind == query.pool_kind
                    && score.pool_id == query.pool_id
                    && score.capability == query.capability
                    && score.scope_kind == query.scope_kind
                    && score.scope_id == query.scope_id
                    && (hard_states.is_empty() || hard_states.contains(&score.hard_state))
                    && probe_statuses
                        .as_ref()
                        .is_none_or(|statuses| statuses.contains(&score.probe_status))
            })
            .collect();
        Ok(Self::ranked_page(matches, query.offset, query.limit))
    }

    async fn list_pool_member_scores(
        &self,
        query: &ListPoolMemberScoresQuery,
    ) -> Result<Vec<StoredPoolMemberScore>, DataLayerError> {
        let hard_states = query
            .hard_states
            .iter()
            .copied()
            .collect::<std::collections::BTreeSet<_>>();
        let probe_statuses = query.probe_statuses.as_ref().map(|items| {
            items
                .iter()
                .copied()
                .collect::<std::collections::BTreeSet<_>>()
        });
        let scores = self
            .scores
            .read()
            .expect("pool member score repository lock");
        let matches = scores
            .values()
            .filter(|score| {
                score.pool_kind == query.pool_kind
                    && score.pool_id == query.pool_id
                    && query
                        .capability
                        .as_ref()
                        .is_none_or(|capability| score.capability == *capability)
                    && query
                        .scope_kind
                        .as_ref()
                        .is_none_or(|scope_kind| score.scope_kind == *scope_kind)
                    && query
                        .scope_id
                        .as_ref()
                        .is_none_or(|scope_id| score.scope_id.as_ref() == Some(scope_id))
                    && (hard_states.is_empty() || hard_states.contains(&score.hard_state))
                    && probe_statuses
                        .as_ref()
                        .is_none_or(|statuses| statuses.contains(&score.probe_status))
            })
            .collect();
        Ok(Self::ranked_page(matches, query.offset, query.limit))
    }

    async fn list_pool_member_probe_candidates(
        &self,
        query: &ListPoolMemberProbeCandidatesQuery,
    ) -> Result<Vec<StoredPoolMemberScore>, DataLayerError> {
        let mut scores = self
            .scores
            .read()
            .expect("pool member score repository lock")
            .values()
            .filter(|score| {
                score.pool_kind == query.pool_kind
                    && score.pool_id == query.pool_id
                    && query
                        .capability
                        .as_ref()
                        .is_none_or(|capability| score.capability == *capability)
                    && matches!(
                        score.hard_state,
                        PoolMemberHardState::Available
                            | PoolMemberHardState::Unknown
                            | PoolMemberHardState::Cooldown
                            | PoolMemberHardState::QuotaExhausted
                    )
                    && match score.probe_status {
                        PoolMemberProbeStatus::Never
                        | PoolMemberProbeStatus::Failed
                        | PoolMemberProbeStatus::Stale => true,
                        PoolMemberProbeStatus::Ok => score
                            .last_probe_success_at
                            .is_none_or(|ts| ts <= query.stale_before_unix_secs),
                        PoolMemberProbeStatus::InProgress => score
                            .last_probe_attempt_at
                            .is_none_or(|ts| ts <= query.stale_before_unix_secs),
                    }
            })
            .cloned()
            .collect::<Vec<_>>();
        Self::sort_probe(&mut scores);
        Ok(scores.into_iter().take(query.limit.max(1)).collect())
    }

    async fn get_pool_member_scores_by_ids(
        &self,
        query: &GetPoolMemberScoresByIdsQuery,
    ) -> Result<Vec<StoredPoolMemberScore>, DataLayerError> {
        let ids = query.ids.iter().collect::<std::collections::BTreeSet<_>>();
        let scores = self
            .scores
            .read()
            .expect("pool member score repository lock");
        Ok(ids
            .into_iter()
            .filter_map(|id| scores.get(id).cloned())
            .collect())
    }
}

#[async_trait]
impl PoolMemberScoreWriteRepository for InMemoryPoolMemberScoreRepository {
    async fn upsert_pool_member_score_with_mode(
        &self,
        score: UpsertPoolMemberScore,
        mode: PoolMemberScoreUpsertMode,
    ) -> Result<StoredPoolMemberScore, DataLayerError> {
        score.validate()?;
        let stored = score.into_stored();
        let mut persisted = stored.clone();
        let mut scores = self
            .scores
            .write()
            .expect("pool member score repository lock");
        if let Some(existing) = scores.get(&stored.id) {
            match mode {
                PoolMemberScoreUpsertMode::PreserveExistingNullableTimestamps => {
                    persisted.last_scheduled_at =
                        persisted.last_scheduled_at.or(existing.last_scheduled_at);
                    persisted.last_success_at =
                        persisted.last_success_at.or(existing.last_success_at);
                    persisted.last_failure_at =
                        persisted.last_failure_at.or(existing.last_failure_at);
                    persisted.last_probe_attempt_at = persisted
                        .last_probe_attempt_at
                        .or(existing.last_probe_attempt_at);
                    persisted.last_probe_success_at = persisted
                        .last_probe_success_at
                        .or(existing.last_probe_success_at);
                    persisted.last_probe_failure_at = persisted
                        .last_probe_failure_at
                        .or(existing.last_probe_failure_at);
                }
                PoolMemberScoreUpsertMode::OAuthRecovery => {
                    let recovery_at = stored.updated_at;
                    if existing.updated_at > recovery_at {
                        persisted.score = existing.score;
                        persisted.hard_state = existing.hard_state;
                        persisted.score_version = existing.score_version;
                        persisted.score_reason = existing.score_reason.clone();
                        persisted.last_ranked_at = existing.last_ranked_at;
                    }

                    persisted.last_scheduled_at = existing.last_scheduled_at;
                    persisted.last_success_at = existing.last_success_at;
                    persisted.last_probe_attempt_at = existing.last_probe_attempt_at;
                    persisted.last_probe_success_at = existing.last_probe_success_at;

                    if existing
                        .last_failure_at
                        .is_some_and(|failed_at| failed_at > recovery_at)
                    {
                        persisted.last_failure_at = existing.last_failure_at;
                        persisted.failure_count = existing.failure_count;
                    }
                    if existing
                        .last_probe_failure_at
                        .is_some_and(|failed_at| failed_at > recovery_at)
                    {
                        persisted.last_probe_failure_at = existing.last_probe_failure_at;
                        persisted.probe_failure_count = existing.probe_failure_count;
                    }
                    if [
                        existing.last_probe_attempt_at,
                        existing.last_probe_success_at,
                        existing.last_probe_failure_at,
                    ]
                    .into_iter()
                    .flatten()
                    .any(|observed_at| observed_at > recovery_at)
                    {
                        persisted.probe_status = existing.probe_status;
                    }
                    persisted.updated_at = existing.updated_at.max(recovery_at);
                }
            }
        }
        scores.insert(stored.id.clone(), persisted);
        Ok(stored)
    }

    async fn mark_pool_member_probe_in_progress(
        &self,
        attempt: PoolMemberProbeAttempt,
    ) -> Result<usize, DataLayerError> {
        let mut updated = 0;
        let mut guard = self
            .scores
            .write()
            .expect("pool member score repository lock");
        for score in guard.values_mut() {
            if !Self::matches_identity(score, &attempt.identity)
                || !Self::matches_scope(score, attempt.scope.as_ref())
            {
                continue;
            }
            score.last_probe_attempt_at = Some(attempt.attempted_at);
            score.probe_status = PoolMemberProbeStatus::InProgress;
            score.score_reason = merge_score_reason_patch(
                score.score_reason.clone(),
                attempt.score_reason_patch.clone(),
            );
            score.updated_at = attempt.attempted_at;
            updated += 1;
        }
        Ok(updated)
    }

    async fn record_pool_member_probe_result(
        &self,
        result: PoolMemberProbeResult,
    ) -> Result<usize, DataLayerError> {
        let mut updated = 0;
        let mut guard = self
            .scores
            .write()
            .expect("pool member score repository lock");
        for score in guard.values_mut() {
            if !Self::matches_identity(score, &result.identity)
                || !Self::matches_scope(score, result.scope.as_ref())
            {
                continue;
            }
            score.last_probe_attempt_at = Some(result.attempted_at);
            score.probe_status = result.probe_status;
            if result.succeeded {
                score.last_probe_success_at = Some(result.attempted_at);
                score.probe_failure_count = 0;
            } else {
                score.last_probe_failure_at = Some(result.attempted_at);
                score.probe_failure_count = score.probe_failure_count.saturating_add(1);
            }
            if let Some(hard_state) = result.hard_state {
                score.hard_state = hard_state;
            }
            score.score_reason = merge_score_reason_patch(
                score.score_reason.clone(),
                result.score_reason_patch.clone(),
            );
            score.updated_at = result.attempted_at;
            updated += 1;
        }
        Ok(updated)
    }

    async fn record_pool_member_schedule_feedback(
        &self,
        feedback: PoolMemberScheduleFeedback,
    ) -> Result<usize, DataLayerError> {
        let mut updated = 0;
        let mut guard = self
            .scores
            .write()
            .expect("pool member score repository lock");
        for score in guard.values_mut() {
            if !Self::matches_identity(score, &feedback.identity)
                || !Self::matches_scope(score, feedback.scope.as_ref())
            {
                continue;
            }
            score.last_scheduled_at = Some(feedback.scheduled_at);
            match feedback.succeeded {
                Some(true) => {
                    score.last_success_at = Some(feedback.scheduled_at);
                }
                Some(false) => {
                    score.last_failure_at = Some(feedback.scheduled_at);
                    score.failure_count = score.failure_count.saturating_add(1);
                }
                None => {}
            }
            if let Some(hard_state) = feedback.hard_state {
                score.hard_state = hard_state;
            }
            score.score = score_with_delta(score.score, feedback.score_delta);
            score.score_reason = merge_score_reason_patch(
                score.score_reason.clone(),
                feedback.score_reason_patch.clone(),
            );
            score.updated_at = feedback.scheduled_at;
            updated += 1;
        }
        Ok(updated)
    }

    async fn mark_pool_member_hard_state(
        &self,
        identity: &PoolMemberIdentity,
        scope: Option<&PoolScoreScope>,
        hard_state: PoolMemberHardState,
        updated_at: u64,
    ) -> Result<usize, DataLayerError> {
        let mut updated = 0;
        let mut guard = self
            .scores
            .write()
            .expect("pool member score repository lock");
        for score in guard.values_mut() {
            if Self::matches_identity(score, identity) && Self::matches_scope(score, scope) {
                score.hard_state = hard_state;
                score.updated_at = updated_at;
                updated += 1;
            }
        }
        Ok(updated)
    }

    async fn delete_pool_member_scores_for_members(
        &self,
        identities: &[PoolMemberIdentity],
    ) -> Result<usize, DataLayerError> {
        if identities.is_empty() {
            return Ok(0);
        }
        let selected = identities
            .iter()
            .map(|id| {
                (
                    id.pool_kind.as_str(),
                    id.pool_id.as_str(),
                    id.member_kind.as_str(),
                    id.member_id.as_str(),
                )
            })
            .collect::<std::collections::HashSet<_>>();
        let mut guard = self
            .scores
            .write()
            .expect("pool member score repository lock");
        let before = guard.len();
        guard.retain(|_, score| {
            !selected.contains(&(
                score.pool_kind.as_str(),
                score.pool_id.as_str(),
                score.member_kind.as_str(),
                score.member_id.as_str(),
            ))
        });
        Ok(before.saturating_sub(guard.len()))
    }
}

fn probe_priority(score: &StoredPoolMemberScore) -> u8 {
    if score.last_scheduled_at.is_some() && score.probe_status != PoolMemberProbeStatus::Ok {
        return 0;
    }
    match score.hard_state {
        PoolMemberHardState::QuotaExhausted => 1,
        PoolMemberHardState::Unknown => 2,
        _ if score.probe_status == PoolMemberProbeStatus::Stale => 3,
        _ => 4,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::repository::pool_scores::{
        POOL_KIND_PROVIDER_KEY_POOL, POOL_MEMBER_KIND_PROVIDER_API_KEY,
        POOL_SCORE_CAPABILITY_API_FORMAT, POOL_SCORE_SCOPE_KIND_MODEL,
    };

    fn score(id: &str, member_id: &str, value: f64) -> StoredPoolMemberScore {
        StoredPoolMemberScore {
            id: id.to_string(),
            pool_kind: POOL_KIND_PROVIDER_KEY_POOL.to_string(),
            pool_id: "provider-1".to_string(),
            member_kind: POOL_MEMBER_KIND_PROVIDER_API_KEY.to_string(),
            member_id: member_id.to_string(),
            capability: POOL_SCORE_CAPABILITY_API_FORMAT.to_string(),
            scope_kind: POOL_SCORE_SCOPE_KIND_MODEL.to_string(),
            scope_id: Some("model-1".to_string()),
            score: value,
            hard_state: PoolMemberHardState::Available,
            score_version: 1,
            score_reason: serde_json::json!({}),
            last_ranked_at: Some(1),
            last_scheduled_at: None,
            last_success_at: None,
            last_failure_at: None,
            failure_count: 0,
            last_probe_attempt_at: None,
            last_probe_success_at: None,
            last_probe_failure_at: None,
            probe_failure_count: 0,
            probe_status: PoolMemberProbeStatus::Never,
            updated_at: 1,
        }
    }

    fn upsert(score: &StoredPoolMemberScore) -> UpsertPoolMemberScore {
        UpsertPoolMemberScore {
            id: score.id.clone(),
            identity: PoolMemberIdentity {
                pool_kind: score.pool_kind.clone(),
                pool_id: score.pool_id.clone(),
                member_kind: score.member_kind.clone(),
                member_id: score.member_id.clone(),
            },
            scope: PoolScoreScope {
                capability: score.capability.clone(),
                scope_kind: score.scope_kind.clone(),
                scope_id: score.scope_id.clone(),
            },
            score: score.score,
            hard_state: score.hard_state,
            score_version: score.score_version,
            score_reason: score.score_reason.clone(),
            last_ranked_at: score.last_ranked_at,
            last_scheduled_at: score.last_scheduled_at,
            last_success_at: score.last_success_at,
            last_failure_at: score.last_failure_at,
            failure_count: score.failure_count,
            last_probe_attempt_at: score.last_probe_attempt_at,
            last_probe_success_at: score.last_probe_success_at,
            last_probe_failure_at: score.last_probe_failure_at,
            probe_failure_count: score.probe_failure_count,
            probe_status: score.probe_status,
            updated_at: score.updated_at,
        }
    }

    #[tokio::test]
    async fn lists_ranked_members_by_score() {
        let repository = InMemoryPoolMemberScoreRepository::seed(vec![
            score("score-1", "key-1", 0.2),
            score("score-2", "key-2", 0.9),
        ]);

        let rows = repository
            .list_ranked_pool_members(&ListRankedPoolMembersQuery {
                pool_kind: POOL_KIND_PROVIDER_KEY_POOL.to_string(),
                pool_id: "provider-1".to_string(),
                capability: POOL_SCORE_CAPABILITY_API_FORMAT.to_string(),
                scope_kind: POOL_SCORE_SCOPE_KIND_MODEL.to_string(),
                scope_id: Some("model-1".to_string()),
                hard_states: vec![PoolMemberHardState::Available],
                probe_statuses: None,
                offset: 0,
                limit: 10,
            })
            .await
            .expect("list should succeed");

        assert_eq!(
            rows.into_iter()
                .map(|row| row.member_id)
                .collect::<Vec<_>>(),
            vec!["key-2".to_string(), "key-1".to_string()]
        );
    }

    #[test]
    fn ranked_pages_have_stable_ties_and_bounded_offsets() {
        let mut rows = (0..257)
            .map(|i| {
                let mut row = score(
                    &format!("id-{i:03}"),
                    &format!("key-{}", i % 7),
                    (i % 5) as f64,
                );
                row.last_ranked_at = (i % 4 != 0).then_some(i % 3);
                row
            })
            .collect::<Vec<_>>();
        rows.reverse();
        let mut expected = rows.clone();
        expected.sort_by(|a, b| {
            b.score
                .total_cmp(&a.score)
                .then(b.last_ranked_at.cmp(&a.last_ranked_at))
                .then(a.member_id.cmp(&b.member_id))
                .then(a.id.cmp(&b.id))
        });
        for (offset, limit) in [
            (0, 64),
            (7, 3),
            (64, 64),
            (256, 64),
            (257, 1),
            (25, usize::MAX),
            (usize::MAX, 1),
        ] {
            let actual = InMemoryPoolMemberScoreRepository::ranked_page(
                rows.iter().collect(),
                offset,
                limit,
            );
            assert_eq!(
                actual,
                expected
                    .iter()
                    .skip(offset)
                    .take(limit)
                    .cloned()
                    .collect::<Vec<_>>()
            );
        }
    }

    #[tokio::test]
    async fn marks_probe_in_progress_without_incrementing_failure_count() {
        let repository =
            InMemoryPoolMemberScoreRepository::seed(vec![score("score-1", "key-1", 0.2)]);

        let updated = repository
            .mark_pool_member_probe_in_progress(PoolMemberProbeAttempt {
                identity: PoolMemberIdentity::provider_api_key("provider-1", "key-1"),
                scope: None,
                attempted_at: 100,
                score_reason_patch: Some(serde_json::json!({ "last_probe": "in_progress" })),
            })
            .await
            .expect("mark should succeed");

        assert_eq!(updated, 1);
        let rows = repository
            .list_pool_member_scores(&ListPoolMemberScoresQuery {
                pool_kind: POOL_KIND_PROVIDER_KEY_POOL.to_string(),
                pool_id: "provider-1".to_string(),
                capability: None,
                scope_kind: None,
                scope_id: None,
                hard_states: Vec::new(),
                probe_statuses: Some(vec![PoolMemberProbeStatus::InProgress]),
                offset: 0,
                limit: 10,
            })
            .await
            .expect("list should succeed");

        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].last_probe_attempt_at, Some(100));
        assert_eq!(rows[0].probe_failure_count, 0);
    }

    async fn load_score(repository: &InMemoryPoolMemberScoreRepository) -> StoredPoolMemberScore {
        repository
            .get_pool_member_scores_by_ids(&GetPoolMemberScoresByIdsQuery {
                ids: vec!["score-1".to_string()],
            })
            .await
            .expect("pool score should load")
            .pop()
            .expect("pool score should exist")
    }

    #[tokio::test]
    async fn ordinary_upsert_preserves_existing_nullable_timestamps() {
        let mut existing = score("score-1", "key-1", 0.2);
        existing.last_scheduled_at = Some(100);
        existing.last_success_at = Some(101);
        existing.last_failure_at = Some(102);
        existing.last_probe_attempt_at = Some(103);
        existing.last_probe_success_at = Some(104);
        existing.last_probe_failure_at = Some(105);
        let repository = InMemoryPoolMemberScoreRepository::seed(vec![existing]);
        let incoming = score("score-1", "key-1", 0.9);

        repository
            .upsert_pool_member_score(upsert(&incoming))
            .await
            .expect("ordinary upsert should succeed");
        let preserved = load_score(&repository).await;
        assert_eq!(preserved.last_scheduled_at, Some(100));
        assert_eq!(preserved.last_success_at, Some(101));
        assert_eq!(preserved.last_failure_at, Some(102));
        assert_eq!(preserved.last_probe_attempt_at, Some(103));
        assert_eq!(preserved.last_probe_success_at, Some(104));
        assert_eq!(preserved.last_probe_failure_at, Some(105));
    }

    #[tokio::test]
    async fn oauth_recovery_clears_old_failures_and_preserves_success_history() {
        let mut existing = score("score-1", "key-1", 0.2);
        existing.hard_state = PoolMemberHardState::AuthInvalid;
        existing.score_reason = serde_json::json!({"state": "invalid"});
        existing.last_ranked_at = Some(90);
        existing.last_scheduled_at = Some(80);
        existing.last_success_at = Some(81);
        existing.last_failure_at = Some(90);
        existing.failure_count = 9;
        existing.last_probe_attempt_at = Some(82);
        existing.last_probe_success_at = Some(83);
        existing.last_probe_failure_at = Some(91);
        existing.probe_failure_count = 4;
        existing.probe_status = PoolMemberProbeStatus::Failed;
        existing.updated_at = 91;
        let repository = InMemoryPoolMemberScoreRepository::seed(vec![existing]);
        let mut recovery = score("score-1", "key-1", 0.9);
        recovery.score_reason = serde_json::json!({"state": "recovered"});
        recovery.last_ranked_at = Some(100);
        recovery.updated_at = 100;

        repository
            .upsert_pool_member_score_with_mode(
                upsert(&recovery),
                PoolMemberScoreUpsertMode::OAuthRecovery,
            )
            .await
            .expect("OAuth recovery should succeed");
        let recovered = load_score(&repository).await;
        assert_eq!(recovered.score, 0.9);
        assert_eq!(recovered.hard_state, PoolMemberHardState::Available);
        assert_eq!(
            recovered.score_reason,
            serde_json::json!({"state": "recovered"})
        );
        assert_eq!(recovered.last_ranked_at, Some(100));
        assert_eq!(recovered.last_scheduled_at, Some(80));
        assert_eq!(recovered.last_success_at, Some(81));
        assert_eq!(recovered.last_failure_at, None);
        assert_eq!(recovered.failure_count, 0);
        assert_eq!(recovered.last_probe_attempt_at, Some(82));
        assert_eq!(recovered.last_probe_success_at, Some(83));
        assert_eq!(recovered.last_probe_failure_at, None);
        assert_eq!(recovered.probe_failure_count, 0);
        assert_eq!(recovered.probe_status, PoolMemberProbeStatus::Never);
        assert_eq!(recovered.updated_at, 100);
    }

    #[tokio::test]
    async fn oauth_recovery_preserves_feedback_newer_than_recovery() {
        let mut current = score("score-1", "key-1", 0.3);
        current.hard_state = PoolMemberHardState::AuthInvalid;
        current.score_version = 7;
        current.score_reason = serde_json::json!({"state": "newer_failure"});
        current.last_ranked_at = Some(120);
        current.last_scheduled_at = Some(120);
        current.last_success_at = Some(80);
        current.last_failure_at = Some(120);
        current.failure_count = 3;
        current.last_probe_attempt_at = Some(130);
        current.last_probe_success_at = Some(85);
        current.last_probe_failure_at = Some(130);
        current.probe_failure_count = 2;
        current.probe_status = PoolMemberProbeStatus::Failed;
        current.updated_at = 130;
        let repository = InMemoryPoolMemberScoreRepository::seed(vec![current.clone()]);
        let mut stale_recovery = score("score-1", "key-1", 1.0);
        stale_recovery.score_version = 8;
        stale_recovery.score_reason = serde_json::json!({"state": "recovered"});
        stale_recovery.last_ranked_at = Some(100);
        stale_recovery.updated_at = 100;

        repository
            .upsert_pool_member_score_with_mode(
                upsert(&stale_recovery),
                PoolMemberScoreUpsertMode::OAuthRecovery,
            )
            .await
            .expect("stale OAuth recovery should succeed");
        let preserved = load_score(&repository).await;
        assert_eq!(preserved.score, current.score);
        assert_eq!(preserved.hard_state, current.hard_state);
        assert_eq!(preserved.score_version, current.score_version);
        assert_eq!(preserved.score_reason, current.score_reason);
        assert_eq!(preserved.last_ranked_at, current.last_ranked_at);
        assert_eq!(preserved.last_scheduled_at, current.last_scheduled_at);
        assert_eq!(preserved.last_success_at, current.last_success_at);
        assert_eq!(preserved.last_failure_at, current.last_failure_at);
        assert_eq!(preserved.failure_count, current.failure_count);
        assert_eq!(
            preserved.last_probe_attempt_at,
            current.last_probe_attempt_at
        );
        assert_eq!(
            preserved.last_probe_success_at,
            current.last_probe_success_at
        );
        assert_eq!(
            preserved.last_probe_failure_at,
            current.last_probe_failure_at
        );
        assert_eq!(preserved.probe_failure_count, current.probe_failure_count);
        assert_eq!(preserved.probe_status, current.probe_status);
        assert_eq!(preserved.updated_at, current.updated_at);
    }
}
