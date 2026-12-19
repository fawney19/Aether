use std::collections::BTreeSet;
use std::sync::RwLock;
use std::time::{SystemTime, UNIX_EPOCH};

use async_trait::async_trait;
use uuid::Uuid;

use crate::DataLayerError;
use aether_data_contracts::repository::announcements::{
    AnnouncementListQuery, AnnouncementReadRepository, AnnouncementStatus,
    AnnouncementWriteRepository, CreateAnnouncementRecord, StoredAnnouncement,
    StoredAnnouncementPage, StoredUserAnnouncement, StoredUserAnnouncementPage,
    UpdateAnnouncementRecord, UserAnnouncementListQuery,
};

#[derive(Debug, Default)]
pub struct InMemoryAnnouncementReadRepository {
    announcements: RwLock<Vec<StoredAnnouncement>>,
    announcement_reads: RwLock<BTreeSet<(String, String)>>,
}

impl InMemoryAnnouncementReadRepository {
    pub fn seed<I>(announcements: I) -> Self
    where
        I: IntoIterator<Item = StoredAnnouncement>,
    {
        Self::seed_with_reads(announcements, std::iter::empty::<(String, String)>())
    }

    pub fn seed_with_reads<I, J>(announcements: I, reads: J) -> Self
    where
        I: IntoIterator<Item = StoredAnnouncement>,
        J: IntoIterator<Item = (String, String)>,
    {
        Self {
            announcements: RwLock::new(announcements.into_iter().collect()),
            announcement_reads: RwLock::new(reads.into_iter().collect()),
        }
    }

    fn now_unix_secs() -> u64 {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs()
    }
}

#[async_trait]
impl AnnouncementReadRepository for InMemoryAnnouncementReadRepository {
    async fn find_by_id(
        &self,
        announcement_id: &str,
    ) -> Result<Option<StoredAnnouncement>, DataLayerError> {
        Ok(self
            .announcements
            .read()
            .expect("announcement repository lock")
            .iter()
            .find(|announcement| announcement.id == announcement_id)
            .cloned())
    }

    async fn list_announcements(
        &self,
        query: &AnnouncementListQuery,
    ) -> Result<StoredAnnouncementPage, DataLayerError> {
        let now_unix_secs = query.now_unix_secs.unwrap_or_else(Self::now_unix_secs);
        let announcements = self
            .announcements
            .read()
            .expect("announcement repository lock");

        let mut items: Vec<_> = announcements
            .iter()
            .filter(|announcement| {
                if !query.active_only {
                    return true;
                }
                announcement.is_active
                    && announcement
                        .start_time_unix_secs
                        .is_none_or(|value| value <= now_unix_secs)
                    && announcement
                        .end_time_unix_secs
                        .is_none_or(|value| value >= now_unix_secs)
            })
            .cloned()
            .collect();

        items.sort_by(|left, right| {
            right
                .is_pinned
                .cmp(&left.is_pinned)
                .then_with(|| right.priority.cmp(&left.priority))
                .then_with(|| right.created_at_unix_ms.cmp(&left.created_at_unix_ms))
                .then_with(|| left.id.cmp(&right.id))
        });

        let total = items.len() as u64;
        let items = items
            .into_iter()
            .skip(query.offset)
            .take(query.limit)
            .collect();

        Ok(StoredAnnouncementPage { items, total })
    }

    async fn list_user_announcements(
        &self,
        user_id: &str,
        query: &UserAnnouncementListQuery,
    ) -> Result<StoredUserAnnouncementPage, DataLayerError> {
        query.validate()?;
        let announcements = self
            .announcements
            .read()
            .expect("announcement repository lock");
        let reads = self
            .announcement_reads
            .read()
            .expect("announcement reads repository lock");
        let mut unread_count = 0;
        let mut items = announcements
            .iter()
            .filter_map(|announcement| {
                let published = announcement.is_active_at(query.now_unix_secs);
                if !published && (!query.include_unpublished || query.unread_only) {
                    return None;
                }
                let is_read = reads.contains(&(user_id.to_string(), announcement.id.clone()));
                if published && !is_read {
                    unread_count += 1;
                }
                (!query.unread_only || !is_read).then_some((announcement, is_read))
            })
            .collect::<Vec<_>>();
        items.sort_by(|(left, _), (right, _)| {
            right
                .is_pinned
                .cmp(&left.is_pinned)
                .then_with(|| right.priority.cmp(&left.priority))
                .then_with(|| right.created_at_unix_ms.cmp(&left.created_at_unix_ms))
                .then_with(|| left.id.cmp(&right.id))
        });
        let total = items.len() as u64;
        let items = items
            .into_iter()
            .skip(query.offset)
            .take(query.limit)
            .map(|(announcement, is_read)| StoredUserAnnouncement {
                announcement: announcement.clone(),
                is_read,
            })
            .collect();
        Ok(StoredUserAnnouncementPage {
            items,
            total,
            unread_count,
        })
    }

