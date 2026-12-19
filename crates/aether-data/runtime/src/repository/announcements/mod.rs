mod memory;

#[cfg(feature = "postgres")]
pub use aether_data_adapters_postgres::SqlxAnnouncementReadRepository;
pub use aether_data_contracts::repository::announcements::{
    AnnouncementListQuery, AnnouncementReadRepository, AnnouncementStatus,
    AnnouncementWriteRepository, CreateAnnouncementRecord, StoredAnnouncement,
    StoredAnnouncementPage, StoredUserAnnouncement, StoredUserAnnouncementPage,
    UpdateAnnouncementRecord, UserAnnouncementListQuery,
};
pub use memory::InMemoryAnnouncementReadRepository;
