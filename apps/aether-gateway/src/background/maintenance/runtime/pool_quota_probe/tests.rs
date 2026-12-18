use super::*;
use std::sync::atomic::{AtomicUsize, Ordering};

use aether_runtime_state::MemoryRuntimeStateConfig;
use serde_json::json;
use tokio::sync::Notify;

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn pool_quota_probe_local_coalesces_before_spawn_and_keeps_one_follow_up() {
    let coordinator = Arc::new(PoolQuotaProbeReplenishCoordinator::new(8));
    let runtime = Arc::new(RuntimeState::memory(MemoryRuntimeStateConfig::default()));
    let probe_calls = Arc::new(AtomicUsize::new(0));
    let release_calls = Arc::new(AtomicUsize::new(0));
    let started = Arc::new(Notify::new());
    let finish_first = Arc::new(Notify::new());
    let leader = coordinator
        .spawn("provider".to_string(), {
            let runtime = Arc::clone(&runtime);
            let probe_calls = Arc::clone(&probe_calls);
            let release_calls = Arc::clone(&release_calls);
            let started = Arc::clone(&started);
            let finish_first = Arc::clone(&finish_first);
            move || {
                let runtime = Arc::clone(&runtime);
                let probe_calls = Arc::clone(&probe_calls);
                let release_calls = Arc::clone(&release_calls);
                let started = Arc::clone(&started);
                let finish_first = Arc::clone(&finish_first);
                async move {
                    run_pool_quota_probe_replenish_with(
                        runtime.as_ref(),
                        "provider",
                        || async {
                            if probe_calls.fetch_add(1, Ordering::AcqRel) == 0 {
                                started.notify_one();
                                finish_first.notified().await;
                            }
                            Ok(PoolQuotaProbeRunSummary::empty())
                        },
                        |lease| {
                            release_calls.fetch_add(1, Ordering::AcqRel);
                            release_pool_quota_probe_burst_trigger_lock(
                                runtime.as_ref(),
                                Some(lease),
                            )
                        },
                    )
                    .await;
                }
            }
        })
        .expect("one leader");
    tokio::time::timeout(Duration::from_secs(2), started.notified())
        .await
        .expect("first probe starts");
    let barrier = Arc::new(tokio::sync::Barrier::new(65));
    let mut triggers = tokio::task::JoinSet::new();
    for _ in 0..64 {
        let coordinator = Arc::clone(&coordinator);
        let barrier = Arc::clone(&barrier);
        triggers.spawn(async move {
            barrier.wait().await;
            assert!(coordinator
                .spawn("provider".to_string(), || async {
                    panic!("a duplicate trigger must not spawn work")
                })
                .is_none());
        });
    }
    barrier.wait().await;
    while let Some(result) = triggers.join_next().await {
        result.expect("concurrent trigger");
    }
    assert_eq!(coordinator.snapshot().started_total, 1);
    assert_eq!(coordinator.snapshot().coalesced_total, 64);
    assert_eq!(probe_calls.load(Ordering::Acquire), 1);
    assert!(
        !runtime
            .kv_exists(&probe_burst_pending_key("provider"))
            .await
            .expect("pending read"),
        "local duplicates must not each write Redis pending while the leader is running"
    );
    finish_first.notify_one();
    tokio::time::timeout(Duration::from_secs(2), leader)
        .await
        .expect("leader finishes")
        .expect("leader task");
    assert_eq!(probe_calls.load(Ordering::Acquire), 2);
    assert_eq!(
        release_calls.load(Ordering::Acquire),
        2,
        "64 retriggers produce one additional Redis lock/drain cycle"
    );
    assert_eq!(coordinator.snapshot().active, 0);
}

#[tokio::test]
async fn pool_quota_probe_local_different_providers_run_independently() {
    let coordinator = Arc::new(PoolQuotaProbeReplenishCoordinator::new(2));
    let started = Arc::new(tokio::sync::Semaphore::new(0));
    let finish = Arc::new(tokio::sync::Semaphore::new(0));
    let mut tasks = Vec::new();
    for provider_id in ["provider-a", "provider-b"] {
        tasks.push(
            coordinator
                .spawn(provider_id.to_string(), {
                    let started = Arc::clone(&started);
                    let finish = Arc::clone(&finish);
                    move || {
                        let started = Arc::clone(&started);
                        let finish = Arc::clone(&finish);
                        async move {
                            started.add_permits(1);
                            finish.acquire().await.expect("finish signal").forget();
                        }
                    }
                })
                .expect("independent provider leader"),
        );
    }
    tokio::time::timeout(Duration::from_secs(2), started.acquire_many(2))
        .await
        .expect("both providers start")
        .expect("started permits")
        .forget();
    assert_eq!(coordinator.snapshot().active, 2);
    finish.add_permits(2);
    for task in tasks {
        task.await.expect("provider finishes");
    }
    assert_eq!(coordinator.snapshot().active, 0);
}

