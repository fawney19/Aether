use std::sync::{
    atomic::{AtomicBool, Ordering},
    Mutex,
};
use std::time::Duration;

use aether_runtime_state::{MemoryRuntimeStateConfig, RuntimeState};

use super::{
    cached_version_to_restore, fixed_version_from, parse_cli_release, refresh_enabled_from,
    refresh_once_with_fetch, CachedProfile, CliClientProfileSpec, ProfileRefreshError,
    CLAUDE_CODE_CLI_PROFILE, CODEX_CLI_PROFILE,
};

const TEST_BUILTIN_VERSION: &str = "1.0.0";

/// 测试画像使用独立存储，避免改写进程级 Codex / Claude Code 画像而干扰并行测试。
static TEST_ACTIVE_VERSION: Mutex<String> = Mutex::new(String::new());
/// 异步测试会跨 await 持有该锁，因此使用 tokio 的异步锁串行化共享测试画像。
static TEST_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

fn test_active_version() -> String {
    TEST_ACTIVE_VERSION
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clone()
}

fn test_publish_version(version: &str) -> Result<(), &'static str> {
    *TEST_ACTIVE_VERSION
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner) = version.to_owned();
    Ok(())
}

static TEST_PROFILE: CliClientProfileSpec = CliClientProfileSpec {
    client: "test",
    stable_channel: None,
    refresh_interval: super::PROFILE_REFRESH_INTERVAL,
    release_endpoint: "https://registry.invalid/test/latest",
    package_name: "@test/cli",
    platform_targets: &["linux-x64"],
    platform_dependency: super::claude_code_platform_dependency,
    cache_key: "aether:test:client-profile:v1",
    refresh_env: "AETHER_TEST_CLIENT_PROFILE_REFRESH",
    fixed_version_env: "AETHER_TEST_CLIENT_VERSION",
    task_key: "maintenance.test.client.profile",
    active_version: test_active_version,
    publish_version: test_publish_version,
};

async fn test_profile_guard() -> tokio::sync::MutexGuard<'static, ()> {
    let guard = TEST_LOCK.lock().await;
    test_publish_version(TEST_BUILTIN_VERSION).unwrap();
    guard
}

#[test]
fn all_release_adapters_keep_distinct_cache_keys_and_registered_tasks() {
    let mut keys = std::collections::HashSet::new();
    let mut tasks = std::collections::HashSet::new();
    for spec in super::CLI_PROFILES {
        assert!(keys.insert(spec.cache_key));
        assert!(tasks.insert(spec.task_key()));
        assert!(spec
            .release_endpoint
            .starts_with("https://registry.npmjs.org/"));
    }
    assert_eq!(keys.len(), 4);
    assert_eq!(
        super::XAI_CLI_PROFILE.refresh_interval,
        Duration::from_secs(3 * 60 * 60)
    );
}

#[test]
fn gemini_bundle_accepts_only_the_official_stable_package() {
    let mut body = serde_json::json!({"name":"@google/gemini-cli", "version":"0.62.0"});
    assert_eq!(
        parse_cli_release(
            &super::GEMINI_CLI_PROFILE,
            &serde_json::to_vec(&body).unwrap()
        )
        .unwrap(),
        "0.62.0"
    );
    body["name"] = serde_json::json!("gemini-cli");
    assert!(parse_cli_release(
        &super::GEMINI_CLI_PROFILE,
        &serde_json::to_vec(&body).unwrap()
    )
    .is_err());
    body["name"] = serde_json::json!("@google/gemini-cli");
    body["version"] = serde_json::json!("0.63.0-preview.1");
    assert!(parse_cli_release(
        &super::GEMINI_CLI_PROFILE,
        &serde_json::to_vec(&body).unwrap()
    )
    .is_err());
}

#[test]
fn grok_preserves_stable_channel_and_all_platform_release_checks() {
    assert_eq!(super::parse_stable_channel(b"1.0.46\n").unwrap(), "1.0.46");
    for bytes in [
        b"<html>1.0.46</html>".as_slice(),
        b"1.0.47-alpha.1",
        b"",
        b"1.0.46+build",
    ] {
        assert!(super::parse_stable_channel(bytes).is_err());
    }
    let spec = &super::XAI_CLI_PROFILE;
    let dependencies = spec
        .platform_targets
        .iter()
        .map(|target| {
            (
                format!("@xai-official/grok-{target}"),
                serde_json::json!("1.0.46"),
            )
        })
        .collect::<serde_json::Map<_, _>>();
    let mut body = serde_json::json!({"name":"@xai-official/grok", "version":"1.0.46", "optionalDependencies":dependencies});
    assert_eq!(
        parse_cli_release(spec, &serde_json::to_vec(&body).unwrap()).unwrap(),
        "1.0.46"
    );
    body["optionalDependencies"]["@xai-official/grok-linux-x64"] = serde_json::json!("1.0.45");
    assert!(parse_cli_release(spec, &serde_json::to_vec(&body).unwrap()).is_err());
}

