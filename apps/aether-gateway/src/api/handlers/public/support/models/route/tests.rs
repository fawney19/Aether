use serde_json::json;

use super::{
    codex_projected_catalog_fits_response_limits, CODEX_MODELS_MAX_RESPONSE_JSON_BYTES,
    CODEX_MODELS_MAX_RESPONSE_MODELS,
};

#[test]
fn projected_codex_catalog_enforces_aggregate_count_and_body_limits() {
    assert!(codex_projected_catalog_fits_response_limits(&[json!({
        "slug": "gpt-future-dynamic",
        "model_messages": {"instructions_template": "opaque"}
    })]));

    let too_many = (0..=CODEX_MODELS_MAX_RESPONSE_MODELS)
        .map(|index| json!({"slug": format!("gpt-future-{index}")}))
        .collect::<Vec<_>>();
    assert!(!codex_projected_catalog_fits_response_limits(&too_many));

    let oversized = vec![json!({
        "slug": "gpt-future-oversized",
        "future_capability": "x".repeat(CODEX_MODELS_MAX_RESPONSE_JSON_BYTES)
    })];
    assert!(!codex_projected_catalog_fits_response_limits(&oversized));
}
