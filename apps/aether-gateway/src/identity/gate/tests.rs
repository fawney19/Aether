use aether_data_runtime::repository::candidate_selection::InMemoryMinimalCandidateSelectionReadRepository;
use aether_runtime_base::ConcurrencyGate;
use serde_json::json;
use std::sync::Arc;
use std::time::Duration;

use super::{request_model_local_rejection, GatewayLocalAuthRejection};
use crate::data::GatewayDataState;
use crate::tests::support::ai_request::{decision_with_allowed_models, sample_row};
use crate::AppState;
use aether_data_contracts::repository::candidate_selection::{
    StoredMinimalCandidateSelectionRow, StoredProviderModelMapping,
};
use axum::body::Bytes;
use axum::http::{HeaderMap, Uri};

fn sample_row_for_api_format(api_format: &str) -> StoredMinimalCandidateSelectionRow {
    let mut row = sample_row();
    let api_family = api_format
        .split_once(':')
        .map(|(family, _)| family)
        .unwrap_or(api_format);
    row.provider_id = format!("provider-{api_family}");
    row.provider_name = format!("Provider {api_family}");
    row.provider_type = api_family.to_string();
    row.endpoint_id = format!("endpoint-{api_family}");
    row.endpoint_api_format = api_format.to_string();
    row.endpoint_api_family = Some(api_family.to_string());
    row.key_id = format!("key-{api_family}");
    row.key_api_formats = Some(vec![api_format.to_string()]);
    if let Some(mappings) = row.model_provider_model_mappings.as_mut() {
        for mapping in mappings {
            mapping.api_formats = Some(vec![api_format.to_string()]);
        }
    }
    row
}

fn state_with_rows(rows: Vec<StoredMinimalCandidateSelectionRow>) -> AppState {
    let repository = Arc::new(InMemoryMinimalCandidateSelectionReadRepository::seed(rows));
    let data = GatewayDataState::with_minimal_candidate_selection_reader_for_tests(repository);
    AppState::new()
        .expect("state should build")
        .with_data_state_for_tests(data)
}

fn state_with_model_mapping() -> AppState {
    state_with_rows(vec![sample_row()])
}

fn json_headers() -> HeaderMap {
    let mut headers = HeaderMap::new();
    headers.insert(
        axum::http::header::CONTENT_TYPE,
        "application/json"
            .parse()
            .expect("content type should parse"),
    );
    headers
}

