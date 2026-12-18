use super::*;

#[tokio::test]
async fn runtime_backends_share_bounded_score_window_aggregation() {
    let memory = RuntimeState::memory(MemoryRuntimeStateConfig::default());
    assert_bounded_score_window_aggregation(&memory).await;

    let Some((_server, runtime)) = redis_runtime_for_test("score-window").await else {
        return;
    };
    assert_bounded_score_window_aggregation(&runtime).await;
}

async fn assert_bounded_score_window_aggregation(runtime: &RuntimeState) {
    let keys = (0..35)
        .map(|index| format!("window:{index}"))
        .collect::<Vec<_>>();
    for (member, score) in [
        ("expired:999", 99.999),
        ("boundary:7", 100.0),
        ("recent:9007199254740993", 101.0),
        ("nested:prefix:+00012", 102.0),
        ("zero:0", 103.0),
        ("invalid:1.5", 104.0),
        ("invalid:-1", 105.0),
        ("invalid:18446744073709551616", 106.0),
        ("invalid: 12", 107.0),
        ("missing-separator", 108.0),
    ] {
        runtime
            .score_set(&keys[0], member, score)
            .await
            .expect("seed values");
    }
    runtime
        .score_set(&keys[1], "max:18446744073709551615", 100.0)
        .await
        .expect("seed max");
    runtime
        .score_set(&keys[2], "max:18446744073709551615", 100.0)
        .await
        .expect("seed overflow");
    runtime
        .score_set(&keys[2], "additional:2", 100.0)
        .await
        .expect("seed overflow addition");
    for index in 0..SCORE_WINDOW_AGGREGATION_MEMBER_LIMIT {
        runtime
            .score_set(&keys[3], &format!("{index}:3"), 100.0)
            .await
            .expect("seed bounded window");
    }
    runtime
        .score_set(&keys[3], "expired:9999", 0.0)
        .await
        .expect("seed expired sample");
    let stats = runtime
        .score_window_u64_stats_by_min(&keys, 100.0)
        .await
        .expect("aggregate");
    assert_eq!(
        stats.len(),
        keys.len(),
        "pipeline batches preserve key order"
    );
    assert_eq!(
        stats[0],
        Some(ScoreWindowU64Stats {
            sum: 9_007_199_254_741_012,
            positive_count: 3
        })
    );
    assert_eq!(
        stats[1],
        Some(ScoreWindowU64Stats {
            sum: u64::MAX,
            positive_count: 1
        })
    );
    assert_eq!(
        stats[2],
        Some(ScoreWindowU64Stats {
            sum: u64::MAX,
            positive_count: 2
        })
    );
    assert_eq!(
        stats[3],
        Some(ScoreWindowU64Stats {
            sum: 1536,
            positive_count: 512
        })
    );
    assert!(stats[4..]
        .iter()
        .all(|stats| *stats == Some(ScoreWindowU64Stats::default())));

    runtime
        .score_set(&keys[3], "overflowing-window:11", 101.0)
        .await
        .expect("exceed server limit");
    let stats = runtime
        .score_window_u64_stats_by_min(&keys[3..4], 100.0)
        .await
        .expect("bounded fallback");
    assert_eq!(
        stats,
        vec![None],
        "oversized windows require the full exact read"
    );
    let members = runtime
        .score_range_by_min(&keys[3], 100.0)
        .await
        .expect("full window");
    assert_eq!(
        ScoreWindowU64Stats::from_members(members.iter().map(String::as_str)).sum,
        1547
    );
    runtime
        .score_remove(&keys[3], "overflowing-window:11")
        .await
        .expect("remove newest");
    assert_eq!(
        runtime
            .score_window_u64_stats_by_min(&keys[3..4], 100.0)
            .await
            .expect("read after remove")[0]
            .unwrap()
            .sum,
        1536
    );
    runtime
        .score_set(&keys[3], "0:3", 99.0)
        .await
        .expect("move sample outside window");
    assert_eq!(
        runtime
            .score_window_u64_stats_by_min(&keys[3..4], 100.0)
            .await
            .expect("read changed score")[0]
            .unwrap()
            .sum,
        1533
    );
    assert!(runtime
        .score_window_u64_stats_by_min(&[], 100.0)
        .await
        .expect("empty query")
        .is_empty());
    assert!(runtime
        .score_window_u64_stats_by_min(&keys, f64::NAN)
        .await
        .is_err());
}

#[tokio::test]
async fn redis_score_window_aggregation_reloads_scripts_without_caching_old_cost() {
    let Some((server, runtime)) = redis_runtime_for_test("score-window-reload").await else {
        return;
    };
    let keys = vec!["reload:cost".to_string()];
    runtime
        .score_set(&keys[0], "first:7", 100.0)
        .await
        .expect("first cost");
    assert_eq!(
        runtime
            .score_window_u64_stats_by_min(&keys, 100.0)
            .await
            .expect("first aggregate")[0]
            .unwrap()
            .sum,
        7
    );
    let client = ::redis::Client::open(server.redis_url.as_str()).expect("test Redis client");
    let mut connection = client
        .get_multiplexed_async_connection()
        .await
        .expect("test connection");
    ::redis::cmd("SCRIPT")
        .arg("FLUSH")
        .query_async::<()>(&mut connection)
        .await
        .expect("flush scripts");
    runtime
        .score_set(&keys[0], "second:11", 101.0)
        .await
        .expect("new cost");
    assert_eq!(
        runtime
            .score_window_u64_stats_by_min(&keys, 100.0)
            .await
            .expect("reload aggregate")[0]
            .unwrap()
            .sum,
        18
    );
    assert_eq!(
        runtime
            .score_window_u64_stats_by_min(&keys, 101.0)
            .await
            .expect("changed window")[0]
            .unwrap()
            .sum,
        11
    );
    runtime
        .key_expire(&keys[0], Duration::ZERO)
        .await
        .expect("expire window");
    assert_eq!(
        runtime
            .score_window_u64_stats_by_min(&keys, 100.0)
            .await
            .expect("expired aggregate"),
        vec![Some(ScoreWindowU64Stats::default())]
    );
}

#[tokio::test]
async fn redis_score_window_aggregation_observes_completed_concurrent_writes() {
    let Some((_server, runtime)) = redis_runtime_for_test("score-window-concurrent").await else {
        return;
    };
    let writer_runtime = runtime.clone();
    let (written_tx, mut written_rx) = tokio::sync::mpsc::channel(8);
    let writer = tokio::spawn(async move {
        for index in 1..=128_u64 {
            writer_runtime
                .score_set("concurrent:cost", &format!("{index}:2"), 100.0)
                .await
                .expect("concurrent write");
            written_tx.send(index).await.expect("notify reader");
        }
    });
    let keys = vec!["concurrent:cost".to_string()];
    while let Some(written) = written_rx.recv().await {
        let stats = runtime
            .score_window_u64_stats_by_min(&keys, 100.0)
            .await
            .expect("concurrent aggregate")[0]
            .unwrap();
        assert!(
            stats.positive_count >= written,
            "completed writes must not be hidden by a stale aggregate"
        );
        assert_eq!(
            stats.sum,
            stats.positive_count * 2,
            "one script observes one consistent window"
        );
    }
    writer.await.expect("writer task");
    assert_eq!(
        runtime
            .score_window_u64_stats_by_min(&keys, 100.0)
            .await
            .expect("final aggregate")[0]
            .unwrap()
            .sum,
        256
    );
}
