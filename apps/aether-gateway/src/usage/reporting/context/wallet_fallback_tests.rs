use super::*;
use serde_json::json;

#[tokio::test]
async fn wallet_fallback_is_server_bound_and_cannot_be_changed_by_a_reporting_peer() {
    let state = AppState::new().unwrap();
    let mut original = Some(json!({"request_id":"request-1", "user_id":"user-1"}));
    attach_internal_gateway_report_capability(
        &state,
        "trace-1",
        Some("openai_chat_sync"),
        &BTreeMap::new(),
        &mut original,
    )
    .await
    .unwrap();
    let rebound = attach_plan_wallet_fallback_context(&state, original.clone(), true)
        .await
        .unwrap();
    let retried = attach_plan_wallet_fallback_context(&state, original, true)
        .await
        .unwrap();
    assert_eq!(rebound, retried);
    let mut forged = rebound.clone().unwrap();
    forged
        .as_object_mut()
        .unwrap()
        .remove("plan_wallet_fallback");
    assert!(resolve_bound_internal_gateway_report_context(
        &state,
        "trace-1",
        "openai_chat_sync",
        Some(&forged),
    )
    .await
    .unwrap()
    .is_none());
    let verified = resolve_bound_internal_gateway_report_context(
        &state,
        "trace-1",
        "openai_chat_sync",
        rebound.as_ref(),
    )
    .await
    .unwrap()
    .unwrap();
    assert_eq!(verified["plan_wallet_fallback"], true);
}

#[tokio::test]
async fn wallet_fallback_seed_is_cleared_when_server_uses_plan() {
    let state = AppState::new().unwrap();
    let context = attach_plan_wallet_fallback_context(
        &state,
        Some(json!({"plan_wallet_fallback":true})),
        false,
    )
    .await
    .unwrap()
    .unwrap();
    assert!(context.get("plan_wallet_fallback").is_none());
}