#[test]
fn pool_quota_probe_local_exit_handoff_keeps_exactly_one_owner() {
    let coordinator = Arc::new(PoolQuotaProbeReplenishCoordinator::new(1));
    for _ in 0..100 {
        let mut first = coordinator
            .request("provider".to_string())
            .expect("first owner");
        assert!(first.next_pass());
        let barrier = Arc::new(std::sync::Barrier::new(2));
        let (mut first, continues, replacement) = std::thread::scope(|scope| {
            let first_barrier = Arc::clone(&barrier);
            let exit = scope.spawn(move || {
                first_barrier.wait();
                let continues = first.next_pass();
                (first, continues)
            });
            let trigger = scope.spawn(|| {
                barrier.wait();
                coordinator.request("provider".to_string())
            });
            let (first, continues) = exit.join().expect("exit thread");
            (first, continues, trigger.join().expect("trigger thread"))
        });
        assert_ne!(
            continues,
            replacement.is_some(),
            "the signal is consumed by exactly one owner"
        );
        assert_eq!(coordinator.snapshot().active, 1);
        if continues {
            assert!(!first.next_pass());
        }
        drop(first);
        if replacement.is_some() {
            assert_eq!(
                coordinator.snapshot().active,
                1,
                "old cleanup must not delete the replacement"
            );
        }
        drop(replacement);
        assert_eq!(coordinator.snapshot().active, 0);
    }
}

#[tokio::test]
async fn pool_quota_probe_local_abort_and_panic_release_admission() {
    let coordinator = Arc::new(PoolQuotaProbeReplenishCoordinator::new(1));
    let unpolled = coordinator
        .spawn("provider".to_string(), || async {
            std::future::pending::<()>().await;
        })
        .expect("unpolled owner");
    unpolled.abort();
    assert!(unpolled.await.expect_err("aborted").is_cancelled());
    assert_eq!(coordinator.snapshot().active, 0);

    let started = Arc::new(Notify::new());
    let running = coordinator
        .spawn("provider".to_string(), {
            let started = Arc::clone(&started);
            move || {
                let started = Arc::clone(&started);
                async move {
                    started.notify_one();
                    std::future::pending::<()>().await;
                }
            }
        })
        .expect("running owner");
    started.notified().await;
    assert!(coordinator.request("provider".to_string()).is_none());
    running.abort();
    assert!(running.await.expect_err("aborted").is_cancelled());
    assert_eq!(coordinator.snapshot().active, 0);

    let panicked = coordinator
        .spawn("provider".to_string(), || async {
            panic!("probe panicked")
        })
        .expect("panic owner");
    assert!(panicked.await.expect_err("probe panic").is_panic());
    assert_eq!(coordinator.snapshot().active, 0);
    coordinator
        .spawn("provider".to_string(), || std::future::ready(()))
        .expect("later trigger can run")
        .await
        .expect("recovered probe");
    assert_eq!(coordinator.snapshot().active, 0);
}

#[test]
fn pool_quota_probe_local_capacity_is_bounded_and_completed_keys_are_removed() {
    let coordinator = Arc::new(PoolQuotaProbeReplenishCoordinator::new(2));
    let first = coordinator.request("a".to_string()).expect("first");
    let second = coordinator.request("b".to_string()).expect("second");
    assert!(coordinator.request("c".to_string()).is_none());
    assert!(coordinator.request("a".to_string()).is_none());
    assert_eq!(coordinator.snapshot().capacity_rejected_total, 1);
    assert_eq!(coordinator.snapshot().coalesced_total, 1);
    drop(first);
    let replacement = coordinator
        .request("c".to_string())
        .expect("freed capacity");
    drop((second, replacement));
    for index in 0..1000 {
        drop(
            coordinator
                .request(format!("provider-{index}"))
                .expect("new provider"),
        );
        assert_eq!(coordinator.snapshot().active, 0);
    }
    assert_eq!(coordinator.snapshot().started_total, 1003);
}

