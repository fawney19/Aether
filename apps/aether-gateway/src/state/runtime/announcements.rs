use crate::{AppState, GatewayError};
use aether_data_contracts::repository::announcements::AnnouncementStatus;

impl AppState {
    pub(crate) async fn list_user_announcements(
        &self,
        user_id: &str,
        query: &aether_data_runtime::repository::announcements::UserAnnouncementListQuery,
    ) -> Result<
        aether_data_runtime::repository::announcements::StoredUserAnnouncementPage,
        GatewayError,
    > {
        self.data
            .list_user_announcements(user_id, query)
            .await
            .map_err(|err| GatewayError::Internal(err.to_string()))
    }

    pub(crate) async fn list_announcements(
        &self,
        query: &aether_data_runtime::repository::announcements::AnnouncementListQuery,
    ) -> Result<aether_data_runtime::repository::announcements::StoredAnnouncementPage, GatewayError>
    {
        self.data
            .list_announcements(query)
            .await
            .map_err(|err| GatewayError::Internal(err.to_string()))
    }

    pub(crate) async fn find_announcement_by_id(
        &self,
        announcement_id: &str,
    ) -> Result<
        Option<aether_data_runtime::repository::announcements::StoredAnnouncement>,
        GatewayError,
    > {
        self.data
            .find_announcement_by_id(announcement_id)
            .await
            .map_err(|err| GatewayError::Internal(err.to_string()))
    }

    pub(crate) async fn count_unread_active_announcements(
        &self,
        user_id: &str,
        now_unix_secs: u64,
    ) -> Result<u64, GatewayError> {
        self.data
            .count_unread_active_announcements(user_id, now_unix_secs)
            .await
            .map_err(|err| GatewayError::Internal(err.to_string()))
    }

    pub(crate) async fn unread_announcement_status(
        &self,
        user_id: &str,
        now_unix_secs: u64,
        limit: usize,
    ) -> Result<AnnouncementStatus, GatewayError> {
        self.data
            .unread_announcement_status(user_id, now_unix_secs, limit)
            .await
            .map_err(|err| GatewayError::Internal(err.to_string()))
    }

    pub(crate) async fn mark_active_announcements_read(
        &self,
        user_id: &str,
        now_unix_secs: u64,
    ) -> Result<u64, GatewayError> {
        self.data
            .mark_active_announcements_read(user_id, now_unix_secs)
            .await
            .map_err(|err| GatewayError::Internal(err.to_string()))
    }

    pub(crate) async fn create_announcement(
        &self,
        record: aether_data_runtime::repository::announcements::CreateAnnouncementRecord,
    ) -> Result<
        Option<aether_data_runtime::repository::announcements::StoredAnnouncement>,
        GatewayError,
    > {
        self.data
            .create_announcement(record)
            .await
            .map_err(|err| GatewayError::Internal(err.to_string()))
    }

    pub(crate) async fn update_announcement(
        &self,
        record: aether_data_runtime::repository::announcements::UpdateAnnouncementRecord,
    ) -> Result<
        Option<aether_data_runtime::repository::announcements::StoredAnnouncement>,
        GatewayError,
    > {
        self.data
            .update_announcement(record)
            .await
            .map_err(|err| GatewayError::Internal(err.to_string()))
    }

    pub(crate) async fn delete_announcement(
        &self,
        announcement_id: &str,
    ) -> Result<bool, GatewayError> {
        self.data
            .delete_announcement(announcement_id)
            .await
            .map_err(|err| GatewayError::Internal(err.to_string()))
    }

    pub(crate) async fn mark_announcement_as_read(
        &self,
        user_id: &str,
        announcement_id: &str,
        read_at_unix_secs: u64,
    ) -> Result<bool, GatewayError> {
        self.data
            .mark_announcement_as_read(user_id, announcement_id, read_at_unix_secs)
            .await
            .map_err(|err| GatewayError::Internal(err.to_string()))
    }
}
