mod pool;

use aether_data_contracts::repository::candidate_selection::provider_model_mapping_api_format_covers;
use async_trait::async_trait;

use super::{
    MinimalCandidateSelectionReadRepository, StoredApiFormatCandidateRowsQuery,
    StoredMinimalCandidateSelectionRow, StoredPoolKeyCandidateOrder,
    StoredPoolKeyCandidateRowsByKeyIdsQuery, StoredPoolKeyCandidateRowsQuery,
    StoredRequestedModelCandidateRowsQuery,
};
use crate::DataLayerError;

#[derive(Debug, Default)]
pub struct InMemoryMinimalCandidateSelectionReadRepository {
    rows: Vec<StoredMinimalCandidateSelectionRow>,
    pool: pool::PoolIndex,
}

impl InMemoryMinimalCandidateSelectionReadRepository {
    pub fn seed<I>(rows: I) -> Self
    where
        I: IntoIterator<Item = StoredMinimalCandidateSelectionRow>,
    {
        let rows = rows.into_iter().collect::<Vec<_>>();
        let pool = pool::PoolIndex::build(&rows);
        Self { rows, pool }
    }
}

#[async_trait]
impl MinimalCandidateSelectionReadRepository for InMemoryMinimalCandidateSelectionReadRepository {
    async fn list_for_exact_api_format(
        &self,
        api_format: &str,
    ) -> Result<Vec<StoredMinimalCandidateSelectionRow>, DataLayerError> {
        let api_format = api_format.trim();
        let mut rows = self
            .rows
            .iter()
            .filter(|row| row_active(row) && eligible_for_format(row, api_format))
            .cloned()
            .collect::<Vec<_>>();
        rows.sort_by(|left, right| {
            left.provider_priority
                .cmp(&right.provider_priority)
                .then(left.key_internal_priority.cmp(&right.key_internal_priority))
                .then(left.provider_id.cmp(&right.provider_id))
                .then(left.endpoint_id.cmp(&right.endpoint_id))
                .then(left.key_id.cmp(&right.key_id))
                .then(left.model_id.cmp(&right.model_id))
        });
        Ok(rows)
    }

    async fn list_for_exact_api_format_page(
        &self,
        query: &StoredApiFormatCandidateRowsQuery,
    ) -> Result<Vec<StoredMinimalCandidateSelectionRow>, DataLayerError> {
        Ok(self
            .list_for_exact_api_format(&query.api_format)
            .await?
            .into_iter()
            .skip(query.offset as usize)
            .take(query.limit as usize)
            .collect())
    }

    async fn list_for_exact_api_format_and_global_model(
        &self,
        api_format: &str,
        global_model_name: &str,
    ) -> Result<Vec<StoredMinimalCandidateSelectionRow>, DataLayerError> {
        let rows = self.list_for_exact_api_format(api_format).await?;
        Ok(rows
            .into_iter()
            .filter(|row| row.global_model_name == global_model_name)
            .collect())
    }

    async fn list_for_exact_api_format_and_requested_model(
        &self,
        api_format: &str,
        requested_model_name: &str,
    ) -> Result<Vec<StoredMinimalCandidateSelectionRow>, DataLayerError> {
        self.list_for_exact_api_format_and_requested_model_page(
            &StoredRequestedModelCandidateRowsQuery {
                api_format: api_format.to_string(),
                requested_model_name: requested_model_name.to_string(),
                offset: 0,
                limit: u32::MAX,
            },
        )
        .await
    }

    async fn list_for_exact_api_format_and_requested_model_page(
        &self,
        query: &StoredRequestedModelCandidateRowsQuery,
    ) -> Result<Vec<StoredMinimalCandidateSelectionRow>, DataLayerError> {
        let rows = self.list_for_exact_api_format(&query.api_format).await?;
        let mut rows = rows
            .into_iter()
            .filter(|row| {
                row_matches_requested_model(row, &query.requested_model_name, &query.api_format)
            })
            .collect::<Vec<_>>();
        rows.sort_by(|left, right| {
            left.global_model_name
                .cmp(&right.global_model_name)
                .then(left.provider_priority.cmp(&right.provider_priority))
                .then(left.key_internal_priority.cmp(&right.key_internal_priority))
                .then(left.provider_id.cmp(&right.provider_id))
                .then(left.endpoint_id.cmp(&right.endpoint_id))
                .then(left.key_id.cmp(&right.key_id))
                .then(left.model_id.cmp(&right.model_id))
        });
        Ok(rows
            .into_iter()
            .skip(query.offset as usize)
            .take(query.limit as usize)
            .collect())
    }

