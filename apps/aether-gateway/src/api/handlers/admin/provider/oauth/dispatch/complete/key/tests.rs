use super::{codex_oauth_complete_cas_miss_action, CodexOAuthCompleteCasMissAction};
use serde_json::json;

#[test]
fn codex_oauth_complete_retries_only_when_namespace_changed() {
    let expected_codex = json!({"request_id": "old"});
    let replacement_codex = json!({"credential_generation": "generation-new"});
    let latest_metadata = json!({
        "codex": {"request_id": "new"},
        "unrelated": {"preserved": true}
    });

    assert_eq!(
        codex_oauth_complete_cas_miss_action(
            Some("old-auth"),
            Some(&latest_metadata),
            None,
            Some("old-auth"),
            "new-auth",
            Some(&expected_codex),
            &replacement_codex,
        ),
        CodexOAuthCompleteCasMissAction::RetryNamespace(Some(json!({
            "request_id": "new"
        })))
    );
    assert_eq!(
        codex_oauth_complete_cas_miss_action(
            Some("old-auth"),
            Some(&json!({"codex": expected_codex.clone()})),
            None,
            Some("old-auth"),
            "new-auth",
            Some(&expected_codex),
            &replacement_codex,
        ),
        CodexOAuthCompleteCasMissAction::Conflict
    );
}

#[test]
fn codex_oauth_complete_accepts_an_ambiguous_success_but_rejects_auth_rotation() {
    let replacement_codex = json!({"credential_generation": "generation-new"});
    assert_eq!(
        codex_oauth_complete_cas_miss_action(
            Some("new-auth"),
            Some(&json!({
                "codex": replacement_codex.clone(),
                "unrelated": {"preserved": true}
            })),
            Some(&json!({"quota": null})),
            Some("old-auth"),
            "new-auth",
            Some(&json!({"request_id": "old"})),
            &replacement_codex,
        ),
        CodexOAuthCompleteCasMissAction::AlreadyCompleted
    );
    assert_eq!(
        codex_oauth_complete_cas_miss_action(
            Some("other-auth"),
            Some(&json!({"codex": {"request_id": "new"}})),
            Some(&json!({"quota": null})),
            Some("old-auth"),
            "new-auth",
            Some(&json!({"request_id": "old"})),
            &replacement_codex,
        ),
        CodexOAuthCompleteCasMissAction::Conflict
    );
}
