use super::*;

#[tokio::test]
async fn daily_reports_and_drilldowns_use_only_the_authenticated_owner() {
    let now = Utc::now();
    let day = now.date_naive() - chrono::Days::new(2);
    let start = day.and_hms_opt(0, 0, 0).unwrap().and_utc() - chrono::Duration::hours(8);
    let end = start + chrono::Duration::days(1);
    let user = sample_auth_user(now);
    let access_token = build_test_auth_token(
        "access",
        serde_json::Map::from_iter([
            ("user_id".into(), json!(user.id)),
            ("role".into(), json!(user.role)),
            (
                "created_at".into(),
                json!(user.created_at.map(|value| value.to_rfc3339())),
            ),
            ("session_id".into(), json!("daily-session")),
        ]),
        now + chrono::Duration::hours(1),
    );
    let mut second =
        sample_user_usage_audit("k2", "k2", &user.id, "m1", "Alpha", "completed", start);
    second.api_key_id = Some("second".into());
    let repository = Arc::new(InMemoryUsageReadRepository::seed([
        sample_user_usage_audit(
            "past",
            "past",
            &user.id,
            "m1",
            "Alpha",
            "completed",
            start - chrono::Duration::seconds(1),
        ),
        sample_user_usage_audit("k1", "k1", &user.id, "m1", "Alpha", "completed", start),
        second,
        sample_user_usage_audit(
            "m2",
            "m2",
            &user.id,
            "m2",
            "Alpha",
            "completed",
            end - chrono::Duration::seconds(1),
        ),
        sample_user_usage_audit(
            "future",
            "future",
            &user.id,
            "m1",
            "Alpha",
            "completed",
            end,
        ),
        sample_user_usage_audit(
            "other",
            "other",
            "user-2",
            "m1",
            "Alpha",
            "completed",
            start,
        ),
    ]));
    let (url, hits, handle, upstream) = start_auth_gateway_with_usage_state(
        user,
        sample_auth_wallet("user-auth-1", now),
        [sample_auth_session(
            "user-auth-1",
            "daily-session",
            "daily-device",
            "refresh-token-placeholder",
            now,
        )],
        repository,
    )
    .await;
    let client = reqwest::Client::new();
    let auth = |r: reqwest::RequestBuilder| {
        r.bearer_auth(&access_token)
            .header("x-client-device-id", "daily-device")
            .header("user-agent", "AetherTest/1.0")
    };
    let root = format!("{url}/api/users/me/usage");
    let monthly = json!({"month":day.format("%Y-%m").to_string(),"amount":"250.50"});
    let response = auth(client.put(format!("{root}/monthly-budget")).json(&monthly))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let endpoint = format!("{root}/daily?date={day}&timezone=Asia%2FShanghai&group_by=api_key");
    let response = auth(client.get(&endpoint)).send().await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let data: serde_json::Value = response.json().await.unwrap();
    assert_eq!(data["scope"], "personal");
    assert_eq!(data["budget"]["limit"], "250.50000000");
    assert_eq!(
        data["series"].as_array().unwrap().last().unwrap()["requests"],
        3
    );
    assert_eq!(data["groups"].as_array().unwrap().len(), 2);
    assert!(data["groups"][0].get("department").is_none());
    let resp = auth(client.get(format!("{endpoint}&user_id=user-2")))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::BAD_REQUEST);

    let from = start.to_rfc3339();
    let to = end.to_rfc3339();
    let response = auth(client.get(&root).query(&[
        ("from", from.as_str()),
        ("to", to.as_str()),
        ("timezone", "Asia/Shanghai"),
        ("model", "m1"),
        ("api_key_id", "api-key-user-1"),
    ]))
    .send()
    .await
    .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let data: serde_json::Value = response.json().await.unwrap();
    assert_eq!(data["pagination"]["total"], 1);
    assert_eq!(data["records"][0]["id"], "k1");
    assert_eq!(*hits.lock().unwrap(), 0);
    handle.abort();
    upstream.abort();
}