    async fn count_unread_active_announcements(
        &self,
        user_id: &str,
        now_unix_secs: u64,
    ) -> Result<u64, DataLayerError> {
        Ok(self
            .unread_announcement_status(user_id, now_unix_secs, 0)
            .await?
            .unread_count)
    }

    async fn unread_announcement_status(
        &self,
        user_id: &str,
        now_unix_secs: u64,
        limit: usize,
    ) -> Result<AnnouncementStatus, DataLayerError> {
        let announcements = self
            .announcements
            .read()
            .expect("announcement repository lock");
        let reads = self
            .announcement_reads
            .read()
            .expect("announcement reads repository lock");
        let mut unread_count = 0;
        let mut required = Vec::new();
        for item in announcements
            .iter()
            .filter(|a| a.is_active_at(now_unix_secs))
        {
            if reads.contains(&(user_id.to_owned(), item.id.clone())) {
                continue;
            }
            unread_count += 1;
            if limit > 0 && item.requires_ack {
                required.push(item);
            }
        }
        required.sort_unstable_by(|left, right| {
            right
                .is_pinned
                .cmp(&left.is_pinned)
                .then_with(|| right.priority.cmp(&left.priority))
                .then_with(|| right.created_at_unix_ms.cmp(&left.created_at_unix_ms))
                .then_with(|| left.id.cmp(&right.id))
        });
        Ok(AnnouncementStatus {
            unread_count,
            required: required.into_iter().take(limit).cloned().collect(),
        })
    }
}

#[async_trait]
impl AnnouncementWriteRepository for InMemoryAnnouncementReadRepository {
    async fn create_announcement(
        &self,
        record: CreateAnnouncementRecord,
    ) -> Result<StoredAnnouncement, DataLayerError> {
        record.validate()?;
        let now_unix_secs = Self::now_unix_secs();
        let announcement = StoredAnnouncement::new(
            Uuid::new_v4().to_string(),
            record.title,
            record.content,
            record.kind,
            record.priority,
            true,
            record.is_pinned,
            record.requires_ack,
            Some(record.author_id),
            None,
            record.start_time_unix_secs.map(|value| value as i64),
            record.end_time_unix_secs.map(|value| value as i64),
            now_unix_secs as i64,
            now_unix_secs as i64,
        )?;
        self.announcements
            .write()
            .expect("announcement repository lock")
            .push(announcement.clone());
        Ok(announcement)
    }

    async fn update_announcement(
        &self,
        record: UpdateAnnouncementRecord,
    ) -> Result<Option<StoredAnnouncement>, DataLayerError> {
        record.validate()?;
        let mut announcements = self
            .announcements
            .write()
            .expect("announcement repository lock");
        let Some(announcement) = announcements
            .iter_mut()
            .find(|announcement| announcement.id == record.announcement_id)
        else {
            return Ok(None);
        };

        if let Some(title) = record.title {
            announcement.title = title;
        }
        if let Some(content) = record.content {
            announcement.content = content;
        }
        if let Some(kind) = record.kind {
            announcement.kind = kind;
        }
        if let Some(priority) = record.priority {
            announcement.priority = priority;
        }
        if let Some(is_active) = record.is_active {
            announcement.is_active = is_active;
        }
        if let Some(is_pinned) = record.is_pinned {
            announcement.is_pinned = is_pinned;
        }
        if let Some(requires_ack) = record.requires_ack {
            announcement.requires_ack = requires_ack;
        }
        if let Some(start_time_unix_secs) = record.start_time_unix_secs {
            announcement.start_time_unix_secs = Some(start_time_unix_secs);
        }
        if let Some(end_time_unix_secs) = record.end_time_unix_secs {
            announcement.end_time_unix_secs = Some(end_time_unix_secs);
        }
        announcement.updated_at_unix_secs = Self::now_unix_secs();
        Ok(Some(announcement.clone()))
    }

    async fn delete_announcement(&self, announcement_id: &str) -> Result<bool, DataLayerError> {
        let mut announcements = self
            .announcements
            .write()
            .expect("announcement repository lock");
        let original_len = announcements.len();
        announcements.retain(|announcement| announcement.id != announcement_id);
        let deleted = announcements.len() != original_len;
        if deleted {
            self.announcement_reads
                .write()
                .expect("announcement reads repository lock")
                .retain(|(_, read_announcement_id)| read_announcement_id != announcement_id);
        }
        Ok(deleted)
    }

