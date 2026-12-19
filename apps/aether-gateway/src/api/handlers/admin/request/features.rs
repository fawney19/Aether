use super::{AdminAppState, AdminCancelVideoTaskError};
use crate::GatewayError;

impl<'a> AdminAppState<'a> {
    pub(crate) async fn list_background_task_summaries(
        &self,
        query: &aether_data_contracts::repository::background_tasks::BackgroundTaskListQuery,
    ) -> Result<
        aether_data_contracts::repository::background_tasks::BackgroundTaskListPage,
        GatewayError,
    > {
        self.app.list_background_task_summaries(query).await
    }

    pub(crate) async fn find_background_task_run(
        &self,
        run_id: &str,
    ) -> Result<
        Option<aether_data_contracts::repository::background_tasks::StoredBackgroundTaskRun>,
        GatewayError,
    > {
        self.app.find_background_task_run(run_id).await
    }

    pub(crate) async fn list_background_task_events(
        &self,
        run_id: &str,
        offset: usize,
        limit: usize,
        include_payload: bool,
    ) -> Result<
        Vec<aether_data_contracts::repository::background_tasks::StoredBackgroundTaskEvent>,
        GatewayError,
    > {
        self.app
            .list_background_task_events(run_id, offset, limit, include_payload)
            .await
    }

    pub(crate) async fn summarize_background_task_runs(
        &self,
    ) -> Result<
        aether_data_contracts::repository::background_tasks::BackgroundTaskSummary,
        GatewayError,
    > {
        self.app.summarize_background_task_runs().await
    }

    pub(crate) async fn request_cancel_background_task_run(
        &self,
        run_id: &str,
        updated_at_unix_secs: u64,
    ) -> Result<bool, GatewayError> {
        self.app
            .request_cancel_background_task_run(run_id, updated_at_unix_secs)
            .await
    }

    pub(crate) async fn list_gemini_file_mappings(
        &self,
        query: &aether_data_runtime::repository::gemini_file_mappings::GeminiFileMappingListQuery,
    ) -> Result<
        aether_data_runtime::repository::gemini_file_mappings::StoredGeminiFileMappingListPage,
        GatewayError,
    > {
        self.app.list_gemini_file_mappings(query).await
    }

    pub(crate) async fn summarize_gemini_file_mappings(
        &self,
        now_unix_secs: u64,
    ) -> Result<
        aether_data_runtime::repository::gemini_file_mappings::GeminiFileMappingStats,
        GatewayError,
    > {
        self.app.summarize_gemini_file_mappings(now_unix_secs).await
    }

    pub(crate) async fn delete_gemini_file_mapping_by_id(
        &self,
        mapping_id: &str,
    ) -> Result<
        Option<aether_data_runtime::repository::gemini_file_mappings::StoredGeminiFileMapping>,
        GatewayError,
    > {
        self.app.delete_gemini_file_mapping_by_id(mapping_id).await
    }

    pub(crate) async fn delete_expired_gemini_file_mappings(
        &self,
        now_unix_secs: u64,
    ) -> Result<usize, GatewayError> {
        self.app
            .delete_expired_gemini_file_mappings(now_unix_secs)
            .await
    }

    pub(crate) async fn count_distinct_video_task_users(
        &self,
        filter: &aether_data_contracts::repository::video_tasks::VideoTaskQueryFilter,
    ) -> Result<u64, GatewayError> {
        self.app.count_distinct_video_task_users(filter).await
    }

    pub(crate) async fn read_video_task_page(
        &self,
        filter: &aether_data_contracts::repository::video_tasks::VideoTaskQueryFilter,
        page: usize,
        page_size: usize,
    ) -> Result<crate::background::async_task::VideoTaskPageResponse, GatewayError> {
        crate::background::async_task::read_video_task_page(self.app, filter, page, page_size).await
    }

    pub(crate) async fn read_video_task_page_summary(
        &self,
        filter: &aether_data_contracts::repository::video_tasks::VideoTaskQueryFilter,
        page: usize,
        page_size: usize,
    ) -> Result<crate::background::async_task::VideoTaskPageResponse, GatewayError> {
        crate::background::async_task::read_video_task_page_summary(
            self.app, filter, page, page_size,
        )
        .await
    }

    pub(crate) async fn read_video_task_stats(
        &self,
        filter: &aether_data_contracts::repository::video_tasks::VideoTaskQueryFilter,
        now_unix_secs: u64,
    ) -> Result<crate::background::async_task::VideoTaskStatsResponse, GatewayError> {
        crate::background::async_task::read_video_task_stats(self.app, filter, now_unix_secs).await
    }

    pub(crate) async fn cancel_video_task_record(
        &self,
        task_id: &str,
    ) -> Result<
        aether_data_contracts::repository::video_tasks::StoredVideoTask,
        AdminCancelVideoTaskError,
    > {
        crate::background::async_task::cancel_video_task_record(self.app, task_id)
            .await
            .map_err(|err| match err {
                crate::background::async_task::CancelVideoTaskError::NotFound => {
                    AdminCancelVideoTaskError::NotFound
                }
                crate::background::async_task::CancelVideoTaskError::InvalidStatus(status) => {
                    AdminCancelVideoTaskError::InvalidStatus(status)
                }
                crate::background::async_task::CancelVideoTaskError::Response(response) => {
                    AdminCancelVideoTaskError::Response(response)
                }
                crate::background::async_task::CancelVideoTaskError::Gateway(err) => {
                    AdminCancelVideoTaskError::Gateway(err)
                }
            })
    }

    pub(crate) async fn read_video_task_detail(
        &self,
        task_id: &str,
    ) -> Result<Option<aether_data_contracts::repository::video_tasks::StoredVideoTask>, GatewayError>
    {
        crate::background::async_task::read_video_task_detail(self.app, task_id).await
    }

    pub(crate) async fn video_task_video_source_from_task(
        &self,
        task: &aether_data_contracts::repository::video_tasks::StoredVideoTask,
    ) -> Result<Option<crate::background::async_task::VideoTaskVideoSource>, GatewayError> {
        crate::background::async_task::video_task_video_source_from_task(self.app, task).await
    }

    pub(crate) async fn build_video_task_video_response(
        &self,
        task_id: &str,
        source: crate::background::async_task::VideoTaskVideoSource,
    ) -> Result<axum::response::Response, GatewayError> {
        crate::background::async_task::build_video_task_video_response(self.app, task_id, source)
            .await
    }

    pub(crate) async fn store_local_gemini_file_mapping(
        &self,
        file_name: &str,
        key_id: &str,
        user_id: Option<&str>,
        display_name: Option<&str>,
        mime_type: Option<&str>,
    ) -> Result<(), GatewayError> {
        crate::execution::orchestration::store_local_gemini_file_mapping(
            self.app,
            file_name,
            key_id,
            user_id,
            display_name,
            mime_type,
        )
        .await
    }
}
