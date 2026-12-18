use super::*;

#[tokio::test]
async fn daily_reports_support_admin_budget_and_channel_reads() {
    let day = Utc::now().date_naive() - chrono::Days::new(2);
    let repository = Arc::new(InMemoryUsageReadRepository::seed([sample_usage_row(
        "one",
        "one",
        Some("user-1"),
        Some("key-1"),
        Some("Personal"),
        "Alpha",
        "model-1",
        100,
        20,
        1.0,
        0.8,
        day.and_hms_opt(12, 0, 0).unwrap().and_utc().timestamp(),
    )]));
    let gateway = build_router_with_state(AppState::new().unwrap().with_data_state_for_tests(
        GatewayDataState::with_usage_repository_for_tests(repository),
    ));
    let (url, handle) = start_server(gateway).await;
    let client = reqwest::Client::new();
    let root = format!("{url}/api/admin/overview");
    let input = json!({"month":day.format("%Y-%m").to_string(),"amount":"123.45678901"});
    let response = admin_request(client.put(format!("{root}/monthly-budget")).json(&input))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let response = admin_request(client.get(format!(
        "{root}/daily?date={day}&timezone=UTC&group_by=api_key"
    )))
    .send()
    .await
    .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    assert!(response.headers()["cache-control"]
        .to_str()
        .unwrap()
        .split(',')
        .any(|value| value.trim() == "no-store"));
    let data: serde_json::Value = response.json().await.unwrap();
    assert_eq!(data["scope"], "installation");
    assert_eq!(data["budget"]["limit"], "123.45678901");
    assert_eq!(data["groups"][0]["id"], "key-1");
    let response = admin_request(
        client
            .put(format!("{root}/key-assignment"))
            .json(&json!({"api_key_id":"key-1","project":"Checkout","department":"Growth"})),
    )
    .send()
    .await
    .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let response = admin_request(client.get(format!("{root}/channels?date={day}&timezone=UTC")))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let data: serde_json::Value = response.json().await.unwrap();
    assert_eq!(data["series"][6]["final_requests"], 1);
    assert_eq!(data["series"][6]["missing_trace"], 1);
    handle.abort();
}