#[tokio::test]
async fn grok_uses_npm_only_after_stable_fails() {
    let called = AtomicBool::new(false);
    assert_eq!(
        super::fetch_latest_with_fallback(
            || async { Ok("1.0.46".into()) },
            || async {
                called.store(true, Ordering::SeqCst);
                Ok("1.0.47".into())
            }
        )
        .await
        .unwrap(),
        "1.0.46"
    );
    assert!(!called.load(Ordering::SeqCst));
    assert_eq!(
        super::fetch_latest_with_fallback(
            || async { Err(ProfileRefreshError::HttpStatus(503)) },
            || async { Ok("1.0.47".into()) }
        )
        .await
        .unwrap(),
        "1.0.47"
    );
    assert!(matches!(
        super::fetch_latest_with_fallback(
            || async { Err(ProfileRefreshError::HttpStatus(503)) },
            || async { Err(ProfileRefreshError::HttpStatus(502)) }
        )
        .await,
        Err(ProfileRefreshError::AllSourcesFailed { .. })
    ));
}

static REPLICA_VERSION: Mutex<String> = Mutex::new(String::new());
fn replica_version() -> String {
    REPLICA_VERSION.lock().unwrap().clone()
}
fn publish_replica(version: &str) -> Result<(), &'static str> {
    *REPLICA_VERSION.lock().unwrap() = version.into();
    Ok(())
}

#[tokio::test]
async fn a_non_owner_replica_syncs_without_fetching_and_fixed_override_wins() {
    let _guard = test_profile_guard().await;
    publish_replica(TEST_BUILTIN_VERSION).unwrap();
    let replica = CliClientProfileSpec {
        active_version: replica_version,
        publish_version: publish_replica,
        ..TEST_PROFILE
    };
    let runtime = RuntimeState::memory(MemoryRuntimeStateConfig::default());
    refresh_once_with_fetch(&TEST_PROFILE, &runtime, None, true, || async {
        Ok("1.2.0".into())
    })
    .await
    .unwrap();
    assert_eq!(replica_version(), TEST_BUILTIN_VERSION);
    super::sync_cached_profile(&replica, &runtime, None)
        .await
        .unwrap();
    assert_eq!(replica_version(), "1.2.0");
    super::sync_cached_profile(&replica, &runtime, Some("1.0.0"))
        .await
        .unwrap();
    assert_eq!(replica_version(), "1.0.0");
    assert!(runtime
        .kv_get(TEST_PROFILE.cache_key)
        .await
        .unwrap()
        .unwrap()
        .contains("1.2.0"));
}

#[tokio::test]
async fn newer_shared_version_arriving_during_fetch_rejects_stale_publish() {
    let _guard = test_profile_guard().await;
    let runtime = RuntimeState::memory(MemoryRuntimeStateConfig::default());
    let result = refresh_once_with_fetch(&TEST_PROFILE, &runtime, None, true, || async {
        runtime
            .kv_set(
                TEST_PROFILE.cache_key,
                serde_json::to_string(&CachedProfile {
                    version: "1.6.0".into(),
                    verified_at_unix_secs: 1,
                })
                .unwrap(),
                None,
            )
            .await
            .unwrap();
        Ok("1.5.0".into())
    })
    .await;
    assert!(matches!(result, Err(ProfileRefreshError::Rollback)));
    assert_eq!(test_active_version(), "1.6.0");
    assert!(runtime
        .kv_get(TEST_PROFILE.cache_key)
        .await
        .unwrap()
        .unwrap()
        .contains("1.6.0"));
}

#[tokio::test]
async fn corrupt_cache_does_not_block_a_verified_refresh_or_erase_local_state() {
    let _guard = test_profile_guard().await;
    let runtime = RuntimeState::memory(MemoryRuntimeStateConfig::default());
    runtime
        .kv_set(TEST_PROFILE.cache_key, "invalid-json", None)
        .await
        .unwrap();
    assert!(super::sync_cached_profile(&TEST_PROFILE, &runtime, None)
        .await
        .is_err());
    assert_eq!(test_active_version(), TEST_BUILTIN_VERSION);
    assert_eq!(
        refresh_once_with_fetch(&TEST_PROFILE, &runtime, None, true, || async {
            Ok("1.2.0".into())
        })
        .await
        .unwrap(),
        "1.2.0"
    );
}