#[tokio::test]
async fn pool_quota_probe_local_state_clones_share_only_the_same_runtime_binding() {
    let state = AppState::new().expect("state");
    let cloned = state.clone();
    assert!(Arc::ptr_eq(
        &state.pool_quota_probe_replenish,
        &cloned.pool_quota_probe_replenish
    ));
    let rebound_same = cloned.with_runtime_state(Arc::clone(&state.runtime_state));
    assert!(Arc::ptr_eq(
        &state.pool_quota_probe_replenish,
        &rebound_same.pool_quota_probe_replenish
    ));
    let rebound = state
        .clone()
        .with_runtime_state(Arc::new(RuntimeState::memory(
            MemoryRuntimeStateConfig::default(),
        )));
    assert!(!Arc::ptr_eq(
        &state.pool_quota_probe_replenish,
        &rebound.pool_quota_probe_replenish
    ));
    let first = state
        .pool_quota_probe_replenish
        .request("provider".to_string())
        .expect("first runtime");
    assert!(rebound_same
        .pool_quota_probe_replenish
        .request("provider".to_string())
        .is_none());
    let second = rebound
        .pool_quota_probe_replenish
        .request("provider".to_string())
        .expect("other runtime is independent");
    drop((first, second));
}

#[tokio::test]
async fn pool_quota_probe_replenish_rechecks_remote_pending_after_unlock() {
    let runtime = Arc::new(RuntimeState::memory(MemoryRuntimeStateConfig::default()));
    let first = Arc::new(PoolQuotaProbeReplenishCoordinator::new(1));
    let second = Arc::new(PoolQuotaProbeReplenishCoordinator::new(1));
    let before_unlock = Arc::new(Notify::new());
    let finish_unlock = Arc::new(Notify::new());
    let first_probes = Arc::new(AtomicUsize::new(0));
    let first_releases = Arc::new(AtomicUsize::new(0));
    let first_task = first
        .spawn("provider".to_string(), {
            let runtime = Arc::clone(&runtime);
            let before_unlock = Arc::clone(&before_unlock);
            let finish_unlock = Arc::clone(&finish_unlock);
            let first_probes = Arc::clone(&first_probes);
            let first_releases = Arc::clone(&first_releases);
            move || {
                let runtime = Arc::clone(&runtime);
                let before_unlock = Arc::clone(&before_unlock);
                let finish_unlock = Arc::clone(&finish_unlock);
                let first_probes = Arc::clone(&first_probes);
                let first_releases = Arc::clone(&first_releases);
                async move {
                    run_pool_quota_probe_replenish_with(
                        runtime.as_ref(),
                        "provider",
                        || {
                            first_probes.fetch_add(1, Ordering::AcqRel);
                            std::future::ready(Ok(PoolQuotaProbeRunSummary::empty()))
                        },
                        |lease| {
                            let runtime = Arc::clone(&runtime);
                            let before_unlock = Arc::clone(&before_unlock);
                            let finish_unlock = Arc::clone(&finish_unlock);
                            let first_release = first_releases.fetch_add(1, Ordering::AcqRel) == 0;
                            async move {
                                if first_release {
                                    before_unlock.notify_one();
                                    finish_unlock.notified().await;
                                }
                                release_pool_quota_probe_burst_trigger_lock(
                                    runtime.as_ref(),
                                    Some(lease),
                                )
                                .await;
                            }
                        },
                    )
                    .await;
                }
            }
        })
        .expect("first instance leader");
    tokio::time::timeout(Duration::from_secs(2), before_unlock.notified())
        .await
        .expect("first instance drained but still owns Redis lease");
    assert_eq!(first_probes.load(Ordering::Acquire), 1);
    assert!(!runtime
        .kv_exists(&probe_burst_pending_key("provider"))
        .await
        .expect("drained pending"));
    let second_task = second
        .spawn("provider".to_string(), {
            let runtime = Arc::clone(&runtime);
            move || {
                let runtime = Arc::clone(&runtime);
                async move {
                    run_pool_quota_probe_replenish_with(
                        runtime.as_ref(),
                        "provider",
                        || async {
                            panic!(
                                "second instance must not consume pending without the Redis lease"
                            )
                        },
                        |lease| {
                            release_pool_quota_probe_burst_trigger_lock(
                                runtime.as_ref(),
                                Some(lease),
                            )
                        },
                    )
                    .await;
                }
            }
        })
        .expect("independent second instance leader");
    second_task
        .await
        .expect("second instance leaves pending for the current owner");
    assert_eq!(second.snapshot().active, 0);
    assert!(runtime
        .kv_exists(&probe_burst_pending_key("provider"))
        .await
        .expect("new pending signal"));
    finish_unlock.notify_one();
    tokio::time::timeout(Duration::from_secs(2), first_task)
        .await
        .expect("handoff drains")
        .expect("first instance finishes");
    assert_eq!(
        first_probes.load(Ordering::Acquire),
        2,
        "the cross-instance exit signal must trigger a second probe"
    );
    assert_eq!(first_releases.load(Ordering::Acquire), 2);
    assert_eq!(first.snapshot().active, 0);
    assert!(!runtime
        .kv_exists(&probe_burst_pending_key("provider"))
        .await
        .expect("all pending consumed"));
    let lease = acquire_pool_quota_probe_burst_trigger_lock(runtime.as_ref(), "provider").await;
    assert!(lease.is_some(), "the replacement Redis lease is released");
    release_pool_quota_probe_burst_trigger_lock(runtime.as_ref(), lease).await;
}

