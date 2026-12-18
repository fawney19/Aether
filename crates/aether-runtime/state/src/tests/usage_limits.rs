use super::*;

#[tokio::test]
async fn runtime_backends_share_atomic_sliding_usage_limit_contract() {
    let memory = RuntimeState::memory(MemoryRuntimeStateConfig::default());
    assert_sliding_usage_limit_contract(&memory).await;
    assert_concurrent_usage_limit_cap(&memory).await;

    let Some((_redis, redis_runtime)) = redis_runtime_for_test("usage-limits").await else {
        return;
    };
    assert_sliding_usage_limit_contract(&redis_runtime).await;
    assert_concurrent_usage_limit_cap(&redis_runtime).await;
}

#[tokio::test]
async fn runtime_backends_share_short_remaining_usage_limit_retention_contract() {
    let memory = RuntimeState::memory(MemoryRuntimeStateConfig::default());
    let redis = redis_runtime_for_test("usage-limit-retention").await;
    let rules = [UsageLimitRule {
        key: "usage:{retention-user}:period-bucket",
        limit: 1,
        window_seconds: 60,
        retention_seconds: 1,
    }];

    assert_usage_limit_retention_seed(&memory, &rules).await;
    if let Some((_, redis_runtime)) = &redis {
        assert_usage_limit_retention_seed(redis_runtime, &rules).await;
    }

    // Redis deliberately adds one second of expiry grace to the requested retention.
    tokio::time::sleep(Duration::from_millis(2_200)).await;

    assert_usage_limit_retention_expired(&memory, &rules).await;
    if let Some((_, redis_runtime)) = &redis {
        assert_usage_limit_retention_expired(redis_runtime, &rules).await;
    }
}

async fn assert_sliding_usage_limit_contract(runtime: &RuntimeState) {
    let rules = [
        UsageLimitRule {
            key: "usage:{shared-user}:short",
            limit: 2,
            window_seconds: 10,
            retention_seconds: 10,
        },
        UsageLimitRule {
            key: "usage:{shared-user}:long",
            limit: 1,
            window_seconds: 60,
            retention_seconds: 60,
        },
    ];
    let consume = |event_id, now_unix_ms, rules| UsageLimitInput {
        rules,
        event_id,
        now_unix_ms,
    };

    assert_eq!(
        runtime
            .check_and_consume_usage_limits(consume("event-1", 100_000, &rules))
            .await
            .expect("first event"),
        UsageLimitCheck::Allowed
    );
    assert_eq!(
        runtime
            .check_and_consume_usage_limits(consume("event-1", 101_000, &rules))
            .await
            .expect("idempotent replay"),
        UsageLimitCheck::Allowed
    );
    assert_eq!(
        runtime
            .check_and_consume_usage_limits(consume("event-2", 105_000, &rules))
            .await
            .expect("long window rejection"),
        UsageLimitCheck::Rejected {
            rule_index: 1,
            limit: 1,
            retry_after: 55,
        }
    );

    assert_eq!(
        runtime
            .check_and_consume_usage_limits(consume("event-3", 105_000, &rules[..1]))
            .await
            .expect("rejection must leave short rule untouched"),
        UsageLimitCheck::Allowed
    );
    assert_eq!(
        runtime
            .check_and_consume_usage_limits(consume("event-4", 109_000, &rules[..1]))
            .await
            .expect("short rule rejection"),
        UsageLimitCheck::Rejected {
            rule_index: 0,
            limit: 2,
            retry_after: 1,
        }
    );
    assert_eq!(
        runtime
            .check_and_consume_usage_limits(consume("event-4", 110_000, &rules[..1]))
            .await
            .expect("event at cutoff expires"),
        UsageLimitCheck::Allowed
    );

    let qps = [UsageLimitRule {
        key: "usage:{shared-user}:qps",
        limit: 1,
        window_seconds: 1,
        retention_seconds: 1,
    }];
    assert_eq!(
        runtime
            .check_and_consume_usage_limits(consume("qps-1", 200_900, &qps))
            .await
            .expect("first qps event"),
        UsageLimitCheck::Allowed
    );
    assert_eq!(
        runtime
            .check_and_consume_usage_limits(consume("qps-2", 201_100, &qps))
            .await
            .expect("subsecond qps rejection"),
        UsageLimitCheck::Rejected {
            rule_index: 0,
            limit: 1,
            retry_after: 1,
        }
    );
    assert_eq!(
        runtime
            .check_and_consume_usage_limits(consume("qps-2", 201_900, &qps))
            .await
            .expect("qps event at cutoff"),
        UsageLimitCheck::Allowed
    );

    runtime
        .release_usage_limits(UsageLimitReleaseInput {
            rules: &qps,
            event_id: "qps-2",
        })
        .await
        .expect("release consumed qps event");
    assert_eq!(
        runtime
            .check_and_consume_usage_limits(consume("qps-3", 201_900, &qps))
            .await
            .expect("released qps capacity should be reusable"),
        UsageLimitCheck::Allowed
    );
    runtime
        .release_usage_limits(UsageLimitReleaseInput {
            rules: &qps,
            event_id: "qps-2",
        })
        .await
        .expect("release should be idempotent");
}

async fn assert_usage_limit_retention_seed(runtime: &RuntimeState, rules: &[UsageLimitRule<'_>]) {
    assert_eq!(
        runtime
            .check_and_consume_usage_limits(UsageLimitInput {
                rules,
                event_id: "period-event-1",
                now_unix_ms: 100_000,
            })
            .await
            .expect("seed short-retention period bucket"),
        UsageLimitCheck::Allowed
    );
}

async fn assert_usage_limit_retention_expired(
    runtime: &RuntimeState,
    rules: &[UsageLimitRule<'_>],
) {
    assert_eq!(
        runtime
            .check_and_consume_usage_limits(UsageLimitInput {
                rules,
                event_id: "period-event-2",
                now_unix_ms: 102_200,
            })
            .await
            .expect("expired period bucket must be reusable"),
        UsageLimitCheck::Allowed,
        "retention must expire the bucket before its full counting window"
    );
}

async fn assert_concurrent_usage_limit_cap(runtime: &RuntimeState) {
    let mut tasks = Vec::new();
    for index in 0..64 {
        let runtime = runtime.clone();
        tasks.push(tokio::spawn(async move {
            let event_id = format!("parallel-event-{index}");
            let rules = [UsageLimitRule {
                key: "usage:{shared-user}:parallel",
                limit: 8,
                window_seconds: 60,
                retention_seconds: 60,
            }];
            runtime
                .check_and_consume_usage_limits(UsageLimitInput {
                    rules: &rules,
                    event_id: &event_id,
                    now_unix_ms: 300_000,
                })
                .await
                .expect("concurrent usage limit check")
        }));
    }

    let mut allowed = 0;
    let mut rejected = 0;
    for task in tasks {
        match task.await.expect("concurrent usage limit task") {
            UsageLimitCheck::Allowed => allowed += 1,
            UsageLimitCheck::Rejected {
                rule_index: 0,
                limit: 8,
                retry_after: 60,
            } => rejected += 1,
            unexpected => panic!("unexpected usage limit result: {unexpected:?}"),
        }
    }
    assert_eq!(allowed, 8);
    assert_eq!(rejected, 56);
}
