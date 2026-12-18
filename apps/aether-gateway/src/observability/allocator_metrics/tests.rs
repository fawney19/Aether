use super::{gateway_allocator_metric_samples, ratio_basis_points};

#[test]
fn renders_allocator_metric_samples() {
    let samples = gateway_allocator_metric_samples();

    assert!(samples
        .iter()
        .any(|sample| sample.name == "gateway_allocator_observability_available"));
    assert!(samples
        .iter()
        .any(|sample| sample.name == "gateway_allocator_allocated_bytes"));
    assert!(samples
        .iter()
        .any(|sample| sample.name == "gateway_allocator_active_to_allocated_basis_points"));
}

#[test]
fn computes_ratio_basis_points() {
    assert_eq!(ratio_basis_points(150, 100), 15_000);
    assert_eq!(ratio_basis_points(1, 0), 0);
}
