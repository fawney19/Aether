use super::{build_failed_poll_update, stored_task_to_upsert, VideoTaskRefreshError};
use crate::background::video_tasks::{
    LocalVideoTaskPersistence, LocalVideoTaskSnapshot, LocalVideoTaskStatus,
    LocalVideoTaskTransport, OpenAiVideoTaskSeed,
};
use aether_data_contracts::repository::video_tasks::{StoredVideoTask, VideoTaskStatus};
use serde_json::json;
use std::collections::BTreeMap;

fn sample_sparse_stored_task() -> StoredVideoTask {
    let snapshot = LocalVideoTaskSnapshot::OpenAi(OpenAiVideoTaskSeed {
        local_short_id: None,
        native_response: None,
        xai_provider: false,
        local_task_id: "task-1".to_string(),
        upstream_task_id: "ext-1".to_string(),
        created_at_unix_ms: 1,
        user_id: Some("user-1".to_string()),
        api_key_id: Some("api-key-1".to_string()),
        model: Some("sora-2".to_string()),
        prompt: Some("hello".to_string()),
        size: Some("1280x720".to_string()),
        seconds: Some("4".to_string()),
        remixed_from_video_id: None,
        status: LocalVideoTaskStatus::Processing,
        progress_percent: 50,
        completed_at_unix_secs: None,
        expires_at_unix_secs: None,
        error_code: None,
        error_message: None,
        video_url: None,
        persistence: LocalVideoTaskPersistence {
            request_id: "request-1".to_string(),
            username: Some("user".to_string()),
            api_key_name: Some("primary".to_string()),
            client_api_format: "openai:video".to_string(),
            provider_api_format: "openai:video".to_string(),
            original_request_body: json!({
                "prompt": "hello",
                "seconds": "4",
                "resolution": "720p",
                "aspect_ratio": "16:9",
                "size": "1280x720"
            }),
            format_converted: false,
        },
        transport: LocalVideoTaskTransport {
            upstream_base_url: "https://example.com".to_string(),
            provider_name: Some("provider".to_string()),
            provider_id: "provider-1".to_string(),
            endpoint_id: "endpoint-1".to_string(),
            key_id: "key-1".to_string(),
            headers: BTreeMap::new(),
            content_type: Some("application/json".to_string()),
            model_name: Some("sora-2".to_string()),
            proxy: None,
            transport_profile: None,
            timeouts: None,
        },
    });

    StoredVideoTask {
        id: "task-1".to_string(),
        short_id: Some("short-task-1".to_string()),
        request_id: "request-1".to_string(),
        user_id: Some("user-1".to_string()),
        api_key_id: Some("api-key-1".to_string()),
        username: Some("user".to_string()),
        api_key_name: Some("primary".to_string()),
        external_task_id: Some("ext-1".to_string()),
        provider_id: Some("provider-1".to_string()),
        endpoint_id: Some("endpoint-1".to_string()),
        key_id: Some("key-1".to_string()),
        client_api_format: Some("openai:video".to_string()),
        provider_api_format: Some("openai:video".to_string()),
        format_converted: false,
        model: Some("sora-2".to_string()),
        prompt: None,
        original_request_body: None,
        duration_seconds: None,
        resolution: None,
        aspect_ratio: None,
        size: None,
        status: VideoTaskStatus::Processing,
        progress_percent: 50,
        progress_message: Some("polling".to_string()),
        retry_count: 1,
        poll_interval_seconds: 10,
        next_poll_at_unix_secs: Some(20),
        poll_count: 2,
        max_poll_count: 360,
        created_at_unix_ms: 1,
        submitted_at_unix_secs: Some(1),
        completed_at_unix_secs: None,
        updated_at_unix_secs: 20,
        error_code: None,
        error_message: None,
        video_url: None,
        request_metadata: Some(json!({
            "rust_local_snapshot": serde_json::to_value(snapshot)
                .expect("snapshot should serialize")
        })),
    }
}

#[test]
fn stored_task_to_upsert_does_not_restore_sensitive_legacy_snapshot_fields() {
    let record = stored_task_to_upsert(&sample_sparse_stored_task());

    assert!(record.prompt.is_none());
    assert!(record.original_request_body.is_none());
    assert!(record.duration_seconds.is_none());
    assert!(record.resolution.is_none());
    assert!(record.aspect_ratio.is_none());
    assert!(record.size.is_none());
    assert!(record.progress_message.is_none());
    assert!(record.error_message.is_none());
    assert!(record.request_metadata.is_none());
}

#[test]
fn failed_poll_update_drops_snapshot_backed_sensitive_fields() {
    let record = build_failed_poll_update(
        &sample_sparse_stored_task(),
        &VideoTaskRefreshError {
            category: "transport_error",
            permanent: false,
        },
        100,
    );

    assert!(record.original_request_body.is_none());
    assert!(record.prompt.is_none());
    assert!(record.resolution.is_none());
    assert!(record.progress_message.is_none());
    assert!(record.error_message.is_none());
    assert!(record.request_metadata.is_none());
}