#[tokio::test]
async fn pool_quota_probe_replenish_public_spawn_returns_none_for_merged_triggers() {
    let repository = Arc::new(
        aether_data_runtime::repository::provider_catalog::InMemoryProviderCatalogReadRepository::seed(
            Vec::new(),
            Vec::new(),
            Vec::new(),
        ),
    );
    let state = AppState::new().expect("state").with_data_state_for_tests(
        crate::data::GatewayDataState::with_provider_catalog_repository_for_tests(repository),
    );
    let leader =
        spawn_pool_quota_probe_replenish_for_request(state.clone(), "provider".to_string())
            .expect("leader handle");
    for _ in 0..64 {
        assert!(spawn_pool_quota_probe_replenish_for_request(
            state.clone(),
            "provider".to_string()
        )
        .is_none());
    }
    leader.await.expect("leader completes");
    assert_eq!(state.pool_quota_probe_replenish.snapshot().started_total, 1);
    assert_eq!(
        state.pool_quota_probe_replenish.snapshot().coalesced_total,
        64
    );
    assert_eq!(state.pool_quota_probe_replenish.snapshot().active, 0);
    spawn_pool_quota_probe_replenish_for_request(state.clone(), "provider".to_string())
        .expect("later leader handle")
        .await
        .expect("later leader finishes");
}

#[test]
fn worker_error_score_reason_drops_runtime_error_details() {
    let secret = "postgresql://admin:db-secret@db.internal/aether; Authorization: Bearer quota-secret; https://user:password@upstream.test/quota?q=secret";
    let patch =
        pool_quota_probe_worker_error_score_reason(&GatewayError::Internal(secret.to_string()));
    let serialized = patch.to_string();

    assert_eq!(patch["last_probe"]["status"], "worker_error");
    assert_eq!(patch["last_probe"]["category"], "worker_error");
    assert_eq!(
        patch["last_probe"]["message"],
        "Provider quota probe worker failed"
    );
    for sensitive in [
        "db-secret",
        "quota-secret",
        "user:password",
        "db.internal",
        "upstream.test",
    ] {
        assert!(!serialized.contains(sensitive));
    }
}

fn key(id: &str, provider_id: &str, upstream_metadata: Option<Value>) -> StoredProviderCatalogKey {
    let mut key = StoredProviderCatalogKey::new(
        id.to_string(),
        provider_id.to_string(),
        id.to_string(),
        "oauth".to_string(),
        None,
        true,
    )
    .expect("key should build");
    key.upstream_metadata = upstream_metadata;
    key
}