    async fn list_pool_key_rows_for_group(
        &self,
        query: &StoredPoolKeyCandidateRowsQuery,
    ) -> Result<Vec<StoredMinimalCandidateSelectionRow>, DataLayerError> {
        Ok(self.pool.page(&self.rows, query))
    }

    async fn list_pool_key_rows_for_group_key_ids(
        &self,
        query: &StoredPoolKeyCandidateRowsByKeyIdsQuery,
    ) -> Result<Vec<StoredMinimalCandidateSelectionRow>, DataLayerError> {
        Ok(self.pool.by_ids(&self.rows, query))
    }
}

fn row_active(row: &StoredMinimalCandidateSelectionRow) -> bool {
    row.provider_is_active
        && row.endpoint_is_active
        && row.key_is_active
        && row.model_is_active
        && row.model_is_available
}

fn eligible_for_format(row: &StoredMinimalCandidateSelectionRow, api_format: &str) -> bool {
    api_format_matches(&row.endpoint_api_format, api_format)
        && row.key_supports_api_format(api_format)
        && key_auth_channel_matches(row, api_format)
}

fn normalize_api_format(value: &str) -> String {
    aether_ai_metadata::normalize_api_format_alias(value)
}

fn api_format_matches(left: &str, right: &str) -> bool {
    aether_ai_metadata::api_format_alias_matches(left, right)
}

fn row_matches_requested_model(
    row: &StoredMinimalCandidateSelectionRow,
    requested_model_name: &str,
    api_format: &str,
) -> bool {
    (row_has_available_provider_model(row, api_format)
        && row.global_model_name == requested_model_name)
        || (row_default_provider_model_name_available(row, api_format)
            && row.model_provider_model_name == requested_model_name)
        || row
            .model_provider_model_mappings
            .as_ref()
            .is_some_and(|mappings| {
                mappings.iter().any(|mapping| {
                    mapping.api_formats.as_ref().is_none_or(|formats| {
                        formats.iter().any(|value| {
                            provider_model_mapping_api_format_covers(
                                &row.provider_type,
                                value,
                                api_format,
                            )
                        })
                    }) && mapping.endpoint_ids.as_ref().is_none_or(|endpoint_ids| {
                        endpoint_ids
                            .iter()
                            .any(|endpoint_id| endpoint_id == &row.endpoint_id)
                    }) && mapping.name == requested_model_name
                })
            })
}

fn row_has_available_provider_model(
    row: &StoredMinimalCandidateSelectionRow,
    api_format: &str,
) -> bool {
    row_mapping_matches_scope(row, api_format)
        || row_default_provider_model_name_available(row, api_format)
}

fn row_default_provider_model_name_available(
    row: &StoredMinimalCandidateSelectionRow,
    api_format: &str,
) -> bool {
    let Some(mappings) = row.model_provider_model_mappings.as_ref() else {
        return true;
    };
    let mut has_explicit_default_mapping = false;
    for mapping in mappings {
        if mapping.name != row.model_provider_model_name {
            continue;
        }
        has_explicit_default_mapping = true;
        if mapping_scope_matches(mapping, row, api_format) {
            return true;
        }
    }
    if has_explicit_default_mapping {
        return false;
    }
    // 与调度核心保持一致：映射一旦限定了端点或 API 格式范围，
    // 默认模型名就只在范围内可用；范围之外整行不再匹配。
    row_mapping_matches_scope(row, api_format)
}

fn row_mapping_matches_scope(row: &StoredMinimalCandidateSelectionRow, api_format: &str) -> bool {
    row.model_provider_model_mappings
        .as_ref()
        .is_some_and(|mappings| {
            mappings
                .iter()
                .any(|mapping| mapping_scope_matches(mapping, row, api_format))
        })
}

fn mapping_scope_matches(
    mapping: &super::StoredProviderModelMapping,
    row: &StoredMinimalCandidateSelectionRow,
    api_format: &str,
) -> bool {
    mapping.api_formats.as_ref().is_none_or(|formats| {
        formats.iter().any(|value| {
            provider_model_mapping_api_format_covers(&row.provider_type, value, api_format)
        })
    }) && mapping.endpoint_ids.as_ref().is_none_or(|endpoint_ids| {
        endpoint_ids
            .iter()
            .any(|endpoint_id| endpoint_id == &row.endpoint_id)
    })
}