#[tokio::test]
async fn model_rejection_allows_requested_model_that_resolves_to_allowed_global_model() {
    let state = state_with_model_mapping();
    let decision = decision_with_allowed_models(vec!["gpt-5".to_string()]);
    let uri: Uri = "/v1/chat/completions".parse().expect("uri should parse");
    let body = Bytes::from_static(br#"{"model":"gpt-5.2","messages":[]}"#);

    let rejection =
        request_model_local_rejection(&state, Some(&decision), &uri, &json_headers(), &body)
            .await
            .expect("model rejection should resolve");

    assert_eq!(rejection, None);
}

#[tokio::test]
async fn model_alias_resolution_waits_for_auth_database_gate() {
    let mut state = state_with_model_mapping();
    state.auth_snapshot_load_gate = Some(Arc::new(ConcurrencyGate::new(
        "test_auth_model_resolution",
        1,
    )));
    let held = state
        .acquire_auth_snapshot_load_gate()
        .await
        .expect("auth gate acquisition should succeed")
        .expect("auth gate should be configured");
    let decision = decision_with_allowed_models(vec!["gpt-5".to_string()]);
    let uri: Uri = "/v1/chat/completions".parse().expect("uri should parse");
    let headers = json_headers();
    let body = Bytes::from_static(br#"{"model":"gpt-5.2","messages":[]}"#);

    let blocked = tokio::time::timeout(
        Duration::from_millis(25),
        request_model_local_rejection(&state, Some(&decision), &uri, &headers, &body),
    )
    .await;
    assert!(
        blocked.is_err(),
        "model alias candidate reads must wait for the auth DB gate"
    );

    drop(held);
    let rejection = tokio::time::timeout(
        Duration::from_secs(1),
        request_model_local_rejection(&state, Some(&decision), &uri, &headers, &body),
    )
    .await
    .expect("model alias resolution should resume after releasing the auth gate")
    .expect("model rejection should resolve");
    assert_eq!(rejection, None);
}

#[tokio::test]
async fn model_rejection_allows_cross_format_provider_mapping_to_allowed_global_model() {
    let mut row = sample_row_for_api_format("gemini:generate_content");
    row.model_provider_model_name = "gemini-2.5-pro-upstream".to_string();
    row.model_provider_model_mappings = Some(vec![StoredProviderModelMapping {
        name: "gemini-2.5-pro-alias".to_string(),
        priority: 1,
        api_formats: Some(vec!["gemini:generate_content".to_string()]),
        endpoint_ids: None,
        operations: None,
    }]);
    let state = state_with_rows(vec![row]);
    let decision = decision_with_allowed_models(vec!["gpt-5".to_string()]);
    let uri: Uri = "/v1/chat/completions".parse().expect("uri should parse");
    let body = Bytes::from_static(br#"{"model":"gemini-2.5-pro-alias","messages":[]}"#);

    let rejection =
        request_model_local_rejection(&state, Some(&decision), &uri, &json_headers(), &body)
            .await
            .expect("model rejection should resolve");

    assert_eq!(rejection, None);
}

#[tokio::test]
async fn model_rejection_allows_cross_format_regex_mapping_to_allowed_global_model() {
    let state = state_with_rows(vec![sample_row_for_api_format("claude:messages")]);
    let decision = decision_with_allowed_models(vec!["gpt-5".to_string()]);
    let uri: Uri = "/v1/chat/completions".parse().expect("uri should parse");
    let body = Bytes::from_static(br#"{"model":"gpt-5.2","messages":[]}"#);

    let rejection =
        request_model_local_rejection(&state, Some(&decision), &uri, &json_headers(), &body)
            .await
            .expect("model rejection should resolve");

    assert_eq!(rejection, None);
}

#[tokio::test]
async fn model_rejection_denies_requested_model_outside_allowed_global_models() {
    let state = state_with_model_mapping();
    let decision = decision_with_allowed_models(vec!["gpt-4.1".to_string()]);
    let uri: Uri = "/v1/chat/completions".parse().expect("uri should parse");
    let body = Bytes::from_static(br#"{"model":"gpt-5.2","messages":[]}"#);

    let rejection =
        request_model_local_rejection(&state, Some(&decision), &uri, &json_headers(), &body)
            .await
            .expect("model rejection should resolve");

    assert_eq!(
        rejection,
        Some(GatewayLocalAuthRejection::ModelNotAllowed {
            model: "gpt-5.2".to_string(),
        })
    );
}

#[tokio::test]
async fn model_rejection_reuses_request_policy_snapshot_for_directive_base_model() {
    let state = state_with_rows(Vec::new());
    let mut decision = decision_with_allowed_models(vec!["gpt-5.6-sol".to_string()]);
    decision.model_directive_policy =
        crate::state::system_features::ModelDirectivePolicySnapshot::from_config_values(
            Some(&json!(true)),
            None,
        );
    let uri: Uri = "/v1/chat/completions".parse().expect("uri should parse");
    let body = Bytes::from_static(br#"{"model":"gpt-5.6-sol-high","messages":[]}"#);

    let rejection =
        request_model_local_rejection(&state, Some(&decision), &uri, &json_headers(), &body)
            .await
            .expect("model rejection should resolve");

    assert_eq!(rejection, None);
}

#[tokio::test]
async fn model_rejection_uses_custom_policy_suffix_for_base_model_authorization() {
    let state = state_with_rows(Vec::new());
    let mut decision = decision_with_allowed_models(vec!["deployment-alias".to_string()]);
    decision.model_directive_policy =
        crate::state::system_features::ModelDirectivePolicySnapshot::from_config_values(
            Some(&json!(true)),
            Some(&json!({
                "reasoning_effort": {
                    "api_formats": {
                        "openai:chat": {
                            "suffixes": ["VendorFuture"],
                            "mappings": {
                                "VendorFuture": { "reasoning_effort": "high" }
                            }
                        }
                    }
                }
            })),
        );
    let uri: Uri = "/v1/chat/completions".parse().expect("uri should parse");
    let body = Bytes::from_static(br#"{"model":"deployment-alias-VendorFuture","messages":[]}"#);

    let rejection =
        request_model_local_rejection(&state, Some(&decision), &uri, &json_headers(), &body)
            .await
            .expect("model rejection should resolve");

    assert_eq!(rejection, None);
}
