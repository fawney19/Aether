use aether_scheduling_routing::RoutingJsonPatchOperation;
use serde_json::json;

use super::*;

#[test]
fn body_mutation_errors_do_not_echo_json_pointer() {
    let secret = "https://internal.example/?token=Bearer-secret";
    let plan = MutationPlan {
        body_patch: vec![RoutingJsonPatchOperation::Replace {
            path: secret.to_string(),
            value: json!("replacement"),
        }],
        ..MutationPlan::default()
    };

    let error =
        apply_routing_mutation_plan(&mut json!({"model": "test"}), &mut HeaderMap::new(), &plan)
            .expect_err("invalid pointer should fail");

    assert!(matches!(
        error,
        GatewayError::Client {
            status: StatusCode::BAD_REQUEST,
            ref message,
        } if message == INVALID_ROUTING_MUTATION_MESSAGE && !message.contains(secret)
    ));
}

#[test]
fn header_mutation_errors_do_not_echo_header_name() {
    let secret = "Authorization: Bearer secret";
    let plan = MutationPlan {
        header_patch: vec![RoutingHeaderPatch::Remove {
            name: secret.to_string(),
        }],
        ..MutationPlan::default()
    };

    let error =
        apply_routing_mutation_plan(&mut json!({"model": "test"}), &mut HeaderMap::new(), &plan)
            .expect_err("invalid header should fail");

    assert!(matches!(
        error,
        GatewayError::Client {
            status: StatusCode::BAD_REQUEST,
            ref message,
        } if message == INVALID_ROUTING_MUTATION_MESSAGE && !message.contains(secret)
    ));
}
