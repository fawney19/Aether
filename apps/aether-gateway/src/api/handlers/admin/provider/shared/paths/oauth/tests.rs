use super::{
    admin_provider_oauth_agent_identity_import_task_path,
    admin_provider_oauth_agent_identity_import_task_provider_id,
    admin_provider_oauth_cookie_task_path, admin_provider_oauth_cookie_task_provider_id,
};

#[test]
fn parses_dedicated_agent_identity_import_task_paths() {
    assert_eq!(
        admin_provider_oauth_agent_identity_import_task_provider_id(
            "/api/admin/provider-oauth/providers/provider-codex/agent-identity-import/tasks",
        )
        .as_deref(),
        Some("provider-codex")
    );
    assert_eq!(
            admin_provider_oauth_agent_identity_import_task_path(
                "/api/admin/provider-oauth/providers/provider-codex/agent-identity-import/tasks/agent-identity-task-1",
            ),
            Some((
                "provider-codex".to_string(),
                "agent-identity-task-1".to_string(),
            ))
        );
}

#[test]
fn dedicated_status_path_rejects_generic_batch_task_ids() {
    assert!(admin_provider_oauth_agent_identity_import_task_path(
        "/api/admin/provider-oauth/providers/provider-codex/agent-identity-import/tasks/task-1",
    )
    .is_none());
}

#[test]
fn parses_dedicated_claude_cookie_task_paths() {
    assert_eq!(
        admin_provider_oauth_cookie_task_provider_id(
            "/api/admin/provider-oauth/providers/provider-claude/cookie-authorize/tasks",
        )
        .as_deref(),
        Some("provider-claude")
    );
    assert_eq!(
            admin_provider_oauth_cookie_task_path(
                "/api/admin/provider-oauth/providers/provider-claude/cookie-authorize/tasks/claude-cookie-task-1",
            ),
            Some((
                "provider-claude".to_string(),
                "claude-cookie-task-1".to_string(),
            ))
        );
    assert!(admin_provider_oauth_cookie_task_path(
        "/api/admin/provider-oauth/providers/provider-claude/cookie-authorize/tasks/task-1",
    )
    .is_none());
}
