use super::{
    read_requested_model_rows, read_requested_model_rows_fast_path_page,
    MinimalCandidateSelectionRowSource, StoredMinimalCandidateSelectionRow,
};
use aether_data_contracts::repository::candidate_selection::{
    StoredPoolKeyCandidateRowsQuery, StoredRequestedModelCandidateRowsQuery,
};
use aether_data_runtime::DataLayerError;
use async_trait::async_trait;
use std::sync::atomic::{AtomicUsize, Ordering};

struct CountingSelectionSource {
    fast_rows: Vec<StoredMinimalCandidateSelectionRow>,
    fallback_rows: Vec<StoredMinimalCandidateSelectionRow>,
    fast_calls: AtomicUsize,
    fallback_calls: AtomicUsize,
}

impl CountingSelectionSource {
    fn new(
        fast_rows: Vec<StoredMinimalCandidateSelectionRow>,
        fallback_rows: Vec<StoredMinimalCandidateSelectionRow>,
    ) -> Self {
        Self {
            fast_rows,
            fallback_rows,
            fast_calls: AtomicUsize::new(0),
            fallback_calls: AtomicUsize::new(0),
        }
    }
}

#[async_trait]
impl MinimalCandidateSelectionRowSource for CountingSelectionSource {
    async fn read_minimal_candidate_selection_rows_for_api_format_and_global_model(
        &self,
        _api_format: &str,
        _global_model_name: &str,
    ) -> Result<Vec<StoredMinimalCandidateSelectionRow>, DataLayerError> {
        Ok(Vec::new())
    }

    async fn read_minimal_candidate_selection_rows_for_api_format_and_requested_model(
        &self,
        _api_format: &str,
        _requested_model_name: &str,
    ) -> Result<Vec<StoredMinimalCandidateSelectionRow>, DataLayerError> {
        Ok(Vec::new())
    }

    async fn read_minimal_candidate_selection_rows_for_api_format_and_requested_model_page(
        &self,
        query: &StoredRequestedModelCandidateRowsQuery,
    ) -> Result<Vec<StoredMinimalCandidateSelectionRow>, DataLayerError> {
        self.fast_calls.fetch_add(1, Ordering::SeqCst);
        Ok(self
            .fast_rows
            .iter()
            .skip(query.offset as usize)
            .take(query.limit as usize)
            .cloned()
            .collect())
    }

    async fn read_minimal_candidate_selection_rows_for_api_format(
        &self,
        _api_format: &str,
    ) -> Result<Vec<StoredMinimalCandidateSelectionRow>, DataLayerError> {
        self.fallback_calls.fetch_add(1, Ordering::SeqCst);
        Ok(self.fallback_rows.clone())
    }

    async fn read_pool_key_candidate_rows_for_group(
        &self,
        _query: &StoredPoolKeyCandidateRowsQuery,
    ) -> Result<Vec<StoredMinimalCandidateSelectionRow>, DataLayerError> {
        Ok(Vec::new())
    }
}

fn sample_row(global_model_name: &str) -> StoredMinimalCandidateSelectionRow {
    StoredMinimalCandidateSelectionRow {
        provider_id: "provider-1".to_string(),
        provider_name: "provider".to_string(),
        provider_type: "custom".to_string(),
        provider_priority: 10,
        provider_is_active: true,
        endpoint_id: "endpoint-1".to_string(),
        endpoint_api_format: "openai:chat".to_string(),
        endpoint_api_family: Some("openai".to_string()),
        endpoint_kind: Some("chat".to_string()),
        endpoint_is_active: true,
        key_id: "key-1".to_string(),
        key_name: "key".to_string(),
        key_auth_type: "api_key".to_string(),
        key_is_active: true,
        key_api_formats: Some(vec!["openai:chat".to_string()]),
        key_allowed_models: None,
        key_capabilities: None,
        key_internal_priority: 10,
        key_global_priority_by_format: None,
        model_id: "model-1".to_string(),
        global_model_id: "global-model-1".to_string(),
        global_model_name: global_model_name.to_string(),
        global_model_mappings: None,
        global_model_supports_streaming: Some(true),
        model_provider_model_name: global_model_name.to_string(),
        model_provider_model_mappings: None,
        model_supports_streaming: Some(true),
        model_is_active: true,
        model_is_available: true,
    }
}

