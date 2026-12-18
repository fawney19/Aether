use serde_json::json;

#[test]
fn removing_fingerprint_setting_preserves_other_codex_config() {
    let mut config = json!({
        "codex": {
            "fingerprint_convergence_enabled": true,
            "pass_through_cyber_flag_interrupt": true
        },
        "other": {"kept": true}
    })
    .as_object()
    .expect("config object")
    .clone();

    super::remove_codex_fingerprint_config(&mut config);

    assert_eq!(
        config["codex"],
        json!({"pass_through_cyber_flag_interrupt": true})
    );
    assert_eq!(config["other"], json!({"kept": true}));
}
