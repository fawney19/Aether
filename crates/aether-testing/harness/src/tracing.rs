use aether_runtime_base::{init_service_runtime, ServiceRuntimeConfig};

pub fn init_test_runtime() {
    init_test_runtime_for("aether-testing-harness");
}

pub fn test_runtime_config(service_name: &'static str) -> ServiceRuntimeConfig {
    ServiceRuntimeConfig::new(service_name, "aether_testing_harness=debug")
        .with_metrics_namespace("aether_testing_harness")
}

pub fn init_test_runtime_for(service_name: &'static str) {
    let _ = init_service_runtime(test_runtime_config(service_name));
}
