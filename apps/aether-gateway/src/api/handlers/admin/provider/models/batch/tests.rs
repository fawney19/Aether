use super::{
    validate_admin_provider_model_batch, AdminProviderModelCreateRequest,
    MAX_ADMIN_PROVIDER_MODEL_BATCH_ITEMS,
};

fn payload(name: &str) -> AdminProviderModelCreateRequest {
    serde_json::from_value(serde_json::json!({
        "provider_model_name": name,
        "global_model_id": "global-1"
    }))
    .expect("payload should deserialize")
}

#[test]
fn provider_model_batch_is_bounded_and_prevalidates_duplicates() {
    let at_limit = (0..MAX_ADMIN_PROVIDER_MODEL_BATCH_ITEMS)
        .map(|index| payload(&format!("model-{index}")))
        .collect();
    assert!(validate_admin_provider_model_batch(at_limit).is_ok());

    let oversized = (0..=MAX_ADMIN_PROVIDER_MODEL_BATCH_ITEMS)
        .map(|index| payload(&format!("model-{index}")))
        .collect();
    assert!(validate_admin_provider_model_batch(oversized).is_err());

    let duplicate = vec![payload("model-1"), payload(" model-1 ")];
    assert!(validate_admin_provider_model_batch(duplicate).is_err());
    assert!(validate_admin_provider_model_batch(vec![payload("   ")]).is_err());
}
