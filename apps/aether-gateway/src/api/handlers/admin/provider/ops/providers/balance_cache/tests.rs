use super::{
    admin_provider_ops_pending_balance_response, balance_cache_ttl_seconds,
    project_admin_provider_ops_balance_cache_payload,
};
use serde_json::json;

#[tokio::test]
async fn batch_cache_handles_chunk_boundaries_missing_and_malformed_values() {
    use super::{read_balance_batch, AdminAppState, AdminProviderOpsBalanceCacheLookup as Lookup};
    let app = crate::AppState::new().expect("gateway state");
    let state = AdminAppState::new(&app);
    let ids = (0..260)
        .map(|i| format!("provider-{i}"))
        .collect::<Vec<_>>();
    for (i, id) in ids.iter().enumerate() {
        if i == 127 {
            continue;
        }
        let value = if i == 128 {
            "invalid".to_string()
        } else {
            json!({"status": "success", "index": i}).to_string()
        };
        state
            .runtime_state()
            .kv_set(
                &format!("{}{id}", super::ADMIN_PROVIDER_OPS_BALANCE_CACHE_PREFIX),
                value,
                Some(std::time::Duration::from_secs(60)),
            )
            .await
            .expect("seed cached balance");
    }
    let refs = ids.iter().map(String::as_str).collect::<Vec<_>>();
    let results = read_balance_batch(&state, &refs).await;
    assert_eq!(results.len(), ids.len());
    for (i, id) in ids.iter().enumerate() {
        match &results[id] {
            Lookup::Miss => assert!(matches!(i, 127 | 128)),
            Lookup::Hit(value) => assert_eq!(value["index"], i),
            Lookup::Unavailable => panic!("local cache unexpectedly unavailable"),
        }
    }
}

#[test]
fn pending_balance_response_uses_pending_status() {
    let payload = admin_provider_ops_pending_balance_response("余额数据加载中，请稍后刷新");
    assert_eq!(payload["status"], json!("pending"));
    assert_eq!(payload["action_type"], json!("query_balance"));
}

#[test]
fn balance_cache_ttl_matches_status_contract() {
    assert_eq!(
        balance_cache_ttl_seconds(&json!({ "status": "success" })),
        Some(86400)
    );
    assert_eq!(
        balance_cache_ttl_seconds(&json!({ "status": "auth_expired" })),
        Some(86400)
    );
    assert_eq!(
        balance_cache_ttl_seconds(&json!({ "status": "auth_failed" })),
        Some(60)
    );
    assert_eq!(
        balance_cache_ttl_seconds(&json!({ "status": "network_error" })),
        None
    );
}

#[test]
fn balance_cache_projection_drops_untrusted_messages_and_fields() {
    let payload = json!({
        "status": "auth_failed",
        "action_type": "query_balance",
        "message": "authorization=Bearer upstream-secret",
        "data": {
            "total_available": 1.25,
            "currency": "USD",
            "extra": {
                "balance": 1.0,
                "access_token": "upstream-secret",
                "today_stats": {"private_note": "upstream-secret"},
                "checkin_message": "签到失败"
            }
        },
        "cache_ttl_seconds": 999999
    });
    let projected = project_admin_provider_ops_balance_cache_payload(&payload)
        .expect("known balance payload should project");
    assert_eq!(projected["message"], json!("认证失败"));
    assert_eq!(projected["data"]["extra"]["balance"], json!(1.0));
    assert!(projected.to_string().find("upstream-secret").is_none());
    assert!(projected["data"]["extra"].get("access_token").is_none());
    assert!(projected["data"]["extra"].get("today_stats").is_none());
    assert_eq!(projected["cache_ttl_seconds"], json!(60));
}

#[test]
fn balance_cache_projection_keeps_sub2api_subscription_allowlist() {
    let payload = json!({
        "status": "success",
        "action_type": "query_balance",
        "data": {
            "total_available": 8.5,
            "currency": "USD",
            "extra": {
                "subscriptions": [{
                    "group_name": "default",
                    "status": "active",
                    "monthly_used_usd": 1.2,
                    "private_token": "must-drop"
                }]
            }
        }
    });
    let projected = project_admin_provider_ops_balance_cache_payload(&payload)
        .expect("known balance payload should project");
    assert_eq!(
        projected["data"]["extra"]["subscriptions"][0]["group_name"],
        json!("default")
    );
    assert_eq!(
        projected["data"]["extra"]["subscriptions"][0]["monthly_used_usd"],
        json!(1.2)
    );
    assert!(projected["data"]["extra"]["subscriptions"][0]
        .get("private_token")
        .is_none());
}
