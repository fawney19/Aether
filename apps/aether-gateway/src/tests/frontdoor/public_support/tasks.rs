use super::*;
use crate::tests::async_task::sample_video_task;
use aether_data_contracts::repository::video_tasks::{VideoTaskStatus, VideoTaskWriteRepository};
use aether_data_runtime::repository::video_tasks::InMemoryVideoTaskRepository;

#[tokio::test]
async fn users_me_tasks_are_owner_scoped_filtered_paginated_and_redacted() {
    let repository = Arc::new(InMemoryVideoTaskRepository::default());
    let now = Utc::now();
    let mut user = sample_auth_user(now);
    user.role = "user".into();
    for (id, status, created, owner) in [
        ("older", VideoTaskStatus::Completed, 100, user.id.as_str()),
        ("newer", VideoTaskStatus::Processing, 200, user.id.as_str()),
        // Identical timestamps still produce stable, disjoint pages.
        ("newest", VideoTaskStatus::Processing, 200, user.id.as_str()),
        ("another", VideoTaskStatus::Completed, 300, "other-user"),
    ] {
        repository
            .upsert(sample_video_task(
                id,
                status,
                created,
                "video-test",
                owner,
                "openai:video",
            ))
            .await
            .unwrap();
    }
    let token = build_test_auth_token(
        "access",
        serde_json::Map::from_iter([
            ("user_id".into(), json!(user.id)),
            ("role".into(), json!(user.role)),
            (
                "created_at".into(),
                json!(user.created_at.map(|date| date.to_rfc3339())),
            ),
            ("session_id".into(), json!("session-tasks")),
        ]),
        now + chrono::Duration::hours(1),
    );
    let users = Arc::new(InMemoryUserReadRepository::seed_auth_users(vec![user]));
    let (url, upstream_hits, gateway, upstream) = start_auth_gateway_with_builder(|| {
        let data =
            GatewayDataState::with_video_task_reader_for_tests(repository).with_user_reader(users);
        AppState::new()
            .unwrap()
            .with_data_state_for_tests(data)
            .with_auth_sessions_for_tests([sample_auth_session(
                "user-auth-1",
                "session-tasks",
                "device-tasks",
                "refresh-placeholder",
                now,
            )])
    })
    .await;
    let client = reqwest::Client::new();
    let endpoint = format!("{url}/api/users/me/tasks");
    assert_eq!(
        client.get(&endpoint).send().await.unwrap().status(),
        StatusCode::UNAUTHORIZED
    );
    let request = |query: &str| {
        client
            .get(format!("{endpoint}?{query}"))
            .bearer_auth(&token)
            .header("x-client-device-id", "device-tasks")
    };
    for (query, expected, more) in [
        ("page_size=1&user_id=other-user", "newest", true),
        ("page=2&page_size=1", "newer", true),
        ("page=3&page_size=1", "older", false),
        ("status=completed&model=video", "older", false),
    ] {
        let response = request(query).send().await.unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(response.headers()[http::header::CACHE_CONTROL], "no-store");
        let payload: serde_json::Value = response.json().await.unwrap();
        assert_eq!(payload["has_more"], more);
        assert_eq!(payload["items"].as_array().unwrap().len(), 1);
        let item = &payload["items"][0];
        assert_eq!(item["id"], expected);
        for key in [
            "user_id",
            "prompt",
            "api_key_id",
            "key_id",
            "provider_id",
            "video_url",
            "request_metadata",
            "original_request_body",
        ] {
            assert!(item.get(key).is_none(), "unexpected {key}");
        }
    }
    for query in ["status=unknown", "page_size=101", "page=0"] {
        assert_eq!(
            request(query).send().await.unwrap().status(),
            StatusCode::BAD_REQUEST
        );
    }
    let detail = |path: &str| {
        client
            .get(format!("{endpoint}/{path}"))
            .bearer_auth(&token)
            .header("x-client-device-id", "device-tasks")
    };
    let response = detail("older").send().await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(response.headers()[http::header::CACHE_CONTROL], "no-store");
    let data: serde_json::Value = response.json().await.unwrap();
    assert_eq!(data["request_id"], "request-older");
    assert_eq!(data["prompt"], "prompt-older");
    assert_eq!(data["has_video"], false);
    for key in [
        "api_key_id",
        "key_id",
        "external_task_id",
        "video_url",
        "original_request_body",
        "request_metadata",
    ] {
        assert!(data.get(key).is_none());
    }
    for path in [
        "another",
        "another/video",
        "older/video",
        "newer/video",
        "missing",
    ] {
        assert_eq!(
            detail(path).send().await.unwrap().status(),
            StatusCode::NOT_FOUND,
            "{path}"
        );
    }
    assert_eq!(*upstream_hits.lock().unwrap(), 0);
    gateway.abort();
    upstream.abort();
}