#[test]
fn selects_stale_probe_keys_by_oldest_anchor() {
    let keys = vec![
        key(
            "fresh",
            "provider-1",
            Some(json!({ "codex": { "updated_at": 1_990 } })),
        ),
        key(
            "old",
            "provider-1",
            Some(json!({ "codex": { "updated_at": 1_000 } })),
        ),
        key("never", "provider-1", None),
        key(
            "stamped",
            "provider-1",
            Some(json!({ "codex": { "updated_at": 900 } })),
        ),
    ];
    let stamps = BTreeMap::from([("stamped".to_string(), 1_950)]);

    let selected = select_pool_quota_probe_key_ids(&keys, "codex", 2_000, 600, &stamps, 2);

    assert_eq!(selected, vec!["never".to_string(), "old".to_string()]);
}

#[test]
fn quota_markers_in_429_probe_results_are_hard_exhaustion() {
    assert_eq!(
        probe_result_hard_state(&json!({
            "status": "rate_limited",
            "status_code": 429,
            "message": "RESOURCE_EXHAUSTED: quota exceeded"
        })),
        Some(PoolMemberHardState::QuotaExhausted)
    );
    assert_eq!(
        probe_result_hard_state(&json!({
            "status": "rate_limited",
            "status_code": 429,
            "message": "temporary rate limit"
        })),
        Some(PoolMemberHardState::Cooldown)
    );
}

fn score(
    member_id: &str,
    hard_state: PoolMemberHardState,
    probe_status: PoolMemberProbeStatus,
    last_probe_success_at: Option<u64>,
    last_probe_attempt_at: Option<u64>,
) -> StoredPoolMemberScore {
    score_with_value(
        member_id,
        hard_state,
        probe_status,
        last_probe_success_at,
        last_probe_attempt_at,
        1.0,
    )
}

fn score_with_value(
    member_id: &str,
    hard_state: PoolMemberHardState,
    probe_status: PoolMemberProbeStatus,
    last_probe_success_at: Option<u64>,
    last_probe_attempt_at: Option<u64>,
    score_value: f64,
) -> StoredPoolMemberScore {
    StoredPoolMemberScore {
        id: format!("score-{member_id}"),
        pool_kind: POOL_KIND_PROVIDER_KEY_POOL.to_string(),
        pool_id: "provider-1".to_string(),
        member_kind: "provider_api_key".to_string(),
        member_id: member_id.to_string(),
        capability: "account".to_string(),
        scope_kind: "account".to_string(),
        scope_id: None,
        score: score_value,
        hard_state,
        score_version: 1,
        score_reason: json!({}),
        last_ranked_at: None,
        last_scheduled_at: None,
        last_success_at: None,
        last_failure_at: None,
        failure_count: 0,
        last_probe_attempt_at,
        last_probe_success_at,
        last_probe_failure_at: None,
        probe_failure_count: 0,
        probe_status,
        updated_at: 0,
    }
}

#[test]
fn active_probe_target_uses_larger_of_percent_and_count() {
    assert_eq!(pool_quota_probe_target_count(10, Some(20.0), None), 2);
    assert_eq!(pool_quota_probe_target_count(10, Some(20.0), Some(5)), 5);
    assert_eq!(pool_quota_probe_target_count(3, Some(80.0), Some(10)), 3);
}

#[test]
fn pool_quota_probe_auto_interval_tracks_request_pressure() {
    let idle = ProviderPoolDemandSnapshot {
        in_flight: 0,
        ema_in_flight: 0.0,
        desired_hot: 2,
        sampled_at_unix_ms: 0,
    };
    assert_eq!(
        pool_quota_probe_auto_interval_seconds(&idle),
        POOL_QUOTA_PROBE_AUTO_MAX_INTERVAL_SECONDS
    );

    let active = ProviderPoolDemandSnapshot {
        in_flight: 1,
        ema_in_flight: 1.0,
        desired_hot: 2,
        sampled_at_unix_ms: 0,
    };
    assert!(
        pool_quota_probe_auto_interval_seconds(&active)
            < POOL_QUOTA_PROBE_AUTO_MAX_INTERVAL_SECONDS
    );

    let saturated = ProviderPoolDemandSnapshot {
        in_flight: 128,
        ema_in_flight: 128.0,
        desired_hot: 128,
        sampled_at_unix_ms: 0,
    };
    assert_eq!(
        pool_quota_probe_auto_interval_seconds(&saturated),
        POOL_QUOTA_PROBE_AUTO_MIN_INTERVAL_SECONDS
    );
}

