use super::{
    gateway_stage_metric_samples_for_enabled, stage_metrics_enabled_from_value, RequestStageTrace,
    RequestStageTraceConfig, RequestStageTraceMode, StageMetric, STAGES, STAGE_INDEX,
    TRACE_STAGE_CAPACITY,
};

fn request_trace(mode: RequestStageTraceMode, sampled: bool) -> RequestStageTrace {
    RequestStageTrace::from_config(
        RequestStageTraceConfig {
            mode,
            slow_ms: 1_000,
            sample_rate: 0.0,
        },
        sampled,
    )
}

#[test]
fn stage_metrics_enabled_parser_defaults_unknown_values_on() {
    for value in ["0", "false", "OFF", "no", "disabled"] {
        assert!(!stage_metrics_enabled_from_value(value));
    }
    for value in ["", "1", "true", "yes", "unexpected"] {
        assert!(stage_metrics_enabled_from_value(value));
    }
}

#[test]
fn stage_index_covers_every_declared_stage() {
    assert_eq!(STAGE_INDEX.len(), STAGES.len());
    for (index, stage) in STAGES.iter().enumerate() {
        assert_eq!(STAGE_INDEX.get(stage).copied(), Some(index));
    }
}

#[test]
fn disabled_stage_metrics_skip_histograms_but_keep_full_counters() {
    let samples = gateway_stage_metric_samples_for_enabled(false);
    let names = samples.iter().map(|sample| sample.name).collect::<Vec<_>>();

    assert_eq!(samples.len(), 10);
    assert!(!names
        .iter()
        .any(|name| name.starts_with("gateway_stage_latency_")));
    assert!(samples
        .iter()
        .any(|sample| { sample.name == "gateway_stage_metrics_enabled" && sample.value == 0 }));
    for counter in [
        "stream_pre_first_byte_spawn_total",
        "openai_chat_stream_target_select_raw_candidates_scanned_total",
        "openai_chat_stream_payload_build_selected_total",
        "openai_chat_stream_payload_build_prefetch_avoided_total",
        "openai_chat_stream_target_select_selected_rank_sum",
        "openai_chat_model_directive_cache_hit_total",
        "openai_chat_model_directive_cache_miss_total",
        "chat_pii_redaction_request_cache_hit_total",
        "chat_pii_redaction_request_cache_miss_total",
    ] {
        assert!(names.contains(&counter), "missing full counter {counter}");
    }
}

#[test]
fn off_request_trace_does_not_allocate_or_record() {
    let mut trace = request_trace(RequestStageTraceMode::Off, false);
    assert_eq!(trace.stages.capacity(), 0);

    trace.observe("stream_total", 42);

    assert!(trace.stages.is_empty());
    assert_eq!(trace.stages.capacity(), 0);
    assert_eq!(trace.into_metadata_value(Some(42)), None);
}

#[test]
fn unsampled_request_trace_does_not_allocate_or_record() {
    let mut trace = request_trace(RequestStageTraceMode::Sample, false);
    assert_eq!(trace.stages.capacity(), 0);

    trace.observe("stream_total", 42);

    assert!(trace.stages.is_empty());
    assert_eq!(trace.stages.capacity(), 0);
    assert_eq!(trace.into_metadata_value(Some(42)), None);
}

#[test]
fn sampled_slow_and_all_request_traces_keep_recording_semantics() {
    for (mode, sampled) in [
        (RequestStageTraceMode::Sample, true),
        (RequestStageTraceMode::Slow, false),
        (RequestStageTraceMode::All, false),
    ] {
        let mut trace = request_trace(mode, sampled);
        assert_eq!(trace.stages.capacity(), TRACE_STAGE_CAPACITY);
        trace.observe("stream_total", 42);
        assert_eq!(trace.stages, vec![("stream_total", 42)]);
    }
}

#[test]
fn stage_buckets_are_exported_as_cumulative_counts() {
    let metric = StageMetric::new("test");
    metric.observe(1);
    metric.observe(6);
    metric.observe(11);

    let exclusive = metric
        .buckets
        .iter()
        .map(|bucket| bucket.load(std::sync::atomic::Ordering::Relaxed))
        .collect::<Vec<_>>();
    assert_eq!(exclusive[0], 1);
    assert_eq!(exclusive[1], 0);
    assert_eq!(exclusive[2], 1);
    assert_eq!(exclusive[3], 1);
    assert_eq!(exclusive[4], 0);
    assert_eq!(exclusive[5], 0);
    assert_eq!(exclusive[6], 0);
    assert_eq!(exclusive[7], 0);
    assert_eq!(exclusive[8], 0);
    assert_eq!(exclusive[9], 0);
    assert_eq!(exclusive[10], 0);

    let samples = metric.samples();
    let bucket_values = samples
        .iter()
        .filter(|sample| sample.name == "gateway_stage_latency_bucket")
        .map(|sample| sample.value)
        .collect::<Vec<_>>();
    assert_eq!(bucket_values[0], 1);
    assert_eq!(bucket_values[1], 1);
    assert_eq!(bucket_values[2], 2);
    assert_eq!(bucket_values[3], 3);
    assert_eq!(bucket_values[10], 3);
}
