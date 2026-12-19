use super::*;

async fn data(state: &AppState, route: &str) -> serde_json::Value {
    let context = request_context(
        http::Method::GET,
        &format!("/api/admin/monitoring/cache/{route}"),
    );
    let response = local_monitoring_response(state, &context)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(response.status(), http::StatusCode::OK);
    let body = to_bytes(response.into_body(), usize::MAX).await.unwrap();
    let payload: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(payload["status"], "ok");
    payload["data"].clone()
}

#[tokio::test]
async fn affinity_pages_keep_tied_rows_and_global_summary_separate_from_search() {
    let mut state = AppState::new().unwrap();
    let expiry = chrono::Utc::now().timestamp() + 300;
    for i in 0..105 {
        state = state.with_admin_monitoring_cache_affinity_entry_for_tests(
            &format!("cache_affinity:account-{i:03}:openai:model-test"),
            json!({"expire_at":expiry, "provider_id":if i >= 100 {"provider-beta"} else {"provider-alpha"}})
        );
    }
    state = state.with_admin_monitoring_cache_affinity_entry_for_tests(
        "cache_affinity:old:openai:model-old",
        json!({"expire_at":1}),
    );
    let legacy = data(&state, "affinities").await;
    assert_eq!(legacy["items"].as_array().unwrap().len(), 100);
    assert_eq!(legacy["meta"]["total"], 106);
    assert!(legacy.get("stats").is_none() && legacy.get("config").is_none());
    let last = data(
        &state,
        "affinities?offset=100&limit=20&active_only=true&include_summary=true",
    )
    .await;
    assert_eq!(
        last["meta"],
        json!({"total":105,"offset":100,"limit":20,"count":5})
    );
    assert_eq!(last["stats"]["total_affinities"], 105);
    assert_eq!(last["config"], data(&state, "config").await);
    assert_eq!(last["items"][0]["affinity_key"], "account-100");
    let search = data(
        &state,
        "affinities?keyword=BETA&limit=2&offset=1&active_only=true&include_summary=true",
    )
    .await;
    assert_eq!(search["meta"]["total"], 5);
    assert_eq!(search["items"][0]["affinity_key"], "account-101");
    assert_eq!(search["stats"]["total_affinities"], 105);
    let direct = data(&state, "affinities?keyword=account-100").await;
    assert_eq!(direct["items"], json!([last["items"][0]]));
    let beyond = data(&state, "affinities?limit=2&offset=500").await;
    assert_eq!(beyond["items"], json!([]));
    assert_eq!(beyond["meta"]["total"], 106);
}

#[tokio::test]
async fn inventory_combines_mapping_and_redis_counts_without_changing_legacy_responses() {
    let mut state = AppState::new().unwrap();
    for key in [
        "model:provider_global:hits:p1:m1",
        "model:provider_global:p1:m1",
        "global_model:id:m1",
        "global_model:name:one",
        "model:id:m1",
        "user:one",
        "unrelated:two",
    ] {
        state = state.with_admin_monitoring_redis_key_for_tests(key, json!(1));
    }
    let original = data(&state, "redis-keys").await;
    assert!(original.get("model_mapping").is_none());
    let combined = data(&state, "redis-keys?include_model_mapping=true").await;
    assert_eq!(combined["categories"], original["categories"]);
    assert_eq!(combined["total_keys"], 6);
    let mapping = data(&state, "model-mapping/stats").await;
    assert_eq!(combined["model_mapping"], mapping);
    assert_eq!(mapping["total_keys"], 4);
    assert_eq!(mapping["breakdown"]["model_by_provider_global"], 1);
}

#[tokio::test]
async fn partial_sort_matches_full_expiry_and_key_order_at_every_page_boundary() {
    let mut state = AppState::new().unwrap();
    let mut expected = Vec::new();
    for n in 0..107 {
        let key = format!("user-{n:03}");
        let expiry = (n * 13) % 17;
        state = state.with_admin_monitoring_cache_affinity_entry_for_tests(
            &format!("cache_affinity:{key}:openai:model-test"),
            json!({"expire_at": expiry}),
        );
        expected.push((std::cmp::Reverse(expiry), key));
    }
    expected.sort_unstable();
    let mut actual = Vec::new();
    for offset in (0..107).step_by(11) {
        let page = data(&state, &format!("affinities?limit=11&offset={offset}")).await;
        actual.extend(
            page["items"]
                .as_array()
                .unwrap()
                .iter()
                .map(|item| item["affinity_key"].as_str().unwrap().to_string()),
        );
    }
    assert_eq!(
        actual,
        expected.into_iter().map(|(_, key)| key).collect::<Vec<_>>()
    );
}
