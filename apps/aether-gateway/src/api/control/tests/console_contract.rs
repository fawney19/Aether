use super::{classify_control_route, headers, GatewayPublicRequestContext, Uri};
use crate::api::handlers::shared::local_proxy_route_requires_buffered_body;
use std::collections::{BTreeMap, BTreeSet};
use std::{path::Path, process::Command};

#[test]
fn console_actions_forward_the_payload_expected_by_their_handler() {
    let headers = headers(&[]);
    for (path, expected) in [
        ("/api/admin/tasks/admin.provider.delete/trigger", true),
        ("/api/admin/tasks/id/cancel", false),
        ("/api/admin/provider-models/batch-delete", true),
        ("/api/admin/provider-ops/providers/id/connect", false),
        ("/api/admin/provider-ops/providers/id/verify", true),
        ("/api/admin/referral-rewards/id/retry", true),
        ("/api/admin/referral-rewards/id/void", true),
        (
            "/api/admin/provider-oauth/providers/id/agent-identity-import/tasks",
            true,
        ),
    ] {
        let uri = path.parse::<Uri>().unwrap();
        let method = http::Method::POST;
        let decision = classify_control_route(&method, &uri, &headers).unwrap();
        let context = GatewayPublicRequestContext::from_request_parts(
            "console-actions",
            &method,
            &uri,
            &headers,
            Some(decision),
        );
        assert_eq!(
            local_proxy_route_requires_buffered_body(&context),
            expected,
            "{path}"
        );
    }
}

#[test]
#[ignore = "requires the frontend dependencies and a local origin/main reference"]
fn console_api_routes_are_recognized() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let output = Command::new("node")
        .current_dir(root)
        .args(["frontend/scripts/check-api-compatibility.mjs", "--json"])
        .output()
        .expect("install Node and the frontend dependencies first");
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let manifest: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    let client = manifest["current"].as_object().unwrap();
    let gateway = manifest["gateway"].as_object().unwrap();
    assert!(!client.is_empty());
    for routes in [client, manifest["previous"].as_object().unwrap()] {
        assert!(routes.keys().all(|key| gateway.contains_key(key)));
    }
    assert_eq!(
        gateway.len(),
        client.len() + manifest["serverOnly"].as_array().unwrap().len()
    );
    let variants: BTreeMap<String, Vec<String>> =
        serde_json::from_value(manifest["routeVariants"].clone()).unwrap();
    assert_eq!(variants.len(), gateway.len());
    let with_body: BTreeSet<String> = serde_json::from_value(manifest["withBody"].clone()).unwrap();
    assert!(with_body.contains("POST /api/admin/tasks/{param}/trigger"));
    assert!(with_body.iter().all(|key| gateway.contains_key(key)));
    let mut missing = Vec::new();
    let mut missing_bodies = Vec::new();
    let mut checked = 0;
    let mut server_actions = BTreeSet::new();
    let headers = headers(&[]);
    for (key, file) in gateway {
        // The ops router serves metrics directly, outside control dispatch.
        if key == "GET /_gateway/metrics" {
            continue;
        }
        let (method, _) = key.split_once(' ').unwrap();
        let method = http::Method::from_bytes(method.as_bytes()).unwrap();
        assert!(!variants[key].is_empty(), "No route examples for {key}");
        for pattern in &variants[key] {
            let example = pattern.replace("{param}", "fixture");
            checked += 1;
            let uri = example.parse::<Uri>().unwrap();
            let Some(decision) = classify_control_route(&method, &uri, &headers) else {
                missing.push(format!("{method} {example} in {file}"));
                continue;
            };
            let action = crate::observability::console::action(&decision);
            assert_eq!(
                action.is_some(),
                !client.contains_key(key),
                "Compatibility tracking for {key}"
            );
            if let Some(action) = action {
                assert!(
                    server_actions.insert(action.to_owned()),
                    "Duplicate compatibility label for {key}"
                );
            }
            if with_body.contains(key) {
                let context = GatewayPublicRequestContext::from_request_parts(
                    "console-contract",
                    &method,
                    &uri,
                    &headers,
                    Some(decision),
                );
                if !local_proxy_route_requires_buffered_body(&context) {
                    missing_bodies.push(format!("{method} {example} in {file}"));
                }
            }
        }
    }
    println!("Checked {checked} console dispatch examples");
    println!("Checked {} console request body templates", with_body.len());
    assert!(
        missing_bodies.is_empty(),
        "Request body not forwarded to local handler:\n{}",
        missing_bodies.join("\n")
    );
    assert!(
        missing.is_empty(),
        "Missing routes:\n{}",
        missing.join("\n")
    );
}
