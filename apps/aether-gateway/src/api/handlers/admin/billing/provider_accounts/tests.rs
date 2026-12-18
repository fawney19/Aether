use super::*;
#[test]
fn provider_accounts_only_expose_finance_allowlist_and_preserve_unknown() {
    let snapshot=balance(&json!({"status":"success","action_type":"query_balance","executed_at":"2026-09-20T00:00:00Z","data":{"currency":"USD","total_available":null,"extra":{"access_token":"secret","plan_name":"Pro","subscriptions":[{"group_name":"Team","monthly_used_usd":"12.25","expires_at":1800000000,"private_token":"secret"}]}}})).unwrap();
    assert!(snapshot["available"].is_null());
    assert_eq!(
        snapshot["subscriptions"][0]["monthly_used_usd"],
        json!(12.25)
    );
    assert!(!snapshot.to_string().contains("secret"));
    assert!(!snapshot.to_string().contains("access_token"));
    let failed=balance(&json!({"status":"auth_failed","action_type":"query_balance","data":{"total_available":999}})).unwrap();
    assert!(failed["available"].is_null());
}