    async fn mark_active_announcements_read(
        &self,
        user_id: &str,
        now_unix_secs: u64,
    ) -> Result<u64, DataLayerError> {
        let announcements = self
            .announcements
            .read()
            .expect("announcement repository lock");
        let mut reads = self
            .announcement_reads
            .write()
            .expect("announcement reads repository lock");
        let mut added = 0;
        for item in announcements
            .iter()
            .filter(|a| a.is_active_at(now_unix_secs))
        {
            if reads.insert((user_id.to_owned(), item.id.clone())) {
                added += 1;
            }
        }
        Ok(added)
    }

    async fn mark_announcement_as_read(
        &self,
        user_id: &str,
        announcement_id: &str,
        _read_at_unix_secs: u64,
    ) -> Result<bool, DataLayerError> {
        let inserted = self
            .announcement_reads
            .write()
            .expect("announcement reads repository lock")
            .insert((user_id.to_string(), announcement_id.to_string()));
        Ok(inserted)
    }
}

#[cfg(test)]
mod tests {
    use super::InMemoryAnnouncementReadRepository;
    use crate::repository::announcements::{
        AnnouncementReadRepository, AnnouncementWriteRepository, CreateAnnouncementRecord,
        StoredAnnouncement, UpdateAnnouncementRecord, UserAnnouncementListQuery,
    };

    #[tokio::test]
    async fn personal_announcement_page_preserves_global_unread_and_visibility() {
        let now = 1_800_000_000;
        let announcements = [
            ("pinned", true, true, 0, None, None),
            ("normal-a", true, false, 20, Some(now), Some(now)),
            ("normal-b", true, false, 20, None, None),
            ("draft", false, false, 99, None, None),
            ("future", true, false, 99, Some(now + 1), None),
            ("expired", true, false, 99, None, Some(now - 1)),
        ]
        .into_iter()
        .map(|(id, active, pinned, priority, start, end)| {
            StoredAnnouncement::new(
                id.into(),
                id.into(),
                "content".into(),
                "info".into(),
                priority,
                active,
                pinned,
                false,
                None,
                None,
                start,
                end,
                now,
                now,
            )
            .unwrap()
        });
        let repository = InMemoryAnnouncementReadRepository::seed_with_reads(
            announcements,
            [("reader".into(), "pinned".into())],
        );
        let mut query = UserAnnouncementListQuery {
            include_unpublished: false,
            unread_only: false,
            offset: 0,
            limit: 1,
            now_unix_secs: now as u64,
        };
        let first = repository
            .list_user_announcements("reader", &query)
            .await
            .unwrap();
        assert_eq!((first.total, first.unread_count), (3, 2));
        assert_eq!(first.items[0].announcement.id, "pinned");
        assert!(first.items[0].is_read);
        let listing = repository
            .list_user_announcements(
                "reader",
                &UserAnnouncementListQuery {
                    include_unpublished: true,
                    limit: 10,
                    ..query.clone()
                },
            )
            .await
            .unwrap();
        assert_eq!((listing.total, listing.unread_count), (6, 2));
        assert!(listing.items.iter().any(|row| !row.announcement.is_active));
        query.unread_only = true;
        query.offset = 1;
        let second = repository
            .list_user_announcements("reader", &query)
            .await
            .unwrap();
        assert_eq!((second.total, second.unread_count), (2, 2));
        assert_eq!(second.items[0].announcement.id, "normal-b");
        assert!(!second.items[0].is_read);
        query.offset = i64::MAX as usize;
        let empty = repository
            .list_user_announcements("reader", &query)
            .await
            .unwrap();
        assert!(empty.items.is_empty());
        assert_eq!((empty.total, empty.unread_count), (2, 2));
        let other = repository
            .list_user_announcements("other", &query)
            .await
            .unwrap();
        assert_eq!((other.total, other.unread_count), (3, 3));
        repository
            .mark_announcement_as_read("reader", "normal-a", now as u64)
            .await
            .unwrap();
        query.offset = 0;
        let after_read = repository
            .list_user_announcements("reader", &query)
            .await
            .unwrap();
        assert_eq!((after_read.total, after_read.unread_count), (1, 1));
        let status = repository
            .unread_announcement_status("other", now as u64, 1)
            .await
            .unwrap();
        assert_eq!(status.unread_count, 3);
        assert!(status.required.len() <= 1);
        assert_eq!(
            repository
                .mark_active_announcements_read("reader", now as u64)
                .await
                .unwrap(),
            1
        );
        assert_eq!(
            repository
                .mark_active_announcements_read("reader", now as u64)
                .await
                .unwrap(),
            0
        );
        let cleared = repository
            .unread_announcement_status("reader", now as u64, 20)
            .await
            .unwrap();
        assert_eq!(cleared.unread_count, 0);
        assert!(cleared.required.is_empty());
        assert_eq!(
            repository
                .count_unread_active_announcements("other", now as u64)
                .await
                .unwrap(),
            3
        );
        query.limit = 101;
        assert!(repository
            .list_user_announcements("reader", &query)
            .await
            .is_err());
    }