#[tokio::test]
async fn a_fresh_verified_cache_avoids_a_startup_network_check() {
    let _guard = test_profile_guard().await;
    let runtime = RuntimeState::memory(MemoryRuntimeStateConfig::default());
    runtime
        .kv_set(
            TEST_PROFILE.cache_key,
            serde_json::to_string(&CachedProfile {
                version: "1.2.0".into(),
                verified_at_unix_secs: chrono::Utc::now().timestamp().max(0) as u64,
            })
            .unwrap(),
            None,
        )
        .await
        .unwrap();
    // TEST_PROFILE's URL cannot return metadata; success demonstrates no HTTP fetch.
    assert_eq!(
        super::refresh_once(&TEST_PROFILE, &runtime).await.unwrap(),
        "1.2.0"
    );
}

#[tokio::test]
async fn another_startup_holding_the_release_lock_skips_the_network() {
    let _guard = test_profile_guard().await;
    let runtime = RuntimeState::memory(MemoryRuntimeStateConfig::default());
    let lease = runtime
        .lock_try_acquire(
            "aether:client-profile:refresh:test",
            "other-node",
            Duration::from_secs(120),
        )
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        super::refresh_once(&TEST_PROFILE, &runtime).await.unwrap(),
        TEST_BUILTIN_VERSION
    );
    runtime.lock_release(&lease).await.unwrap();
}

#[test]
fn accepts_only_one_verified_codex_release_for_all_targets() {
    let body = serde_json::json!({
        "name": "@openai/codex",
        "version": "0.200.1",
        "optionalDependencies": {
            "@openai/codex-darwin-arm64": "npm:@openai/codex@0.200.1-darwin-arm64",
            "@openai/codex-darwin-x64": "npm:@openai/codex@0.200.1-darwin-x64",
            "@openai/codex-linux-arm64": "npm:@openai/codex@0.200.1-linux-arm64",
            "@openai/codex-linux-x64": "npm:@openai/codex@0.200.1-linux-x64",
            "@openai/codex-win32-arm64": "npm:@openai/codex@0.200.1-win32-arm64",
            "@openai/codex-win32-x64": "npm:@openai/codex@0.200.1-win32-x64"
        }
    });
    assert_eq!(
        parse_cli_release(&CODEX_CLI_PROFILE, &serde_json::to_vec(&body).unwrap()).unwrap(),
        "0.200.1"
    );
}

#[test]
fn accepts_only_one_verified_claude_code_release_for_all_targets() {
    let mut body = serde_json::json!({
        "name": "@anthropic-ai/claude-code",
        "version": "2.1.286",
        "optionalDependencies": {
            "@anthropic-ai/claude-code-darwin-arm64": "2.1.286",
            "@anthropic-ai/claude-code-darwin-x64": "2.1.286",
            "@anthropic-ai/claude-code-linux-arm64": "2.1.286",
            "@anthropic-ai/claude-code-linux-x64": "2.1.286",
            "@anthropic-ai/claude-code-linux-arm64-musl": "2.1.286",
            "@anthropic-ai/claude-code-linux-x64-musl": "2.1.286",
            "@anthropic-ai/claude-code-win32-arm64": "2.1.286",
            "@anthropic-ai/claude-code-win32-x64": "2.1.286"
        }
    });
    assert_eq!(
        parse_cli_release(
            &CLAUDE_CODE_CLI_PROFILE,
            &serde_json::to_vec(&body).unwrap()
        )
        .unwrap(),
        "2.1.286"
    );

    // 任一平台包与主包版本不一致都视为未完成的发布。
    body["optionalDependencies"]["@anthropic-ai/claude-code-linux-x64-musl"] =
        serde_json::json!("2.1.285");
    assert!(parse_cli_release(
        &CLAUDE_CODE_CLI_PROFILE,
        &serde_json::to_vec(&body).unwrap()
    )
    .is_err());
}

#[test]
fn rejects_incomplete_or_foreign_release() {
    let incomplete = serde_json::json!({
        "name": "@openai/codex",
        "version": "0.200.1",
        "optionalDependencies": {}
    });
    assert!(parse_cli_release(
        &CODEX_CLI_PROFILE,
        &serde_json::to_vec(&incomplete).unwrap()
    )
    .is_err());

    let foreign = serde_json::json!({
        "name": "@openai/codex",
        "version": "2.1.286",
        "optionalDependencies": {
            "@openai/codex-linux-x64": "2.1.286"
        }
    });
    assert!(parse_cli_release(
        &CLAUDE_CODE_CLI_PROFILE,
        &serde_json::to_vec(&foreign).unwrap()
    )
    .is_err());
}

#[test]
fn client_specs_do_not_share_cache_keys_or_env_switches() {
    assert_ne!(
        CODEX_CLI_PROFILE.cache_key,
        CLAUDE_CODE_CLI_PROFILE.cache_key
    );
    assert_ne!(CODEX_CLI_PROFILE.task_key, CLAUDE_CODE_CLI_PROFILE.task_key);
    assert_ne!(
        CODEX_CLI_PROFILE.refresh_env,
        CLAUDE_CODE_CLI_PROFILE.refresh_env
    );
    assert_ne!(
        CODEX_CLI_PROFILE.fixed_version_env,
        CLAUDE_CODE_CLI_PROFILE.fixed_version_env
    );
    assert_eq!(
        CLAUDE_CODE_CLI_PROFILE.fixed_version_env,
        "AETHER_CLAUDE_CODE_CLIENT_VERSION"
    );
}