fn key_auth_channel_matches(row: &StoredMinimalCandidateSelectionRow, api_format: &str) -> bool {
    let provider_type = row.provider_type.trim().to_ascii_lowercase();
    let auth_type = row.key_auth_type.trim().to_ascii_lowercase();
    let api_format = normalize_api_format(api_format);
    match provider_type.as_str() {
        "codex" => {
            auth_type == "oauth"
                && matches!(
                    api_format.as_str(),
                    "openai:responses"
                        | "openai:responses:compact"
                        | "openai:search"
                        | "openai:image"
                        | "codex:live"
                )
        }
        "chatgpt_web" => {
            matches!(auth_type.as_str(), "oauth" | "bearer") && api_format == "openai:image"
        }
        "claude_code" => auth_type == "oauth" && api_format == "claude:messages",
        "kiro" => {
            matches!(auth_type.as_str(), "oauth" | "bearer") && api_format == "claude:messages"
        }
        "gemini_cli" | "antigravity" => {
            auth_type == "oauth" && api_format == "gemini:generate_content"
        }
        "grok" => {
            auth_type == "oauth"
                && matches!(
                    api_format.as_str(),
                    "openai:chat" | "openai:responses" | "claude:messages" | "openai:image"
                )
        }
        "xai" => {
            matches!(auth_type.as_str(), "oauth" | "bearer" | "api_key")
                && matches!(
                    api_format.as_str(),
                    "openai:responses"
                        | "openai:responses:compact"
                        | "openai:image"
                        | "openai:video"
                )
        }
        "windsurf" => {
            matches!(auth_type.as_str(), "oauth" | "api_key" | "bearer")
                && api_format == "openai:chat"
        }
        "vertex_ai" => {
            matches!(
                auth_type.as_str(),
                "api_key" | "service_account" | "vertex_ai"
            ) && matches!(
                api_format.as_str(),
                "gemini:generate_content" | "gemini:embedding"
            )
        }
        _ => auth_type != "oauth",
    }
}

#[cfg(test)]
mod tests {
    use super::InMemoryMinimalCandidateSelectionReadRepository;
    use crate::repository::candidate_selection::{
        MinimalCandidateSelectionReadRepository, StoredApiFormatCandidateRowsQuery,
        StoredMinimalCandidateSelectionRow, StoredPoolKeyCandidateOrder,
        StoredPoolKeyCandidateRowsQuery, StoredProviderModelMapping,
        StoredRequestedModelCandidateRowsQuery,
    };

    fn sample_row(
        provider_id: &str,
        api_format: &str,
        global_model_name: &str,
        provider_priority: i32,
    ) -> StoredMinimalCandidateSelectionRow {
        StoredMinimalCandidateSelectionRow {
            provider_id: provider_id.to_string(),
            provider_name: provider_id.to_string(),
            provider_type: "custom".to_string(),
            provider_priority,
            provider_is_active: true,
            endpoint_id: format!("endpoint-{provider_id}"),
            endpoint_api_format: api_format.to_string(),
            endpoint_api_family: Some("openai".to_string()),
            endpoint_kind: Some("chat".to_string()),
            endpoint_is_active: true,
            key_id: format!("key-{provider_id}"),
            key_name: "prod".to_string(),
            key_auth_type: "api_key".to_string(),
            key_is_active: true,
            key_api_formats: Some(vec![api_format.to_string()]),
            key_allowed_models: None,
            key_capabilities: None,
            key_internal_priority: 50,
            key_global_priority_by_format: None,
            model_id: format!("model-{provider_id}"),
            global_model_id: "global-model-1".to_string(),
            global_model_name: global_model_name.to_string(),
            global_model_mappings: None,
            global_model_supports_streaming: Some(true),
            model_provider_model_name: global_model_name.to_string(),
            model_provider_model_mappings: None,
            model_supports_streaming: None,
            model_is_active: true,
            model_is_available: true,
        }
    }

