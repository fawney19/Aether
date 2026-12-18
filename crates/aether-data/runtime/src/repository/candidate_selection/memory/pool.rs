//! Index immutable pool fixtures once. A page or score lookup must never have
//! to clone all keys for the same API format before checking the group.
use std::collections::{BTreeMap, BTreeSet};

use md5::{Digest, Md5};

use super::{
    eligible_for_format, row_active, StoredMinimalCandidateSelectionRow as Row,
    StoredPoolKeyCandidateOrder, StoredPoolKeyCandidateRowsByKeyIdsQuery,
    StoredPoolKeyCandidateRowsQuery,
};

type GroupId = (String, String, String);

#[derive(Debug, Default)]
pub(super) struct PoolIndex(BTreeMap<GroupId, Group>);

#[derive(Debug, Default)]
struct Group {
    priority: Vec<usize>,
    by_id: Vec<usize>,
    ring: Vec<([u8; 16], usize)>,
}

// Match PostgreSQL's md5(text) COLLATE "C" ordering. This is a position in a
// sorted index, independent of any credentials or account contents.
fn position(id: &str) -> [u8; 16] {
    Md5::digest(id.as_bytes()).into()
}

impl PoolIndex {
    pub(super) fn build(rows: &[Row]) -> Self {
        let mut index = Self::default();
        for (i, row) in rows.iter().enumerate().filter(|(_, row)| row_active(row)) {
            let group = index
                .0
                .entry((
                    row.provider_id.clone(),
                    row.endpoint_id.clone(),
                    row.model_id.clone(),
                ))
                .or_default();
            group.priority.push(i);
        }
        for group in index.0.values_mut() {
            // The in-memory row has no last_used_at. As before, temporal
            // strategies fall back to internal priority and stable key ID.
            group
                .priority
                .sort_by_key(|&i| (rows[i].key_internal_priority, &rows[i].key_id));
            group.by_id.clone_from(&group.priority);
            group.by_id.sort_by_key(|&i| &rows[i].key_id);
            group.ring = group
                .by_id
                .iter()
                .map(|&i| (position(&rows[i].key_id), i))
                .collect();
            group.ring.sort_by_key(|&(hash, _)| hash);
        }
        index
    }

    pub(super) fn page(&self, rows: &[Row], query: &StoredPoolKeyCandidateRowsQuery) -> Vec<Row> {
        let Some(group) = self.0.get(&(
            query.provider_id.clone(),
            query.endpoint_id.clone(),
            query.model_id.clone(),
        )) else {
            return Vec::new();
        };
        let eligible = |&i: &usize| eligible_for_format(&rows[i], query.api_format.trim());
        let offset = query.offset as usize;
        let limit = query.limit as usize;
        let cursor = match &query.order {
            StoredPoolKeyCandidateOrder::LoadBalance { seed } => Some((seed, None)),
            StoredPoolKeyCandidateOrder::LoadBalanceAfter { seed, after_key_id } => {
                Some((seed, Some(after_key_id)))
            }
            _ => None,
        };
        if let Some((seed, after)) = cursor {
            let start = position(seed);
            let pivot = group.ring.partition_point(|(hash, _)| *hash < start);
            let mut tail = pivot;
            let mut head = 0;
            if let Some(id) = after {
                let bound = position(id);
                let next = group
                    .ring
                    .partition_point(|&(hash, i)| (hash, &rows[i].key_id) <= (bound, id));
                if bound >= start {
                    tail = next;
                } else {
                    tail = group.ring.len();
                    head = next;
                }
            }
            return group.ring[tail..]
                .iter()
                .chain(&group.ring[head..pivot])
                .map(|&(_, i)| i)
                .filter(eligible)
                .skip(offset)
                .take(limit)
                .map(|i| rows[i].clone())
                .collect();
        }
        group
            .priority
            .iter()
            .copied()
            .filter(eligible)
            .skip(offset)
            .take(limit)
            .map(|i| rows[i].clone())
            .collect()
    }

    pub(super) fn by_ids(
        &self,
        rows: &[Row],
        query: &StoredPoolKeyCandidateRowsByKeyIdsQuery,
    ) -> Vec<Row> {
        let Some(group) = self.0.get(&(
            query.provider_id.clone(),
            query.endpoint_id.clone(),
            query.model_id.clone(),
        )) else {
            return Vec::new();
        };
        // Match the SQL adapter's last-occurrence ordering for repeated IDs.
        let mut seen = BTreeSet::new();
        let mut distinct = query
            .key_ids
            .iter()
            .rev()
            .filter(|id| seen.insert(id.as_str()))
            .collect::<Vec<_>>();
        distinct.reverse();
        let mut result = Vec::with_capacity(distinct.len());
        for id in distinct {
            let start = group.by_id.partition_point(|&i| &rows[i].key_id < id);
            for &i in &group.by_id[start..] {
                let row = &rows[i];
                if row.key_id != *id {
                    break;
                }
                if eligible_for_format(row, query.api_format.trim()) {
                    result.push(row.clone());
                }
            }
        }
        result
    }
}
