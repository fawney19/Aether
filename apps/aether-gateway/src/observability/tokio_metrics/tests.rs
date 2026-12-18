use super::gateway_tokio_runtime_metric_samples;

#[tokio::test]
async fn renders_tokio_runtime_metrics_inside_runtime() {
    let samples = gateway_tokio_runtime_metric_samples();

    assert!(samples.iter().any(|sample| {
        sample.name == "gateway_tokio_runtime_observability_available" && sample.value == 1
    }));
    assert!(samples
        .iter()
        .any(|sample| sample.name == "gateway_tokio_runtime_workers"));
    assert!(samples
        .iter()
        .any(|sample| sample.name == "gateway_tokio_runtime_alive_tasks"));
    assert!(samples
        .iter()
        .any(|sample| sample.name == "gateway_tokio_runtime_global_queue_depth"));
}