#[test]
fn selects_only_pool_out_keys_to_fill_active_probe_target() {
    let key_ids = vec![
        "active".to_string(),
        "never".to_string(),
        "stale".to_string(),
        "banned".to_string(),
    ];
    let active_member_ids = vec!["active".to_string()]
        .into_iter()
        .collect::<BTreeSet<_>>();
    let scores = BTreeMap::from([
        (
            "active".to_string(),
            score(
                "active",
                PoolMemberHardState::Available,
                PoolMemberProbeStatus::Ok,
                Some(1_900),
                Some(1_900),
            ),
        ),
        (
            "stale".to_string(),
            score(
                "stale",
                PoolMemberHardState::Available,
                PoolMemberProbeStatus::Failed,
                None,
                Some(500),
            ),
        ),
        (
            "banned".to_string(),
            score(
                "banned",
                PoolMemberHardState::Banned,
                PoolMemberProbeStatus::Failed,
                None,
                Some(1_800),
            ),
        ),
    ]);

    let selected = select_pool_quota_probe_ids_for_active_target(
        &key_ids,
        &active_member_ids,
        &scores,
        false,
        3,
        10,
    );

    assert_eq!(selected, vec!["never".to_string(), "stale".to_string()]);
}

#[test]
fn active_probe_target_prefers_latest_successful_self_check_when_enabled() {
    let key_ids = vec![
        "older".to_string(),
        "latest".to_string(),
        "unchecked".to_string(),
        "failed".to_string(),
    ];
    let active_member_ids = BTreeSet::new();
    let mut older = score_with_value(
        "older",
        PoolMemberHardState::Available,
        PoolMemberProbeStatus::Ok,
        Some(100),
        Some(100),
        9.0,
    );
    older.score_reason = json!({
        "last_self_check": {
            "source": "account_self_check",
            "status": "success",
            "attempted_at": 100
        }
    });
    let mut latest = score_with_value(
        "latest",
        PoolMemberHardState::Available,
        PoolMemberProbeStatus::Ok,
        Some(200),
        Some(200),
        1.0,
    );
    latest.score_reason = json!({
        "last_self_check": {
            "source": "account_self_check",
            "status": "success",
            "attempted_at": 200
        }
    });
    let unchecked = score_with_value(
        "unchecked",
        PoolMemberHardState::Available,
        PoolMemberProbeStatus::Never,
        None,
        None,
        99.0,
    );
    let mut failed = score_with_value(
        "failed",
        PoolMemberHardState::Available,
        PoolMemberProbeStatus::Failed,
        None,
        Some(300),
        100.0,
    );
    failed.score_reason = json!({
        "last_self_check": {
            "source": "account_self_check",
            "status": "failed",
            "attempted_at": 300
        }
    });
    let scores = BTreeMap::from([
        ("older".to_string(), older),
        ("latest".to_string(), latest),
        ("unchecked".to_string(), unchecked),
        ("failed".to_string(), failed),
    ]);

    let selected = select_pool_quota_probe_ids_for_active_target(
        &key_ids,
        &active_member_ids,
        &scores,
        true,
        1,
        10,
    );

    assert_eq!(selected, vec!["latest".to_string()]);
}

#[test]
fn active_probe_target_uses_unchecked_keys_when_self_check_history_is_missing() {
    let key_ids = vec!["fresh".to_string(), "latest".to_string()];
    let active_member_ids = BTreeSet::new();
    let mut latest = score_with_value(
        "latest",
        PoolMemberHardState::Available,
        PoolMemberProbeStatus::Ok,
        Some(200),
        Some(200),
        1.0,
    );
    latest.score_reason = json!({
        "last_self_check": {
            "source": "account_self_check",
            "status": "success",
            "attempted_at": 200
        }
    });
    let scores = BTreeMap::from([("latest".to_string(), latest)]);

    let selected = select_pool_quota_probe_ids_for_active_target(
        &key_ids,
        &active_member_ids,
        &scores,
        true,
        2,
        10,
    );

    assert_eq!(selected, vec!["latest".to_string(), "fresh".to_string()]);
}

#[test]
fn active_probe_target_does_not_expire_confirmed_accounts_by_time() {
    let key_ids = vec!["old_success".to_string(), "candidate".to_string()];
    let active_member_ids = vec!["old_success".to_string()]
        .into_iter()
        .collect::<BTreeSet<_>>();
    let scores = BTreeMap::from([(
        "old_success".to_string(),
        score(
            "old_success",
            PoolMemberHardState::Available,
            PoolMemberProbeStatus::Ok,
            Some(10),
            Some(10),
        ),
    )]);

    let selected = select_pool_quota_probe_ids_for_active_target(
        &key_ids,
        &active_member_ids,
        &scores,
        false,
        1,
        10,
    );

    assert!(selected.is_empty());
}