#[test]
fn refresh_and_fixed_version_environment_policies_are_strict() {
    assert!(!refresh_enabled_from(Some("off")));
    assert!(!refresh_enabled_from(Some(" FALSE ")));
    assert!(refresh_enabled_from(None));
    assert_eq!(
        fixed_version_from(Some(" 0.200.1 ")).as_deref(),
        Some("0.200.1")
    );
    assert!(fixed_version_from(Some("0.200.1-beta.1")).is_none());
    assert!(fixed_version_from(Some("1.2")).is_none());
}

#[test]
fn cached_profile_never_rewinds_active_profile() {
    let cached = CachedProfile {
        version: "0.200.1".to_string(),
        verified_at_unix_secs: 1,
    };
    assert_eq!(
        cached_version_to_restore(&cached, "0.200.0").unwrap(),
        Some("0.200.1".to_string())
    );
    assert_eq!(cached_version_to_restore(&cached, "0.201.0").unwrap(), None);
}

#[tokio::test]
async fn cache_hit_is_restored_without_network_when_refresh_is_disabled() {
    let _guard = test_profile_guard().await;
    let runtime = RuntimeState::memory(MemoryRuntimeStateConfig::default());
    runtime
        .kv_set(
            TEST_PROFILE.cache_key,
            serde_json::to_string(&CachedProfile {
                version: "1.2.0".to_string(),
                verified_at_unix_secs: 1,
            })
            .unwrap(),
            Some(Duration::from_secs(60)),
        )
        .await
        .unwrap();

    let result = refresh_once_with_fetch(&TEST_PROFILE, &runtime, None, false, || async {
        Err(ProfileRefreshError::HttpStatus(599))
    })
    .await
    .unwrap();

    assert_eq!(result, "1.2.0");
    assert_eq!(test_active_version(), "1.2.0");
}

#[tokio::test]
async fn successful_refresh_publishes_and_caches_profile() {
    let _guard = test_profile_guard().await;
    let runtime = RuntimeState::memory(MemoryRuntimeStateConfig::default());
    let result = refresh_once_with_fetch(&TEST_PROFILE, &runtime, None, true, || async {
        Ok("1.3.0".to_string())
    })
    .await
    .unwrap();

    assert_eq!(result, "1.3.0");
    assert_eq!(test_active_version(), "1.3.0");
    let cached = runtime
        .kv_get(TEST_PROFILE.cache_key)
        .await
        .unwrap()
        .expect("cached profile");
    let cached = serde_json::from_str::<CachedProfile>(&cached).unwrap();
    assert_eq!(cached.version, "1.3.0");
}

#[tokio::test]
async fn refresh_failure_keeps_previous_profile() {
    let _guard = test_profile_guard().await;
    let runtime = RuntimeState::memory(MemoryRuntimeStateConfig::default());
    let result = refresh_once_with_fetch(&TEST_PROFILE, &runtime, None, true, || async {
        Err(ProfileRefreshError::HttpStatus(503))
    })
    .await;

    assert!(matches!(result, Err(ProfileRefreshError::HttpStatus(503))));
    assert_eq!(test_active_version(), TEST_BUILTIN_VERSION);
}

#[tokio::test]
async fn fixed_version_override_skips_network_and_publishes_profile() {
    let _guard = test_profile_guard().await;
    let runtime = RuntimeState::memory(MemoryRuntimeStateConfig::default());
    let fetch_called = AtomicBool::new(false);
    let result = refresh_once_with_fetch(&TEST_PROFILE, &runtime, Some("1.5.0"), true, || async {
        fetch_called.store(true, Ordering::SeqCst);
        Ok("1.6.0".to_string())
    })
    .await
    .unwrap();

    assert_eq!(result, "1.5.0");
    assert!(!fetch_called.load(Ordering::SeqCst));
    assert_eq!(test_active_version(), "1.5.0");
}

#[tokio::test]
async fn rollback_is_rejected_without_replacing_profile() {
    let _guard = test_profile_guard().await;
    (TEST_PROFILE.publish_version)("1.5.0").unwrap();
    let runtime = RuntimeState::memory(MemoryRuntimeStateConfig::default());
    let result = refresh_once_with_fetch(&TEST_PROFILE, &runtime, None, true, || async {
        Ok("1.4.9".to_string())
    })
    .await;

    assert!(matches!(result, Err(ProfileRefreshError::Rollback)));
    assert_eq!(test_active_version(), "1.5.0");
}
