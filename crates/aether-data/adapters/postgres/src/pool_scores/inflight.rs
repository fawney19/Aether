//! Coalesce concurrent requests for identical ranked pages on one repository.
//! Results are never cached. The caller polling the SQL owns its registration.
//! If that caller is cancelled, a waiting request starts a fresh read.

use aether_data_contracts::repository::pool_scores::{
    ListRankedPoolMembersQuery, RankedPoolMember,
};
use aether_data_contracts::DataLayerError;
use std::collections::HashMap;
use std::future::Future;
use std::sync::Mutex;
use tokio::sync::watch;

type Page = Result<Vec<RankedPoolMember>, DataLayerError>;
type Pending = watch::Receiver<Option<Page>>;
const MAX_PENDING_PAGES: usize = 1024;

#[derive(Default, Debug)]
pub(super) struct RankedReads {
    pending: Mutex<HashMap<ListRankedPoolMembersQuery, Pending>>,
}

enum Registration<'a> {
    Leader(Leader<'a>, watch::Sender<Option<Page>>),
    Follower(Pending),
    Direct,
}

struct Leader<'a> {
    reads: &'a RankedReads,
    query: &'a ListRankedPoolMembersQuery,
}

impl Drop for Leader<'_> {
    fn drop(&mut self) {
        // The sender is also dropped if the SQL was cancelled, waking waiters.
        self.reads
            .pending
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(self.query);
    }
}

impl RankedReads {
    fn register<'a>(&'a self, query: &'a ListRankedPoolMembersQuery) -> Registration<'a> {
        let mut pending = self.pending.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(receiver) = pending.get(query) {
            return Registration::Follower(receiver.clone());
        }
        if pending.len() >= MAX_PENDING_PAGES {
            return Registration::Direct;
        }
        let (sender, receiver) = watch::channel(None);
        pending.insert(query.clone(), receiver);
        Registration::Leader(Leader { reads: self, query }, sender)
    }

    pub(super) async fn load(
        &self,
        query: &ListRankedPoolMembersQuery,
        fetch: impl Future<Output = Page>,
    ) -> Page {
        loop {
            match self.register(query) {
                Registration::Leader(leader, sender) => {
                    let result = fetch.await;
                    // Remove before publishing, without holding the lock while
                    // cloning the page or waking waiters.
                    drop(leader);
                    if sender.receiver_count() > 0 {
                        let _ = sender.send(Some(result.clone()));
                    }
                    return result;
                }
                Registration::Follower(mut receiver) => {
                    if receiver.changed().await.is_ok() {
                        if let Some(result) = receiver.borrow().as_ref() {
                            return result.clone();
                        }
                    }
                }
                Registration::Direct => return fetch.await,
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use futures_util::poll;
    use std::future::pending;
    use std::task::Poll;

    fn query() -> ListRankedPoolMembersQuery {
        ListRankedPoolMembersQuery {
            pool_kind: "provider_key_pool".into(),
            pool_id: "pool".into(),
            capability: "account".into(),
            scope_kind: "account".into(),
            scope_id: None,
            hard_states: Vec::new(),
            probe_statuses: None,
            offset: 0,
            limit: 64,
        }
    }

    fn row(id: &str) -> RankedPoolMember {
        RankedPoolMember {
            member_kind: "key".into(),
            member_id: id.into(),
            last_scheduled_at: None,
        }
    }

    #[tokio::test]
    async fn only_overlapping_identical_pages_share_the_result() {
        let reads = RankedReads::default();
        let q = query();
        let (tx, rx) = tokio::sync::oneshot::channel();
        let mut leader = Box::pin(reads.load(&q, async { rx.await.unwrap() }));
        assert!(poll!(&mut leader).is_pending());
        let mut follower = Box::pin(reads.load(&q, async { panic!("duplicate query") }));
        assert!(poll!(&mut follower).is_pending());
        for other in [
            ListRankedPoolMembersQuery {
                pool_id: "other".into(),
                ..q.clone()
            },
            ListRankedPoolMembersQuery {
                offset: 64,
                ..q.clone()
            },
            ListRankedPoolMembersQuery {
                scope_id: Some("other".into()),
                ..q.clone()
            },
        ] {
            let mut independent = Box::pin(reads.load(&other, async { Ok(vec![row("other")]) }));
            assert!(matches!(poll!(&mut independent), Poll::Ready(Ok(_))));
        }
        tx.send(Ok(vec![row("first")])).unwrap();
        assert_eq!(leader.await.unwrap(), [row("first")]);
        assert_eq!(
            reads
                .load(&q, async { Ok(vec![row("next")]) })
                .await
                .unwrap(),
            [row("next")]
        );
        assert_eq!(follower.await.unwrap(), [row("first")]);
        assert!(reads.pending.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn cancellation_hands_off_and_errors_do_not_remain_cached() {
        let reads = RankedReads::default();
        let q = query();
        let mut cancelled = Box::pin(reads.load(&q, pending()));
        assert!(poll!(&mut cancelled).is_pending());
        let mut retry = Box::pin(reads.load(&q, async {
            Err(DataLayerError::UnexpectedValue("unavailable".into()))
        }));
        assert!(poll!(&mut retry).is_pending());
        drop(cancelled);
        assert!(matches!(poll!(&mut retry), Poll::Ready(Err(_))));
        assert!(reads.pending.lock().unwrap().is_empty());
        assert!(reads
            .load(&q, async { Ok(vec![]) })
            .await
            .unwrap()
            .is_empty());
    }

    #[tokio::test]
    async fn distinct_page_overflow_never_grows_the_pending_map() {
        let reads = RankedReads::default();
        let pages = (0..MAX_PENDING_PAGES)
            .map(|offset| ListRankedPoolMembersQuery { offset, ..query() })
            .collect::<Vec<_>>();
        let queued = pages.iter().map(|q| reads.register(q)).collect::<Vec<_>>();
        let overflow = ListRankedPoolMembersQuery {
            offset: MAX_PENDING_PAGES,
            ..query()
        };
        assert!(matches!(reads.register(&overflow), Registration::Direct));
        assert!(matches!(
            reads.register(&pages[0]),
            Registration::Follower(_)
        ));
        assert_eq!(reads.pending.lock().unwrap().len(), MAX_PENDING_PAGES);
        drop(queued);
        assert!(reads.pending.lock().unwrap().is_empty());
    }
}