#[test]
fn active_probe_members_drop_only_when_missing_or_explicitly_unusable() {
    let key_ids = vec![
        "kept".to_string(),
        "cooldown".to_string(),
        "unknown".to_string(),
    ];
    let active_member_ids = vec![
        "kept".to_string(),
        "cooldown".to_string(),
        "missing".to_string(),
        "unknown".to_string(),
    ]
    .into_iter()
    .collect::<BTreeSet<_>>();
    let scores = BTreeMap::from([
        (
            "kept".to_string(),
            score(
                "kept",
                PoolMemberHardState::Available,
                PoolMemberProbeStatus::Ok,
                Some(2_000),
                Some(2_000),
            ),
        ),
        (
            "cooldown".to_string(),
            score(
                "cooldown",
                PoolMemberHardState::Cooldown,
                PoolMemberProbeStatus::Failed,
                Some(1_000),
                Some(2_000),
            ),
        ),
        (
            "unknown".to_string(),
            score(
                "unknown",
                PoolMemberHardState::Unknown,
                PoolMemberProbeStatus::Never,
                None,
                None,
            ),
        ),
    ]);

    let (retained, removed) =
        prune_pool_quota_probe_active_member_ids(&key_ids, &active_member_ids, &scores);

    assert_eq!(
        retained,
        vec!["kept".to_string(), "unknown".to_string()]
            .into_iter()
            .collect::<BTreeSet<_>>()
    );
    assert_eq!(removed, vec!["cooldown".to_string(), "missing".to_string()]);
}

#[test]
fn active_probe_base_trim_removes_lowest_ranked_extra_members() {
    let active_member_ids = vec!["kept".to_string(), "dropped".to_string()]
        .into_iter()
        .collect::<BTreeSet<_>>();
    let scores = BTreeMap::from([
        (
            "kept".to_string(),
            score_with_value(
                "kept",
                PoolMemberHardState::Available,
                PoolMemberProbeStatus::Ok,
                Some(2_000),
                Some(2_000),
                9.0,
            ),
        ),
        (
            "dropped".to_string(),
            score_with_value(
                "dropped",
                PoolMemberHardState::Available,
                PoolMemberProbeStatus::Ok,
                Some(2_000),
                Some(2_000),
                1.0,
            ),
        ),
    ]);

    let trimmed = trim_pool_quota_probe_active_member_ids_to_target(&active_member_ids, &scores, 1);

    assert_eq!(trimmed, vec!["dropped".to_string()]);
}

#[test]
fn active_probe_target_keeps_existing_members_even_if_pool_out_scores_higher() {
    let key_ids = vec!["kept".to_string(), "candidate".to_string()];
    let active_member_ids = vec!["kept".to_string()]
        .into_iter()
        .collect::<BTreeSet<_>>();
    let scores = BTreeMap::from([
        (
            "kept".to_string(),
            score_with_value(
                "kept",
                PoolMemberHardState::Available,
                PoolMemberProbeStatus::Ok,
                Some(2_000),
                Some(2_000),
                0.1,
            ),
        ),
        (
            "candidate".to_string(),
            score_with_value(
                "candidate",
                PoolMemberHardState::Available,
                PoolMemberProbeStatus::Never,
                None,
                None,
                9.0,
            ),
        ),
    ]);

    let selected = select_pool_quota_probe_ids_for_active_target(
        &key_ids,
        &active_member_ids,
        &scores,
        false,
        1,
        10,
    );

    assert!(selected.is_empty());
}

#[test]
fn parses_quota_updated_at_seconds_and_milliseconds() {
    assert_eq!(
        provider_pool_quota_metadata_updated_at(
            Some(&json!({ "codex": { "updated_at": 1_700_000_000 } })),
            "codex"
        ),
        Some(1_700_000_000)
    );
    assert_eq!(
        provider_pool_quota_metadata_updated_at(
            Some(&json!({ "kiro": { "updated_at": 1_700_000_000_000_u64 } })),
            "kiro"
        ),
        Some(1_700_000_000)
    );
}
