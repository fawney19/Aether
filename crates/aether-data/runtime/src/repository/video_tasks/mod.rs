mod memory;

#[cfg(feature = "postgres")]
pub use aether_data_adapters_postgres::{SqlxVideoTaskReadRepository, SqlxVideoTaskRepository};
#[allow(unused_imports)]
pub(crate) use aether_data_contracts::repository::video_tasks::{
    StoredVideoTask, UpsertVideoTask, VideoTaskLookupKey, VideoTaskModelCount,
    VideoTaskQueryFilter, VideoTaskReadRepository, VideoTaskRepository, VideoTaskStatus,
    VideoTaskStatusCount, VideoTaskWriteRepository,
};
pub use memory::InMemoryVideoTaskRepository;
