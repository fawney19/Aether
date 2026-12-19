mod memory;

#[allow(unused_imports)]
pub(crate) use aether_data_contracts::repository::background_tasks::{
    BackgroundTaskKind, BackgroundTaskListItem, BackgroundTaskListPage, BackgroundTaskListQuery,
    BackgroundTaskReadRepository, BackgroundTaskRepository, BackgroundTaskStatus,
    BackgroundTaskSummary, BackgroundTaskWriteRepository, StoredBackgroundTaskEvent,
    StoredBackgroundTaskRun, StoredBackgroundTaskRunPage, UpsertBackgroundTaskEvent,
    UpsertBackgroundTaskRun,
};

#[cfg(feature = "postgres")]
pub use aether_data_adapters_postgres::SqlxBackgroundTaskRepository;
pub use memory::InMemoryBackgroundTaskRepository;
