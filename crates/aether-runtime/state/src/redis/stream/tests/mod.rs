mod owned_reply;

use std::collections::BTreeMap;

use super::{
    parse_reclaim_result, parse_stream_read_entries, parse_transfer_result,
    parse_xinfo_group_stats, parse_xpending_oldest_idle_ms, redis_stream_stats_missing_stream,
    redis_stream_stats_missing_stream_or_group, validate_consumer, validate_group,
    validate_stream_name, validate_stream_position, RedisConsumerName, RedisStreamName,
    RedisStreamReclaimConfig, RedisStreamReclaimResult, RedisStreamRunnerConfig,
};
use redis::Value as RedisValue;

#[test]
fn pending_transfer_result_requires_complete_consistent_outcome() {
    assert!(matches!(
        parse_transfer_result(RedisValue::Array(vec![
            RedisValue::Int(0),
            RedisValue::BulkString(Vec::new()),
            RedisValue::Int(0),
            RedisValue::Int(0),
        ])),
        Ok(crate::RuntimeQueueTransferOutcome::NotPending)
    ));
    for values in [
        Vec::new(),
        vec![RedisValue::Int(0)],
        vec![
            RedisValue::Int(0),
            RedisValue::BulkString(b"1-0".to_vec()),
            RedisValue::Int(0),
            RedisValue::Int(0),
        ],
        vec![
            RedisValue::Int(1),
            RedisValue::BulkString(b"1-0".to_vec()),
            RedisValue::Int(0),
            RedisValue::Int(1),
        ],
        vec![
            RedisValue::Int(1),
            RedisValue::BulkString(b"1-0".to_vec()),
            RedisValue::Int(1),
            RedisValue::Int(2),
        ],
    ] {
        assert!(parse_transfer_result(RedisValue::Array(values)).is_err());
    }
}

#[test]
fn validates_stream_runner_config() {
    assert!(RedisStreamRunnerConfig {
        command_timeout_ms: Some(0),
        ..RedisStreamRunnerConfig::default()
    }
    .validate()
    .is_err());
    assert!(RedisStreamRunnerConfig {
        read_block_ms: Some(0),
        ..RedisStreamRunnerConfig::default()
    }
    .validate()
    .is_err());
    assert!(RedisStreamRunnerConfig {
        command_timeout_ms: Some(1_000),
        read_block_ms: Some(1_000),
        ..RedisStreamRunnerConfig::default()
    }
    .validate()
    .is_err());
    assert!(RedisStreamRunnerConfig {
        read_count: 0,
        ..RedisStreamRunnerConfig::default()
    }
    .validate()
    .is_err());
}

#[test]
fn validates_reclaim_config() {
    assert!(RedisStreamReclaimConfig {
        min_idle_ms: 0,
        ..RedisStreamReclaimConfig::default()
    }
    .validate()
    .is_err());
    assert!(RedisStreamReclaimConfig {
        count: 0,
        ..RedisStreamReclaimConfig::default()
    }
    .validate()
    .is_err());
}

#[test]
fn runner_reuses_client_and_keyspace() {
    RedisStreamRunnerConfig::default()
        .validate()
        .expect("default stream config should be valid");
}

#[test]
fn rejects_invalid_inputs_before_network() {
    assert!(validate_stream_name(&RedisStreamName(String::new())).is_err());
    assert!(validate_group(&super::RedisConsumerGroup(String::new())).is_err());
    assert!(validate_consumer(&RedisConsumerName(String::new())).is_err());
    assert!(validate_stream_position("").is_err());
}

#[test]
fn parses_empty_blocking_read_as_no_entries() {
    let parsed =
        parse_stream_read_entries(RedisValue::Nil).expect("nil stream read reply should be empty");

    assert!(parsed.is_empty());
}