#[tokio::test]
async fn requested_model_rows_use_fast_path_without_full_format_scan() {
    let source = CountingSelectionSource::new(vec![sample_row("gpt-5")], Vec::new());

    let result = read_requested_model_rows(&source, "openai:chat", "gpt-5", false)
        .await
        .expect("read should succeed")
        .expect("rows should resolve");

    assert_eq!(result.0, "gpt-5");
    assert_eq!(result.1.len(), 1);
    assert_eq!(source.fast_calls.load(Ordering::SeqCst), 1);
    assert_eq!(source.fallback_calls.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn requested_model_rows_fall_back_to_full_format_scan_when_fast_path_misses() {
    let source = CountingSelectionSource::new(Vec::new(), vec![sample_row("gpt-5")]);

    let result = read_requested_model_rows(&source, "openai:chat", "gpt-5", false)
        .await
        .expect("read should succeed")
        .expect("rows should resolve");

    assert_eq!(result.0, "gpt-5");
    assert_eq!(result.1.len(), 1);
    assert_eq!(source.fast_calls.load(Ordering::SeqCst), 1);
    assert_eq!(source.fallback_calls.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn requested_model_rows_fast_path_stops_at_scan_limit() {
    let mut rows = Vec::new();
    for index in 0..(super::REQUESTED_MODEL_MAX_SCANNED_ROWS + 5) {
        let mut row = sample_row("gpt-5");
        row.provider_id = format!("provider-{index}");
        row.endpoint_id = format!("endpoint-{index}");
        row.key_id = format!("key-{index}");
        row.model_id = format!("model-{index}");
        rows.push(row);
    }
    let source = CountingSelectionSource::new(rows, Vec::new());

    let result = read_requested_model_rows(&source, "openai:chat", "gpt-5", false)
        .await
        .expect("read should succeed")
        .expect("rows should resolve");

    assert_eq!(
        result.1.len(),
        super::REQUESTED_MODEL_MAX_SCANNED_ROWS as usize
    );
    assert_eq!(
        source.fast_calls.load(Ordering::SeqCst),
        (super::REQUESTED_MODEL_MAX_SCANNED_ROWS / super::REQUESTED_MODEL_CANDIDATE_PAGE_SIZE)
            as usize
    );
    assert_eq!(source.fallback_calls.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn requested_model_rows_page_reads_only_requested_slice() {
    let mut rows = Vec::new();
    for index in 0..10 {
        let mut row = sample_row("gpt-5");
        row.key_id = format!("key-{index}");
        rows.push(row);
    }
    let source = CountingSelectionSource::new(rows, Vec::new());

    let page = read_requested_model_rows_fast_path_page(
        &source,
        "openai:chat",
        "gpt-5",
        "gpt-5",
        4,
        3,
        false,
    )
    .await
    .expect("page read should succeed");

    assert_eq!(page.scanned_rows, 3);
    assert!(!page.end_of_requested_name);
    assert_eq!(
        page.rows
            .iter()
            .map(|row| row.key_id.as_str())
            .collect::<Vec<_>>(),
        vec!["key-4", "key-5", "key-6"]
    );
    assert_eq!(source.fast_calls.load(Ordering::SeqCst), 1);
    assert_eq!(source.fallback_calls.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn requested_model_rows_page_reports_end_of_requested_name() {
    let source = CountingSelectionSource::new(vec![sample_row("gpt-5")], Vec::new());

    let page = read_requested_model_rows_fast_path_page(
        &source,
        "openai:chat",
        "gpt-5",
        "gpt-5",
        0,
        3,
        false,
    )
    .await
    .expect("page read should succeed");

    assert_eq!(page.scanned_rows, 1);
    assert!(page.end_of_requested_name);
    assert_eq!(page.rows.len(), 1);
    assert_eq!(source.fast_calls.load(Ordering::SeqCst), 1);
    assert_eq!(source.fallback_calls.load(Ordering::SeqCst), 0);
}