    #[tokio::test]
    async fn reads_seeded_announcements() {
        let repository = InMemoryAnnouncementReadRepository::seed(vec![StoredAnnouncement::new(
            "announcement-1".to_string(),
            "系统维护".to_string(),
            "今天晚些时候维护".to_string(),
            "maintenance".to_string(),
            10,
            true,
            true,
            false,
            Some("admin-1".to_string()),
            Some("admin".to_string()),
            None,
            None,
            1_711_000_000,
            1_711_000_100,
        )
        .expect("announcement should build")]);

        let announcement = repository
            .find_by_id("announcement-1")
            .await
            .expect("announcement should load")
            .expect("announcement should exist");

        assert_eq!(announcement.title, "系统维护");
        assert_eq!(announcement.author_username.as_deref(), Some("admin"));
    }

    #[tokio::test]
    async fn mutates_seeded_announcements() {
        let repository = InMemoryAnnouncementReadRepository::seed(vec![]);

        let created = repository
            .create_announcement(CreateAnnouncementRecord {
                title: "系统维护".to_string(),
                content: "今天晚些时候维护".to_string(),
                kind: "maintenance".to_string(),
                priority: 10,
                is_pinned: true,
                requires_ack: false,
                author_id: "admin-1".to_string(),
                start_time_unix_secs: None,
                end_time_unix_secs: None,
            })
            .await
            .expect("create should succeed");
        assert_eq!(created.kind, "maintenance");

        let updated = repository
            .update_announcement(UpdateAnnouncementRecord {
                announcement_id: created.id.clone(),
                title: Some("系统升级".to_string()),
                content: None,
                kind: Some("important".to_string()),
                priority: Some(99),
                is_active: Some(false),
                is_pinned: Some(false),
                requires_ack: Some(true),
                start_time_unix_secs: None,
                end_time_unix_secs: None,
            })
            .await
            .expect("update should succeed")
            .expect("announcement should exist");
        assert_eq!(updated.title, "系统升级");
        assert_eq!(updated.kind, "important");
        assert!(!updated.is_active);

        let deleted = repository
            .delete_announcement(&created.id)
            .await
            .expect("delete should succeed");
        assert!(deleted);
    }

    #[tokio::test]
    async fn tracks_user_announcement_read_state() {
        let repository = InMemoryAnnouncementReadRepository::seed_with_reads(
            vec![
                StoredAnnouncement::new(
                    "announcement-1".to_string(),
                    "系统维护".to_string(),
                    "今天晚些时候维护".to_string(),
                    "maintenance".to_string(),
                    10,
                    true,
                    true,
                    false,
                    Some("admin-1".to_string()),
                    Some("admin".to_string()),
                    None,
                    None,
                    1_711_000_000,
                    1_711_000_100,
                )
                .expect("announcement should build"),
                StoredAnnouncement::new(
                    "announcement-2".to_string(),
                    "系统升级".to_string(),
                    "升级说明".to_string(),
                    "info".to_string(),
                    5,
                    true,
                    false,
                    false,
                    Some("admin-1".to_string()),
                    Some("admin".to_string()),
                    None,
                    None,
                    1_711_000_000,
                    1_711_000_100,
                )
                .expect("announcement should build"),
            ],
            [("user-1".to_string(), "announcement-1".to_string())],
        );

        let unread = repository
            .count_unread_active_announcements("user-1", 1_711_000_200)
            .await
            .expect("count should succeed");
        assert_eq!(unread, 1);

        let inserted = repository
            .mark_announcement_as_read("user-1", "announcement-2", 1_711_000_300)
            .await
            .expect("mark read should succeed");
        assert!(inserted);

        let unread = repository
            .count_unread_active_announcements("user-1", 1_711_000_200)
            .await
            .expect("count should succeed");
        assert_eq!(unread, 0);
    }
}