#[test]
fn parses_reclaim_result_with_deleted_ids() {
    let parsed = parse_reclaim_result(RedisValue::Array(vec![
        RedisValue::BulkString(b"0-0".to_vec()),
        RedisValue::Array(vec![RedisValue::Array(vec![
            RedisValue::BulkString(b"1710000000000-0".to_vec()),
            RedisValue::Array(vec![
                RedisValue::BulkString(b"payload".to_vec()),
                RedisValue::BulkString(br#"{"ok":true}"#.to_vec()),
                RedisValue::BulkString(b"kind".to_vec()),
                RedisValue::BulkString(b"shadow".to_vec()),
            ]),
        ])]),
        RedisValue::Array(vec![RedisValue::BulkString(b"1709999999999-0".to_vec())]),
    ]))
    .expect("reclaim result should parse");

    assert_eq!(
        parsed,
        RedisStreamReclaimResult {
            next_start_id: "0-0".to_string(),
            entries: vec![super::RedisStreamEntry {
                id: "1710000000000-0".to_string(),
                fields: BTreeMap::from([
                    ("kind".to_string(), "shadow".to_string()),
                    ("payload".to_string(), r#"{"ok":true}"#.to_string()),
                ]),
            }],
            deleted_ids: vec!["1709999999999-0".to_string()],
        }
    );
}

#[test]
fn parses_reclaim_result_without_deleted_ids() {
    let parsed = parse_reclaim_result(RedisValue::Array(vec![
        RedisValue::BulkString(b"0-0".to_vec()),
        RedisValue::Array(vec![]),
    ]))
    .expect("reclaim result should parse");

    assert_eq!(
        parsed,
        RedisStreamReclaimResult {
            next_start_id: "0-0".to_string(),
            entries: Vec::new(),
            deleted_ids: Vec::new(),
        }
    );
}

#[test]
fn parses_xinfo_group_stats() {
    let parsed = parse_xinfo_group_stats(
        RedisValue::Array(vec![RedisValue::Array(vec![
            RedisValue::BulkString(b"name".to_vec()),
            RedisValue::BulkString(b"usage_consumers".to_vec()),
            RedisValue::BulkString(b"consumers".to_vec()),
            RedisValue::Int(4),
            RedisValue::BulkString(b"pending".to_vec()),
            RedisValue::Int(7),
            RedisValue::BulkString(b"last-delivered-id".to_vec()),
            RedisValue::BulkString(b"1710000000000-0".to_vec()),
            RedisValue::BulkString(b"entries-read".to_vec()),
            RedisValue::Int(12),
            RedisValue::BulkString(b"lag".to_vec()),
            RedisValue::Int(3),
        ])]),
        "usage_consumers",
    )
    .expect("xinfo groups should parse");

    assert_eq!(parsed.pending, Some(7));
    assert_eq!(parsed.lag, Some(3));
}

#[test]
fn parses_xinfo_group_stats_with_nil_lag() {
    let parsed = parse_xinfo_group_stats(
        RedisValue::Array(vec![RedisValue::Array(vec![
            RedisValue::BulkString(b"name".to_vec()),
            RedisValue::BulkString(b"usage_consumers".to_vec()),
            RedisValue::BulkString(b"consumers".to_vec()),
            RedisValue::Int(4),
            RedisValue::BulkString(b"pending".to_vec()),
            RedisValue::Int(7),
            RedisValue::BulkString(b"last-delivered-id".to_vec()),
            RedisValue::BulkString(b"1710000000000-0".to_vec()),
            RedisValue::BulkString(b"entries-read".to_vec()),
            RedisValue::Int(12),
            RedisValue::BulkString(b"lag".to_vec()),
            RedisValue::Nil,
        ])]),
        "usage_consumers",
    )
    .expect("xinfo groups should parse nil lag");

    assert_eq!(parsed.pending, Some(7));
    assert_eq!(parsed.lag, None);
}

#[test]
fn parses_xpending_oldest_idle_ms_from_summary() {
    let parsed = parse_xpending_oldest_idle_ms(RedisValue::Array(vec![
        RedisValue::Int(7),
        RedisValue::BulkString(b"1710000000000-0".to_vec()),
        RedisValue::BulkString(b"1710000000006-0".to_vec()),
        RedisValue::Array(vec![
            RedisValue::Array(vec![
                RedisValue::BulkString(b"consumer-a".to_vec()),
                RedisValue::Int(4),
                RedisValue::Int(1200),
            ]),
            RedisValue::Array(vec![
                RedisValue::BulkString(b"consumer-b".to_vec()),
                RedisValue::Int(3),
                RedisValue::Int(3400),
            ]),
        ]),
    ]))
    .expect("xpending should parse");

    assert_eq!(parsed, Some(3400));
}

#[test]
fn parses_empty_xpending_as_none() {
    let parsed = parse_xpending_oldest_idle_ms(RedisValue::Array(vec![
        RedisValue::Int(0),
        RedisValue::Nil,
        RedisValue::Nil,
        RedisValue::Array(vec![]),
    ]))
    .expect("empty xpending should parse");

    assert_eq!(parsed, None);
}

#[test]
fn classifies_missing_stream_stats_errors() {
    let missing_stream = redis::RedisError::from((
        redis::ErrorKind::ResponseError,
        "ERR",
        "no such key".to_string(),
    ));
    let missing_group = redis::RedisError::from((
        redis::ErrorKind::ResponseError,
        "ERR",
        "NOGROUP No such key 'usage:events' or consumer group 'usage_consumers'".to_string(),
    ));
    let other_error = redis::RedisError::from((
        redis::ErrorKind::ResponseError,
        "ERR",
        "wrong type".to_string(),
    ));

    assert!(redis_stream_stats_missing_stream(&missing_stream));
    assert!(redis_stream_stats_missing_stream_or_group(&missing_stream));
    assert!(!redis_stream_stats_missing_stream(&missing_group));
    assert!(redis_stream_stats_missing_stream_or_group(&missing_group));
    assert!(!redis_stream_stats_missing_stream(&other_error));
    assert!(!redis_stream_stats_missing_stream_or_group(&other_error));
}