    #[tokio::test]
    async fn filters_by_exact_api_format_and_global_model() {
        let repository = InMemoryMinimalCandidateSelectionReadRepository::seed(vec![
            sample_row("provider-2", "openai:chat", "gpt-4.1", 20),
            sample_row("provider-1", "openai:chat", "gpt-4.1", 10),
            sample_row("provider-3", "openai:responses", "gpt-4.1", 5),
            sample_row("provider-4", "openai:chat", "gpt-4.1-mini", 1),
        ]);

        let rows = repository
            .list_for_exact_api_format_and_global_model("openai:chat", "gpt-4.1")
            .await
            .expect("list should succeed");

        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].provider_id, "provider-1");
        assert_eq!(rows[1].provider_id, "provider-2");
    }

    #[tokio::test]
    async fn filters_by_exact_api_format_and_requested_model_aliases() {
        let mut mapped = sample_row("provider-1", "openai:chat", "gpt-4.1", 10);
        mapped.model_provider_model_name = "provider-gpt-4.1".to_string();
        mapped.model_provider_model_mappings = Some(vec![StoredProviderModelMapping {
            name: "alias-gpt-4.1".to_string(),
            priority: 0,
            api_formats: Some(vec!["openai:chat".to_string()]),
            endpoint_ids: None,
            operations: None,
        }]);
        let repository = InMemoryMinimalCandidateSelectionReadRepository::seed(vec![
            mapped,
            sample_row("provider-2", "openai:chat", "gpt-4.1-mini", 20),
        ]);

        let rows = repository
            .list_for_exact_api_format_and_requested_model("openai:chat", "alias-gpt-4.1")
            .await
            .expect("list should succeed");

        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].provider_id, "provider-1");
    }

    #[tokio::test]
    async fn search_uses_responses_key_and_model_permissions_with_exact_endpoint_identity() {
        let mut search = sample_row(
            "provider-search",
            "openai:search",
            "global-search-model",
            10,
        );
        search.provider_type = "codex".to_string();
        search.key_auth_type = "oauth".to_string();
        search.key_api_formats = Some(vec!["openai:responses".to_string()]);
        search.model_provider_model_name = "upstream-search-model".to_string();
        search.model_provider_model_mappings = Some(vec![StoredProviderModelMapping {
            name: "gpt-5.6-sol".to_string(),
            priority: 0,
            api_formats: Some(vec!["openai:responses".to_string()]),
            endpoint_ids: None,
            operations: None,
        }]);

        let mut responses = search.clone();
        responses.provider_id = "provider-responses".to_string();
        responses.endpoint_id = "endpoint-responses".to_string();
        responses.endpoint_api_format = "openai:responses".to_string();
        responses.key_id = "key-responses".to_string();
        responses.model_id = "model-responses".to_string();

        let repository =
            InMemoryMinimalCandidateSelectionReadRepository::seed(vec![responses, search]);
        let rows = repository
            .list_for_exact_api_format_and_requested_model("openai:search", "gpt-5.6-sol")
            .await
            .expect("Search candidate should load");

        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].endpoint_api_format, "openai:search");
        assert_eq!(
            rows[0].key_api_formats,
            Some(vec!["openai:responses".to_string()])
        );
    }

    #[tokio::test]
    async fn codex_live_accepts_oauth_keys_without_accepting_api_keys() {
        let mut oauth = sample_row("codex-live-oauth", "codex:live", "gpt-live", 10);
        oauth.provider_type = "codex".to_string();
        oauth.key_auth_type = "oauth".to_string();

        let mut api_key = oauth.clone();
        api_key.provider_id = "codex-live-api-key".to_string();
        api_key.endpoint_id = "endpoint-codex-live-api-key".to_string();
        api_key.key_id = "key-codex-live-api-key".to_string();
        api_key.model_id = "model-codex-live-api-key".to_string();
        api_key.key_auth_type = "api_key".to_string();
        api_key.provider_priority = 20;

        let repository =
            InMemoryMinimalCandidateSelectionReadRepository::seed(vec![api_key, oauth]);
        let rows = repository
            .list_for_exact_api_format_and_requested_model("codex:live", "gpt-live")
            .await
            .expect("Codex Live candidate should load");

        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].provider_id, "codex-live-oauth");
        assert_eq!(rows[0].key_auth_type, "oauth");
    }

    #[tokio::test]
    async fn codex_live_reuses_only_codex_legacy_responses_model_mappings() {
        let legacy_row = |provider_id: &str, provider_type: &str, auth_type: &str| {
            let mut row = sample_row(
                provider_id,
                "codex:live",
                &format!("global-{provider_id}"),
                10,
            );
            row.provider_type = provider_type.to_string();
            row.key_auth_type = auth_type.to_string();
            row.key_api_formats = Some(vec!["codex:live".to_string()]);
            row.model_provider_model_name = format!("upstream-{provider_id}");
            row.model_provider_model_mappings = Some(vec![StoredProviderModelMapping {
                name: "legacy-live-alias".to_string(),
                priority: 1,
                api_formats: Some(vec!["openai:responses".to_string()]),
                endpoint_ids: None,
                operations: None,
            }]);
            row
        };
        let repository = InMemoryMinimalCandidateSelectionReadRepository::seed(vec![
            legacy_row("codex-provider", "codex", "oauth"),
            legacy_row("openai-provider", "openai", "api_key"),
            legacy_row("custom-provider", "custom", "api_key"),
        ]);

        let rows = repository
            .list_for_exact_api_format_and_requested_model("codex:live", "legacy-live-alias")
            .await
            .expect("legacy Codex Live mapping should resolve");

        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].provider_id, "codex-provider");
        assert_eq!(rows[0].provider_type, "codex");
    }

    #[tokio::test]
    async fn includes_grok_oauth_rows_for_chat_models() {
        let mut row = sample_row(
            "provider-grok",
            "openai:chat",
            "grok-4.20-0309-non-reasoning",
            10,
        );
        row.provider_type = "grok".to_string();
        row.provider_name = "grok".to_string();
        row.key_auth_type = "oauth".to_string();
        row.key_api_formats = Some(vec![
            "openai:chat".to_string(),
            "openai:responses".to_string(),
            "claude:messages".to_string(),
            "openai:image".to_string(),
        ]);
        let repository = InMemoryMinimalCandidateSelectionReadRepository::seed(vec![row]);

        let rows = repository
            .list_for_exact_api_format("openai:chat")
            .await
            .expect("list should succeed");

        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].provider_type, "grok");
        assert_eq!(rows[0].global_model_name, "grok-4.20-0309-non-reasoning");
    }

    #[tokio::test]
    async fn includes_xai_oauth_rows_for_responses_models() {
        let mut row = sample_row("provider-xai", "openai:responses", "grok-4", 10);
        row.provider_type = "xai".to_string();
        row.provider_name = "xai".to_string();
        row.key_auth_type = "oauth".to_string();
        row.key_api_formats = Some(vec![
            "openai:responses".to_string(),
            "openai:responses:compact".to_string(),
        ]);
        let repository = InMemoryMinimalCandidateSelectionReadRepository::seed(vec![row]);

        let rows = repository
            .list_for_exact_api_format("openai:responses")
            .await
            .expect("list should succeed");

        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].provider_type, "xai");
        assert_eq!(rows[0].global_model_name, "grok-4");
    }

    #[tokio::test]
    async fn includes_xai_oauth_rows_for_image_and_video_models() {
        let mut image = sample_row("provider-xai", "openai:image", "grok-imagine-image", 10);
        image.provider_type = "xai".to_string();
        image.provider_name = "xai".to_string();
        image.key_auth_type = "oauth".to_string();
        image.key_api_formats = Some(vec!["openai:image".to_string(), "openai:video".to_string()]);

        let mut video = image.clone();
        video.endpoint_id = "endpoint-video".to_string();
        video.endpoint_api_format = "openai:video".to_string();
        video.global_model_name = "grok-imagine-video".to_string();
        video.model_provider_model_name = "grok-imagine-video".to_string();

        let repository = InMemoryMinimalCandidateSelectionReadRepository::seed(vec![image, video]);

        let image_rows = repository
            .list_for_exact_api_format("openai:image")
            .await
            .expect("list should succeed");
        assert_eq!(image_rows.len(), 1);
        assert_eq!(image_rows[0].global_model_name, "grok-imagine-image");

        let video_rows = repository
            .list_for_exact_api_format("openai:video")
            .await
            .expect("list should succeed");
        assert_eq!(video_rows.len(), 1);
        assert_eq!(video_rows[0].global_model_name, "grok-imagine-video");
    }

    #[tokio::test]
    async fn requested_model_filter_respects_endpoint_scoped_default_mapping() {
        let mut selected = sample_row("provider-1", "openai:chat", "deepseek-v4-pro", 10);
        selected.endpoint_id = "endpoint-openai".to_string();
        selected.model_provider_model_name = "deepseek-v4-pro".to_string();
        selected.model_provider_model_mappings = Some(vec![StoredProviderModelMapping {
            name: "deepseek-v4-pro".to_string(),
            priority: 1,
            api_formats: None,
            endpoint_ids: Some(vec!["endpoint-openai".to_string()]),
            operations: None,
        }]);

        let mut scoped_out = selected.clone();
        scoped_out.provider_id = "provider-2".to_string();
        scoped_out.endpoint_id = "endpoint-claude".to_string();
        scoped_out.endpoint_api_format = "claude:messages".to_string();
        scoped_out.key_id = "key-provider-2".to_string();
        scoped_out.key_api_formats = Some(vec!["claude:messages".to_string()]);

        let repository =
            InMemoryMinimalCandidateSelectionReadRepository::seed(vec![scoped_out, selected]);

        let rows = repository
            .list_for_exact_api_format_and_requested_model("claude:messages", "deepseek-v4-pro")
            .await
            .expect("list should succeed");
        assert!(rows.is_empty());

        let rows = repository
            .list_for_exact_api_format_and_requested_model("openai:chat", "deepseek-v4-pro")
            .await
            .expect("list should succeed");
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].endpoint_id, "endpoint-openai");
    }

    #[tokio::test]
    async fn requested_model_filter_confines_rows_to_mapping_endpoint_scope() {
        // 场景：映射只把上游名绑定到 openai:chat 端点；
        // 其他端点（claude:messages）不应回退到默认名，整行不可匹配。
        let mut selected = sample_row("provider-1", "openai:chat", "deepseek-flash", 10);
        selected.endpoint_id = "endpoint-chat".to_string();
        selected.model_provider_model_name = "deepseek-flash".to_string();
        selected.model_provider_model_mappings = Some(vec![StoredProviderModelMapping {
            name: "gpt-6-luna".to_string(),
            priority: 1,
            api_formats: None,
            endpoint_ids: Some(vec!["endpoint-chat".to_string()]),
            operations: None,
        }]);

        let mut scoped_out = selected.clone();
        scoped_out.provider_id = "provider-2".to_string();
        scoped_out.endpoint_id = "endpoint-claude".to_string();
        scoped_out.endpoint_api_format = "claude:messages".to_string();
        scoped_out.key_id = "key-provider-2".to_string();
        scoped_out.key_api_formats = Some(vec!["claude:messages".to_string()]);

        let repository =
            InMemoryMinimalCandidateSelectionReadRepository::seed(vec![scoped_out, selected]);

        let rows = repository
            .list_for_exact_api_format_and_requested_model("claude:messages", "deepseek-flash")
            .await
            .expect("list should succeed");
        assert!(rows.is_empty());

        let rows = repository
            .list_for_exact_api_format_and_requested_model("openai:chat", "deepseek-flash")
            .await
            .expect("list should succeed");
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].endpoint_id, "endpoint-chat");
    }

    #[tokio::test]
    async fn requested_model_page_returns_requested_slice_only() {
        let mut rows = Vec::new();
        for index in 0..5 {
            let mut row = sample_row(&format!("provider-{index}"), "openai:chat", "gpt-5", index);
            row.key_internal_priority = index;
            rows.push(row);
        }
        let repository = InMemoryMinimalCandidateSelectionReadRepository::seed(rows);

        let page = repository
            .list_for_exact_api_format_and_requested_model_page(
                &StoredRequestedModelCandidateRowsQuery {
                    api_format: "openai:chat".to_string(),
                    requested_model_name: "gpt-5".to_string(),
                    offset: 2,
                    limit: 2,
                },
            )
            .await
            .expect("page should load");

        assert_eq!(
            page.iter()
                .map(|row| row.provider_id.as_str())
                .collect::<Vec<_>>(),
            vec!["provider-2", "provider-3"]
        );
    }

    #[tokio::test]
    async fn allows_chatgpt_web_oauth_and_bearer_for_openai_image_only() {
        let mut oauth = sample_row("chatgpt-web-oauth", "openai:image", "gpt-image-2", 10);
        oauth.provider_type = "chatgpt_web".to_string();
        oauth.key_auth_type = "oauth".to_string();
        let mut bearer = sample_row("chatgpt-web-bearer", "openai:image", "gpt-image-2", 20);
        bearer.provider_type = "chatgpt_web".to_string();
        bearer.key_auth_type = "bearer".to_string();
        let mut api_key = sample_row("chatgpt-web-api-key", "openai:image", "gpt-image-2", 30);
        api_key.provider_type = "chatgpt_web".to_string();
        api_key.key_auth_type = "api_key".to_string();
        let mut responses = sample_row("chatgpt-web-responses", "openai:responses", "gpt-5", 40);
        responses.provider_type = "chatgpt_web".to_string();
        responses.key_auth_type = "oauth".to_string();

        let repository = InMemoryMinimalCandidateSelectionReadRepository::seed(vec![
            oauth, bearer, api_key, responses,
        ]);

        let rows = repository
            .list_for_exact_api_format_and_requested_model("openai:image", "gpt-image-2")
            .await
            .expect("list should succeed");

        assert_eq!(
            rows.iter()
                .map(|row| row.provider_id.as_str())
                .collect::<Vec<_>>(),
            vec!["chatgpt-web-oauth", "chatgpt-web-bearer"]
        );
    }

    #[tokio::test]
    async fn allows_windsurf_managed_keys_for_openai_chat_only() {
        let mut oauth = sample_row("windsurf-oauth", "openai:chat", "gpt-5", 10);
        oauth.provider_type = "windsurf".to_string();
        oauth.key_auth_type = "oauth".to_string();
        let mut api_key = sample_row("windsurf-api-key", "openai:chat", "gpt-5", 20);
        api_key.provider_type = "windsurf".to_string();
        api_key.key_auth_type = "api_key".to_string();
        let mut responses = sample_row("windsurf-responses", "openai:responses", "gpt-5", 30);
        responses.provider_type = "windsurf".to_string();
        responses.key_auth_type = "oauth".to_string();

        let repository =
            InMemoryMinimalCandidateSelectionReadRepository::seed(vec![oauth, api_key, responses]);

        let rows = repository
            .list_for_exact_api_format_and_requested_model("openai:chat", "gpt-5")
            .await
            .expect("list should succeed");

        assert_eq!(
            rows.iter()
                .map(|row| row.provider_id.as_str())
                .collect::<Vec<_>>(),
            vec!["windsurf-oauth", "windsurf-api-key"]
        );
    }

    #[tokio::test]
    async fn vertex_auth_matrix_rejects_claude_and_keeps_gemini_candidates() {
        let mut candidates = Vec::new();
        for auth_type in ["api_key", "service_account", "vertex_ai"] {
            for api_format in [
                "claude:messages",
                "gemini:generate_content",
                "gemini:embedding",
            ] {
                let provider_id = format!(
                    "vertex-{}-{}",
                    auth_type,
                    api_format.replace([':', '_'], "-")
                );
                let mut row = sample_row(&provider_id, api_format, "vertex-model", 10);
                row.provider_type = "vertex_ai".to_string();
                row.key_auth_type = auth_type.to_string();
                candidates.push(row);
            }
        }
        let repository = InMemoryMinimalCandidateSelectionReadRepository::seed(candidates);

        let claude_rows = repository
            .list_for_exact_api_format("claude:messages")
            .await
            .expect("list should succeed");
        assert!(claude_rows.is_empty());

        for api_format in ["gemini:generate_content", "gemini:embedding"] {
            let rows = repository
                .list_for_exact_api_format(api_format)
                .await
                .expect("list should succeed");
            let mut auth_types = rows
                .into_iter()
                .map(|row| row.key_auth_type)
                .collect::<Vec<_>>();
            auth_types.sort();
            assert_eq!(auth_types, ["api_key", "service_account", "vertex_ai"]);
        }
    }

    #[tokio::test]
    async fn filters_by_exact_api_format_only() {
        let repository = InMemoryMinimalCandidateSelectionReadRepository::seed(vec![
            sample_row("provider-2", "openai:chat", "gpt-4.1", 20),
            sample_row("provider-1", "openai:chat", "gpt-4.1-mini", 10),
            sample_row("provider-3", "openai:responses", "gpt-4.1", 5),
        ]);

        let rows = repository
            .list_for_exact_api_format("openai:chat")
            .await
            .expect("list should succeed");

        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].provider_id, "provider-1");
        assert_eq!(rows[1].provider_id, "provider-2");
    }

    #[tokio::test]
    async fn lists_exact_api_format_in_stable_pages() {
        let repository = InMemoryMinimalCandidateSelectionReadRepository::seed(vec![
            sample_row("provider-3", "openai:chat", "gpt-4.1", 30),
            sample_row("provider-1", "openai:chat", "gpt-4.1", 10),
            sample_row("provider-2", "openai:chat", "gpt-4.1", 20),
        ]);

        let page = repository
            .list_for_exact_api_format_page(&StoredApiFormatCandidateRowsQuery {
                api_format: "openai:chat".to_string(),
                offset: 1,
                limit: 1,
            })
            .await
            .expect("API-format page should load");

        assert_eq!(page.len(), 1);
        assert_eq!(page[0].provider_id, "provider-2");
    }

    #[tokio::test]
    async fn list_pool_key_rows_for_group_returns_requested_page_only() {
        let mut rows = Vec::new();
        for index in 0..5 {
            let mut row = sample_row("provider-pool", "openai:chat", "gpt-5", 10);
            row.endpoint_id = "endpoint-pool".to_string();
            row.model_id = "model-pool".to_string();
            row.key_id = format!("key-{index}");
            row.key_internal_priority = index;
            rows.push(row);
        }
        let repository = InMemoryMinimalCandidateSelectionReadRepository::seed(rows);

        let page = repository
            .list_pool_key_rows_for_group(&StoredPoolKeyCandidateRowsQuery {
                api_format: "openai:chat".to_string(),
                provider_id: "provider-pool".to_string(),
                endpoint_id: "endpoint-pool".to_string(),
                model_id: "model-pool".to_string(),
                selected_provider_model_name: "gpt-5".to_string(),
                order: StoredPoolKeyCandidateOrder::InternalPriority,
                offset: 2,
                limit: 2,
            })
            .await
            .expect("pool key page should load");

        assert_eq!(
            page.iter()
                .map(|row| row.key_id.as_str())
                .collect::<Vec<_>>(),
            vec!["key-2", "key-3"]
        );
    }

    #[tokio::test]
    async fn indexed_pool_pages_wrap_and_filter_before_offset_like_postgres() {
        use crate::repository::candidate_selection::StoredPoolKeyCandidateRowsByKeyIdsQuery;
        let mut rows = Vec::new();
        for id in [
            "a",
            "b",
            "c",
            "d",
            "e",
            "f",
            "disabled",
            "format",
            "other",
            "wrong-auth",
        ] {
            let mut row = sample_row("provider-pool", "openai:chat", "gpt-5", 10);
            row.key_id = id.to_string();
            row.endpoint_id = "endpoint-pool".into();
            row.model_id = "model-pool".into();
            match id {
                "disabled" => row.key_is_active = false,
                "format" => row.key_api_formats = Some(vec!["other".into()]),
                "other" => row.model_id = "other".into(),
                "wrong-auth" => row.key_auth_type = "oauth".into(),
                _ => (),
            }
            rows.push(row);
        }
        let repository = InMemoryMinimalCandidateSelectionReadRepository::seed(rows);
        let mut query = StoredPoolKeyCandidateRowsQuery {
            api_format: "openai:chat".into(),
            provider_id: "provider-pool".into(),
            endpoint_id: "endpoint-pool".into(),
            model_id: "model-pool".into(),
            selected_provider_model_name: "gpt-5".into(),
            order: StoredPoolKeyCandidateOrder::LoadBalance { seed: "d".into() },
            offset: 0,
            limit: 2,
        };
        let mut ids = vec![];
        for offset in [0, 2, 4, 6] {
            query.offset = offset;
            ids.extend(
                repository
                    .list_pool_key_rows_for_group(&query)
                    .await
                    .unwrap()
                    .into_iter()
                    .map(|r| r.key_id),
            );
        }
        assert_eq!(ids, ["d", "f", "b", "e", "a", "c"]);
        for (i, id) in ids.iter().enumerate() {
            query.offset = 0;
            query.limit = 10;
            query.order = StoredPoolKeyCandidateOrder::LoadBalanceAfter {
                seed: "d".into(),
                after_key_id: id.clone(),
            };
            let rest = repository
                .list_pool_key_rows_for_group(&query)
                .await
                .unwrap();
            assert_eq!(
                rest.into_iter().map(|r| r.key_id).collect::<Vec<_>>(),
                ids[i + 1..]
            );
        }
        let by_ids = StoredPoolKeyCandidateRowsByKeyIdsQuery {
            api_format: query.api_format,
            provider_id: query.provider_id,
            endpoint_id: query.endpoint_id,
            model_id: query.model_id,
            selected_provider_model_name: query.selected_provider_model_name,
            key_ids: [
                "b",
                "format",
                "disabled",
                "other",
                "wrong-auth",
                "missing",
                "d",
                "b",
                "e",
            ]
            .map(String::from)
            .to_vec(),
        };
        let selected = repository
            .list_pool_key_rows_for_group_key_ids(&by_ids)
            .await
            .unwrap();
        assert_eq!(
            selected
                .iter()
                .map(|r| r.key_id.as_str())
                .collect::<Vec<_>>(),
            ["d", "b", "e"]
        );
    }
}
