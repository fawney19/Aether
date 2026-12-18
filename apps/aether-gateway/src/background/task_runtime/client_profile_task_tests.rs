use super::*;

#[test]
fn all_cli_client_profile_tasks_are_registered_once() {
    for (key, trigger) in [
        (TASK_KEY_CODEX_CLIENT_PROFILE, "daily"),
        (TASK_KEY_CLAUDE_CODE_CLIENT_PROFILE, "daily"),
        (TASK_KEY_XAI_CLIENT_PROFILE, "interval"),
        (TASK_KEY_GEMINI_CLI_CLIENT_PROFILE, "daily"),
    ] {
        let definitions: Vec<_> = task_definitions()
            .iter()
            .filter(|definition| definition.key == key)
            .collect();
        assert_eq!(definitions.len(), 1, "task {key} must be registered once");
        let definition = definitions[0];
        assert_eq!(definition.kind, TaskKind::Scheduled);
        assert_eq!(definition.trigger, trigger);
        assert!(definition.singleton);
        assert!(definition.persist_history);
    }
}
