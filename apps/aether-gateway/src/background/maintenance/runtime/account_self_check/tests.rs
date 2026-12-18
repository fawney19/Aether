use super::{
    gateway_error_category, quota_payload_result_for_key, score_reason_patch_for_outcome,
    select_account_self_check_key_ids,
};
use crate::GatewayError;
use serde_json::json;
use std::collections::BTreeMap;

#[test]
fn selects_never_and_stale_self_check_keys_first() {
    let key_ids = vec![
        "fresh".to_string(),
        "never".to_string(),
        "stale".to_string(),
    ];
    let stamps = BTreeMap::from([("fresh".to_string(), 1_950), ("stale".to_string(), 1_000)]);

    let selected = select_account_self_check_key_ids(&key_ids, 2_000, 600, &stamps, 2);

    assert_eq!(selected, vec!["never".to_string(), "stale".to_string()]);
}

#[test]
fn account_self_check_patch_does_not_persist_upstream_message() {
    let secret = "Authorization: Bearer quota-secret from /srv/aether/credentials.json";
    let outcome = quota_payload_result_for_key(
        "key-secret-regression",
        Some(json!({
            "results": [{
                "key_id": "key-secret-regression",
                "status": "error",
                "status_code": 502,
                "message": secret
            }]
        })),
    );

    let patch = score_reason_patch_for_outcome(&outcome, 1_777_000_000);
    let serialized = patch.to_string();

    assert_eq!(patch["last_self_check"]["category"], "upstream_error");
    assert!(patch["last_self_check"].get("message").is_none());
    assert!(!serialized.contains("quota-secret"));
    assert!(!serialized.contains("/srv/aether/credentials.json"));
}

#[test]
fn account_self_check_gateway_error_category_drops_internal_details() {
    let error =
        GatewayError::Internal("postgresql://admin:database-secret@db.internal/aether".to_string());

    assert_eq!(gateway_error_category(&error), "internal_error");
    assert!(!gateway_error_category(&error).contains("database-secret"));
}
