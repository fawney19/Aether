use std::collections::{BTreeMap, BTreeSet};
use std::sync::RwLock;

use async_trait::async_trait;

use super::{
    BackgroundTaskListItem, BackgroundTaskListPage, BackgroundTaskListQuery,
    BackgroundTaskReadRepository, BackgroundTaskStatus, BackgroundTaskSummary,
    BackgroundTaskWriteRepository, StoredBackgroundTaskEvent, StoredBackgroundTaskRun,
    StoredBackgroundTaskRunPage, UpsertBackgroundTaskEvent, UpsertBackgroundTaskRun,
};
use crate::DataLayerError;

#[derive(Debug, Default)]
struct InMemoryBackgroundTaskIndex {
    runs: BTreeMap<String, StoredBackgroundTaskRun>,
    events_by_run: BTreeMap<String, Vec<StoredBackgroundTaskEvent>>,
}

#[derive(Debug, Default)]
pub struct InMemoryBackgroundTaskRepository {
    index: RwLock<InMemoryBackgroundTaskIndex>,
}

impl InMemoryBackgroundTaskRepository {
    fn matches_filter(run: &StoredBackgroundTaskRun, query: &BackgroundTaskListQuery) -> bool {
        if let Some(kind) = query.kind {
            if run.kind != kind {
                return false;
            }
        }
        if let Some(status) = query.status {
            if run.status != status {
                return false;
            }
        }
        if let Some(trigger) = query.trigger.as_deref() {
            if run.trigger != trigger {
                return false;
            }
        }
        if let Some(task_key_substring) = query.task_key_substring.as_deref() {
            let needle = task_key_substring.to_ascii_lowercase();
            if !run.task_key.to_ascii_lowercase().contains(&needle) {
                return false;
            }
        }
        true
    }

    fn page<T>(
        &self,
        query: &BackgroundTaskListQuery,
        project: impl Fn(&StoredBackgroundTaskRun) -> T,
    ) -> (Vec<T>, usize) {
        let index = self.index.read().expect("background task repository lock");
        let mut items = index
            .runs
            .values()
            .filter(|run| Self::matches_filter(run, query))
            .collect::<Vec<_>>();
        items.sort_unstable_by_key(|run| {
            std::cmp::Reverse((run.created_at_unix_secs, run.updated_at_unix_secs, &run.id))
        });
        let total = items.len();
        let items = items
            .into_iter()
            .skip(query.offset)
            .take(query.limit.max(1))
            .map(project)
            .collect();
        (items, total)
    }

    pub fn seed_runs<I>(runs: I) -> Self
    where
        I: IntoIterator<Item = StoredBackgroundTaskRun>,
    {
        let mut index = InMemoryBackgroundTaskIndex::default();
        for mut run in runs {
            run.sanitize_persisted_data();
            index.runs.insert(run.id.clone(), run);
        }
        Self {
            index: RwLock::new(index),
        }
    }
}

#[async_trait]
impl BackgroundTaskReadRepository for InMemoryBackgroundTaskRepository {
    async fn find_run(
        &self,
        run_id: &str,
    ) -> Result<Option<StoredBackgroundTaskRun>, DataLayerError> {
        Ok(self
            .index
            .read()
            .expect("background task repository lock")
            .runs
            .get(run_id)
            .cloned())
    }

    async fn list_runs(
        &self,
        query: &BackgroundTaskListQuery,
    ) -> Result<StoredBackgroundTaskRunPage, DataLayerError> {
        let (items, total) = self.page(query, StoredBackgroundTaskRun::clone);
        Ok(StoredBackgroundTaskRunPage { items, total })
    }

    async fn list_run_summaries(
        &self,
        query: &BackgroundTaskListQuery,
    ) -> Result<BackgroundTaskListPage, DataLayerError> {
        let (items, total) = self.page(query, |run| BackgroundTaskListItem::from(run));
        Ok(BackgroundTaskListPage { items, total })
    }

    async fn list_events(
        &self,
        run_id: &str,
        offset: usize,
        limit: usize,
        include_payload: bool,
    ) -> Result<Vec<StoredBackgroundTaskEvent>, DataLayerError> {
        let index = self.index.read().expect("background task repository lock");
        let Some(events) = index.events_by_run.get(run_id) else {
            return Ok(Vec::new());
        };
        Ok(events
            .iter()
            .skip(offset)
            .take(limit.max(1))
            .map(|event| {
                if include_payload {
                    event.clone()
                } else {
                    StoredBackgroundTaskEvent {
                        id: event.id.clone(),
                        run_id: event.run_id.clone(),
                        event_type: event.event_type.clone(),
                        message: event.message.clone(),
                        payload_json: None,
                        created_at_unix_secs: event.created_at_unix_secs,
                    }
                }
            })
            .collect())
    }

    async fn summarize_runs(&self) -> Result<BackgroundTaskSummary, DataLayerError> {
        let index = self.index.read().expect("background task repository lock");
        let mut summary = BackgroundTaskSummary::default();
        for run in index.runs.values() {
            summary.add_group(run.status.as_database(), run.kind.as_database(), 1);
        }
        Ok(summary)
    }
}

#[async_trait]
impl BackgroundTaskWriteRepository for InMemoryBackgroundTaskRepository {
    async fn upsert_run(
        &self,
        mut run: UpsertBackgroundTaskRun,
    ) -> Result<StoredBackgroundTaskRun, DataLayerError> {
        run.sanitize_for_persistence();
        run.validate()?;
        let stored = run.into_stored();
        self.index
            .write()
            .expect("background task repository lock")
            .runs
            .insert(stored.id.clone(), stored.clone());
        Ok(stored)
    }

    async fn request_cancel(
        &self,
        run_id: &str,
        updated_at_unix_secs: u64,
    ) -> Result<bool, DataLayerError> {
        let mut guard = self.index.write().expect("background task repository lock");
        let Some(run) = guard.runs.get_mut(run_id) else {
            return Ok(false);
        };
        if run.cancel_requested
            || !matches!(
                run.status,
                BackgroundTaskStatus::Queued
                    | BackgroundTaskStatus::Running
                    | BackgroundTaskStatus::Retrying
            )
        {
            return Ok(false);
        }
        run.cancel_requested = true;
        run.updated_at_unix_secs = updated_at_unix_secs;
        Ok(true)
    }

    async fn upsert_event(
        &self,
        mut event: UpsertBackgroundTaskEvent,
    ) -> Result<StoredBackgroundTaskEvent, DataLayerError> {
        event.sanitize_for_persistence();
        event.validate()?;
        let stored = event.into_stored();
        let mut guard = self.index.write().expect("background task repository lock");
        let entries = guard
            .events_by_run
            .entry(stored.run_id.clone())
            .or_default();
        if let Some(position) = entries.iter().position(|value| value.id == stored.id) {
            entries[position] = stored.clone();
        } else {
            entries.push(stored.clone());
        }
        let mut seen = BTreeSet::new();
        entries.retain(|entry| seen.insert(entry.id.clone()));
        entries.sort_by(|left, right| {
            left.created_at_unix_secs
                .cmp(&right.created_at_unix_secs)
                .then_with(|| left.id.cmp(&right.id))
        });
        Ok(stored)
    }
}
