use http::Uri;

use super::{classify_control_route, headers, GatewayPublicRequestContext};
use crate::api::handlers::shared::local_proxy_route_requires_buffered_body;

#[test]
fn classifies_models_list_as_public_support_route() {
    let headers = headers(&[("authorization", "Bearer sk-test")]);
    let uri: Uri = "/v1/models".parse().expect("uri should parse");
    let decision =
        classify_control_route(&http::Method::GET, &uri, &headers).expect("route should classify");

    assert_eq!(decision.route_class.as_deref(), Some("public_support"));
    assert_eq!(decision.route_family.as_deref(), Some("models"));
    assert_eq!(decision.route_kind.as_deref(), Some("list"));
    assert_eq!(
        decision.auth_endpoint_signature.as_deref(),
        Some("openai:chat")
    );
    assert!(!decision.is_execution_runtime_candidate());
}

#[test]
fn classifies_codex_models_list_with_responses_auth_signature() {
    let headers = headers(&[("authorization", "Bearer sk-test")]);
    let uri: Uri = "/v1/models?client_version=0.144.1"
        .parse()
        .expect("uri should parse");
    let decision =
        classify_control_route(&http::Method::GET, &uri, &headers).expect("route should classify");

    assert_eq!(decision.route_class.as_deref(), Some("public_support"));
    assert_eq!(decision.route_family.as_deref(), Some("models"));
    assert_eq!(decision.route_kind.as_deref(), Some("list"));
    assert_eq!(
        decision.auth_endpoint_signature.as_deref(),
        Some("openai:responses")
    );
}

#[test]
fn classifies_codex_catalog_with_fixed_responses_auth_signature() {
    for header_map in [
        headers(&[("authorization", "Bearer sk-test")]),
        headers(&[
            ("authorization", "Bearer sk-test"),
            ("x-api-key", "sk-anthropic"),
            ("anthropic-version", "2023-06-01"),
            ("x-goog-api-key", "gemini-key"),
        ]),
    ] {
        for path in [
            "/codex/models",
            "/codex/models/",
            "/codex/models?client_version=0.169.0",
            "/codex/models?client_version=",
            "/codex/models/?client_version=not-semver&key=gemini-key",
        ] {
            let uri: Uri = path.parse().expect("catalog URI should parse");
            let decision = classify_control_route(&http::Method::GET, &uri, &header_map)
                .expect("Codex catalog route should classify");

            assert_eq!(decision.route_class.as_deref(), Some("public_support"));
            assert_eq!(decision.route_family.as_deref(), Some("models"));
            assert_eq!(decision.route_kind.as_deref(), Some("codex_catalog"));
            assert_eq!(
                decision.auth_endpoint_signature.as_deref(),
                Some("openai:responses"),
                "{path} must use Responses authentication regardless of client hints",
            );
            assert!(!decision.is_execution_runtime_candidate());
        }
    }
}

#[test]
fn codex_catalog_does_not_classify_writes_or_model_details() {
    let headers = headers(&[("authorization", "Bearer sk-test")]);
    for (method, path) in [
        (http::Method::POST, "/codex/models"),
        (http::Method::PUT, "/codex/models/"),
        (http::Method::DELETE, "/codex/models"),
        (http::Method::GET, "/codex/models/gpt-6.2-sol"),
    ] {
        let uri: Uri = path.parse().expect("catalog URI should parse");
        assert!(
            classify_control_route(&method, &uri, &headers).is_none(),
            "{method} {path} should not classify as a catalog route",
        );
    }
}

#[test]
fn empty_codex_client_version_uses_responses_signature_for_bounded_fallback() {
    let headers = headers(&[("authorization", "Bearer sk-test")]);
    let uri: Uri = "/v1/models?client_version="
        .parse()
        .expect("uri should parse");
    let decision =
        classify_control_route(&http::Method::GET, &uri, &headers).expect("route should classify");

    assert_eq!(
        decision.auth_endpoint_signature.as_deref(),
        Some("openai:responses")
    );
}

#[test]
fn classifies_v1beta_models_as_gemini_public_support_route() {
    let headers = headers(&[]);
    let uri: Uri = "/v1beta/models?pageSize=10"
        .parse()
        .expect("uri should parse");
    let decision =
        classify_control_route(&http::Method::GET, &uri, &headers).expect("route should classify");

    assert_eq!(decision.route_class.as_deref(), Some("public_support"));
    assert_eq!(decision.route_family.as_deref(), Some("models"));
    assert_eq!(decision.route_kind.as_deref(), Some("list"));
    assert_eq!(
        decision.auth_endpoint_signature.as_deref(),
        Some("gemini:generate_content")
    );
}

#[test]
fn classifies_public_catalog_site_info_as_public_support_route() {
    let headers = headers(&[]);
    let uri: Uri = "/api/public/site-info".parse().expect("uri should parse");
    let decision =
        classify_control_route(&http::Method::GET, &uri, &headers).expect("route should classify");

    assert_eq!(decision.route_class.as_deref(), Some("public_support"));
    assert_eq!(decision.route_family.as_deref(), Some("public_catalog"));
    assert_eq!(decision.route_kind.as_deref(), Some("site_info"));
    assert_eq!(
        decision.auth_endpoint_signature.as_deref(),
        Some("public:catalog")
    );
    assert!(!decision.is_execution_runtime_candidate());
}

#[test]
fn classifies_public_announcement_list_as_public_support_route() {
    let headers = headers(&[]);
    let uri: Uri = "/api/announcements?limit=20"
        .parse()
        .expect("uri should parse");
    let decision =
        classify_control_route(&http::Method::GET, &uri, &headers).expect("route should classify");

    assert_eq!(decision.route_class.as_deref(), Some("public_support"));
    assert_eq!(decision.route_family.as_deref(), Some("announcements"));
    assert_eq!(decision.route_kind.as_deref(), Some("list"));
    assert_eq!(
        decision.auth_endpoint_signature.as_deref(),
        Some("public:announcements")
    );
    assert!(!decision.is_execution_runtime_candidate());
}

#[test]
fn management_announcement_list_uses_the_admin_surface() {
    for path in [
        "/api/admin/announcements",
        "/api/admin/announcements/?limit=1",
    ] {
        let uri: Uri = path.parse().unwrap();
        let decision = classify_control_route(&http::Method::GET, &uri, &headers(&[])).unwrap();
        assert_eq!(decision.route_class.as_deref(), Some("admin_proxy"));
        assert_eq!(
            decision.route_family.as_deref(),
            Some("announcements_manage")
        );
        assert_eq!(decision.route_kind.as_deref(), Some("list_announcements"));
        assert_eq!(
            decision.auth_endpoint_signature.as_deref(),
            Some("admin:announcements")
        );
    }
}

#[test]
fn classifies_admin_announcement_create_as_admin_proxy_route() {
    let headers = headers(&[]);
    let uri: Uri = "/api/announcements".parse().expect("uri should parse");
    let decision =
        classify_control_route(&http::Method::POST, &uri, &headers).expect("route should classify");

    assert_eq!(decision.route_class.as_deref(), Some("admin_proxy"));
    assert_eq!(
        decision.route_family.as_deref(),
        Some("announcements_manage")
    );
    assert_eq!(decision.route_kind.as_deref(), Some("create_announcement"));
    assert_eq!(
        decision.auth_endpoint_signature.as_deref(),
        Some("admin:announcements")
    );
    assert!(!decision.is_execution_runtime_candidate());
}

#[test]
fn classifies_admin_announcement_update_as_admin_proxy_route() {
    let headers = headers(&[]);
    let uri: Uri = "/api/announcements/announcement-1"
        .parse()
        .expect("uri should parse");
    let decision =
        classify_control_route(&http::Method::PUT, &uri, &headers).expect("route should classify");

    assert_eq!(decision.route_class.as_deref(), Some("admin_proxy"));
    assert_eq!(
        decision.route_family.as_deref(),
        Some("announcements_manage")
    );
    assert_eq!(decision.route_kind.as_deref(), Some("update_announcement"));
    assert_eq!(
        decision.auth_endpoint_signature.as_deref(),
        Some("admin:announcements")
    );
    assert!(!decision.is_execution_runtime_candidate());
}

#[test]
fn classifies_admin_announcement_delete_as_admin_proxy_route() {
    let headers = headers(&[]);
    let uri: Uri = "/api/announcements/announcement-1"
        .parse()
        .expect("uri should parse");
    let decision = classify_control_route(&http::Method::DELETE, &uri, &headers)
        .expect("route should classify");

    assert_eq!(decision.route_class.as_deref(), Some("admin_proxy"));
    assert_eq!(
        decision.route_family.as_deref(),
        Some("announcements_manage")
    );
    assert_eq!(decision.route_kind.as_deref(), Some("delete_announcement"));
    assert_eq!(
        decision.auth_endpoint_signature.as_deref(),
        Some("admin:announcements")
    );
    assert!(!decision.is_execution_runtime_candidate());
}

#[test]
fn classifies_public_active_announcements_as_public_support_route() {
    let headers = headers(&[]);
    let uri: Uri = "/api/announcements/active"
        .parse()
        .expect("uri should parse");
    let decision =
        classify_control_route(&http::Method::GET, &uri, &headers).expect("route should classify");

    assert_eq!(decision.route_class.as_deref(), Some("public_support"));
    assert_eq!(decision.route_family.as_deref(), Some("announcements"));
    assert_eq!(decision.route_kind.as_deref(), Some("active"));
    assert_eq!(
        decision.auth_endpoint_signature.as_deref(),
        Some("public:announcements")
    );
    assert!(!decision.is_execution_runtime_candidate());
}

#[test]
fn classifies_public_announcement_detail_as_public_support_route() {
    let headers = headers(&[]);
    let uri: Uri = "/api/announcements/announcement-1"
        .parse()
        .expect("uri should parse");
    let decision =
        classify_control_route(&http::Method::GET, &uri, &headers).expect("route should classify");

    assert_eq!(decision.route_class.as_deref(), Some("public_support"));
    assert_eq!(decision.route_family.as_deref(), Some("announcements"));
    assert_eq!(decision.route_kind.as_deref(), Some("detail"));
    assert_eq!(
        decision.auth_endpoint_signature.as_deref(),
        Some("public:announcements")
    );
    assert!(!decision.is_execution_runtime_candidate());
}

#[test]
fn classifies_dashboard_stats_as_public_support_route() {
    let headers = headers(&[]);
    let uri: Uri = "/api/dashboard/stats".parse().expect("uri should parse");
    let decision =
        classify_control_route(&http::Method::GET, &uri, &headers).expect("route should classify");

    assert_eq!(decision.route_class.as_deref(), Some("public_support"));
    assert_eq!(decision.route_family.as_deref(), Some("dashboard"));
    assert_eq!(decision.route_kind.as_deref(), Some("stats"));
    assert_eq!(
        decision.auth_endpoint_signature.as_deref(),
        Some("user:dashboard")
    );
    assert!(!decision.is_execution_runtime_candidate());
}

#[test]
fn classifies_user_monitoring_audit_logs_as_public_support_route() {
    let headers = headers(&[]);
    let uri: Uri = "/api/monitoring/my-audit-logs"
        .parse()
        .expect("uri should parse");
    let decision =
        classify_control_route(&http::Method::GET, &uri, &headers).expect("route should classify");

    assert_eq!(decision.route_class.as_deref(), Some("public_support"));
    assert_eq!(decision.route_family.as_deref(), Some("monitoring_user"));
    assert_eq!(decision.route_kind.as_deref(), Some("audit_logs"));
    assert_eq!(
        decision.auth_endpoint_signature.as_deref(),
        Some("user:monitoring")
    );
    assert!(!decision.is_execution_runtime_candidate());
}

#[test]
fn classifies_wallet_redeem_as_public_support_route() {
    let headers = headers(&[("authorization", "Bearer sk-test")]);
    let uri: Uri = "/api/wallet/redeem".parse().expect("uri should parse");
    let decision =
        classify_control_route(&http::Method::POST, &uri, &headers).expect("route should classify");

    assert_eq!(decision.route_class.as_deref(), Some("public_support"));
    assert_eq!(decision.route_family.as_deref(), Some("wallet"));
    assert_eq!(decision.route_kind.as_deref(), Some("redeem"));
    assert_eq!(
        decision.auth_endpoint_signature.as_deref(),
        Some("user:wallet")
    );
}

#[test]
fn classifies_personal_announcements_as_authenticated_user_route() {
    let headers = headers(&[]);
    for path in [
        "/api/announcements/users/me?limit=20&offset=0&unread_only=false",
        "/api/announcements/users/me/",
    ] {
        let uri: Uri = path.parse().expect("uri should parse");
        let decision = classify_control_route(&http::Method::GET, &uri, &headers)
            .expect("route should classify");
        assert_eq!(decision.route_class.as_deref(), Some("public_support"));
        assert_eq!(decision.route_family.as_deref(), Some("announcement_user"));
        assert_eq!(decision.route_kind.as_deref(), Some("list"));
        assert_eq!(
            decision.auth_endpoint_signature.as_deref(),
            Some("user:announcements")
        );
        assert!(!decision.is_execution_runtime_candidate());
    }
}

#[test]
fn classifies_announcement_unread_count_as_public_support_route() {
    let headers = headers(&[]);
    let uri: Uri = "/api/announcements/users/me/unread-count"
        .parse()
        .expect("uri should parse");
    let decision =
        classify_control_route(&http::Method::GET, &uri, &headers).expect("route should classify");

    assert_eq!(decision.route_class.as_deref(), Some("public_support"));
    assert_eq!(decision.route_family.as_deref(), Some("announcement_user"));
    assert_eq!(decision.route_kind.as_deref(), Some("unread_count"));
    assert_eq!(
        decision.auth_endpoint_signature.as_deref(),
        Some("user:announcements")
    );
    assert!(!decision.is_execution_runtime_candidate());
}

#[test]
fn classifies_announcement_read_status_as_public_support_route() {
    let headers = headers(&[]);
    let uri: Uri = "/api/announcements/announcement-1/read-status"
        .parse()
        .expect("uri should parse");
    let decision = classify_control_route(&http::Method::PATCH, &uri, &headers)
        .expect("route should classify");

    assert_eq!(decision.route_class.as_deref(), Some("public_support"));
    assert_eq!(decision.route_family.as_deref(), Some("announcement_user"));
    assert_eq!(decision.route_kind.as_deref(), Some("read_status"));
    assert_eq!(
        decision.auth_endpoint_signature.as_deref(),
        Some("user:announcements")
    );
    assert!(!decision.is_execution_runtime_candidate());
}

#[test]
fn classifies_announcement_read_all_as_public_support_route() {
    let headers = headers(&[]);
    let uri: Uri = "/api/announcements/read-all"
        .parse()
        .expect("uri should parse");
    let decision =
        classify_control_route(&http::Method::POST, &uri, &headers).expect("route should classify");

    assert_eq!(decision.route_class.as_deref(), Some("public_support"));
    assert_eq!(decision.route_family.as_deref(), Some("announcement_user"));
    assert_eq!(decision.route_kind.as_deref(), Some("read_all"));
    assert_eq!(
        decision.auth_endpoint_signature.as_deref(),
        Some("user:announcements")
    );
    assert!(!decision.is_execution_runtime_candidate());
}

#[test]
fn classifies_wallet_routes_as_public_support_route() {
    let headers = headers(&[]);
    for (method, uri, route_kind) in [
        (http::Method::GET, "/api/wallet/balance", "balance"),
        (
            http::Method::GET,
            "/api/wallet/transactions?limit=20",
            "transactions",
        ),
        (http::Method::GET, "/api/wallet/flow?limit=20", "flow"),
        (http::Method::GET, "/api/wallet/today-cost", "today_cost"),
        (
            http::Method::GET,
            "/api/wallet/recharge?limit=20",
            "list_recharge_orders",
        ),
        (
            http::Method::POST,
            "/api/wallet/recharge",
            "create_recharge_order",
        ),
        (
            http::Method::GET,
            "/api/wallet/recharge/order-1",
            "recharge_detail",
        ),
        (
            http::Method::GET,
            "/api/wallet/refunds?limit=20",
            "list_refunds",
        ),
        (
            http::Method::GET,
            "/api/wallet/refunds/eligible-providers",
            "refund_eligible_providers",
        ),
        (http::Method::POST, "/api/wallet/refunds", "create_refund"),
        (
            http::Method::GET,
            "/api/wallet/refunds/refund-1",
            "refund_detail",
        ),
    ] {
        let uri: Uri = uri.parse().expect("uri should parse");
        let decision =
            classify_control_route(&method, &uri, &headers).expect("route should classify");

        assert_eq!(decision.route_class.as_deref(), Some("public_support"));
        assert_eq!(decision.route_family.as_deref(), Some("wallet"));
        assert_eq!(decision.route_kind.as_deref(), Some(route_kind));
        assert_eq!(
            decision.auth_endpoint_signature.as_deref(),
            Some("user:wallet")
        );
        assert!(!decision.is_execution_runtime_candidate());
    }
}

#[test]
fn classifies_users_me_routes_as_public_support_route() {
    let headers = headers(&[]);
    for (method, uri, route_kind) in [
        (http::Method::GET, "/api/users/me", "detail"),
        (http::Method::PUT, "/api/users/me", "update_detail"),
        (http::Method::PATCH, "/api/users/me/password", "password"),
        (http::Method::GET, "/api/users/me/sessions", "sessions"),
        (
            http::Method::DELETE,
            "/api/users/me/sessions/others",
            "sessions_others_delete",
        ),
        (
            http::Method::PATCH,
            "/api/users/me/sessions/session-1",
            "session_update",
        ),
        (
            http::Method::GET,
            "/api/users/me/api-keys/key-1",
            "api_key_detail",
        ),
        (
            http::Method::POST,
            "/api/users/me/api-keys",
            "api_keys_create",
        ),
        (
            http::Method::POST,
            "/api/users/me/api-keys/key-1/install-sessions",
            "api_key_install_session_create",
        ),
        (
            http::Method::PUT,
            "/api/users/me/api-keys/key-1",
            "api_key_update",
        ),
        (
            http::Method::PATCH,
            "/api/users/me/api-keys/key-1",
            "api_key_patch",
        ),
        (
            http::Method::DELETE,
            "/api/users/me/api-keys/key-1",
            "api_key_delete",
        ),
        (
            http::Method::PUT,
            "/api/users/me/api-keys/key-1/providers",
            "api_key_providers_update",
        ),
        (
            http::Method::PUT,
            "/api/users/me/api-keys/key-1/capabilities",
            "api_key_capabilities_update",
        ),
        (
            http::Method::GET,
            "/api/users/me/available-models",
            "available_models",
        ),
        (
            http::Method::GET,
            "/api/users/me/routing-groups",
            "routing_groups",
        ),
        (
            http::Method::GET,
            "/api/users/me/vscodex/devices",
            "vscodex_devices_list",
        ),
        (
            http::Method::POST,
            "/api/users/me/vscodex/pairings",
            "vscodex_pairing_create",
        ),
        (
            http::Method::DELETE,
            "/api/users/me/vscodex/devices/device-1",
            "vscodex_device_delete",
        ),
        (
            http::Method::POST,
            "/api/users/me/vscodex/ws-tickets",
            "vscodex_ws_ticket_create",
        ),
        (
            http::Method::PUT,
            "/api/users/me/model-capabilities",
            "model_capabilities_update",
        ),
        (
            http::Method::GET,
            "/api/me/management-tokens",
            "management_tokens_list",
        ),
        (
            http::Method::POST,
            "/api/me/management-tokens",
            "management_tokens_create",
        ),
        (
            http::Method::GET,
            "/api/me/management-tokens/token-1",
            "management_token_detail",
        ),
        (
            http::Method::PUT,
            "/api/me/management-tokens/token-1",
            "management_token_update",
        ),
        (
            http::Method::DELETE,
            "/api/me/management-tokens/token-1",
            "management_token_delete",
        ),
        (
            http::Method::PATCH,
            "/api/me/management-tokens/token-1/status",
            "management_token_toggle",
        ),
        (
            http::Method::POST,
            "/api/me/management-tokens/token-1/regenerate",
            "management_token_regenerate",
        ),
    ] {
        let uri: Uri = uri.parse().expect("uri should parse");
        let decision =
            classify_control_route(&method, &uri, &headers).expect("route should classify");

        assert_eq!(decision.route_class.as_deref(), Some("public_support"));
        assert_eq!(decision.route_family.as_deref(), Some("users_me"));
        assert_eq!(decision.route_kind.as_deref(), Some(route_kind));
        assert_eq!(
            decision.auth_endpoint_signature.as_deref(),
            Some("user:self")
        );
        assert!(!decision.is_execution_runtime_candidate());
    }
}

#[test]
fn vscodex_post_routes_buffer_request_body() {
    let headers = headers(&[]);
    for path in [
        "/api/vscodex/pair",
        "/api/users/me/vscodex/pairings",
        "/api/users/me/vscodex/ws-tickets",
    ] {
        let uri: Uri = path.parse().expect("uri should parse");
        let decision = classify_control_route(&http::Method::POST, &uri, &headers)
            .expect("route should classify");
        let context = GatewayPublicRequestContext::from_request_parts(
            "trace-vscodex",
            &http::Method::POST,
            &uri,
            &headers,
            Some(decision),
        );

        assert!(
            local_proxy_route_requires_buffered_body(&context),
            "{path} should buffer its JSON body"
        );
    }
}

#[test]
fn classifies_public_vscodex_pairing_exchange() {
    let headers = headers(&[]);
    let uri: Uri = "/api/vscodex/pair".parse().expect("uri should parse");
    let decision =
        classify_control_route(&http::Method::POST, &uri, &headers).expect("route should classify");

    assert_eq!(decision.route_class.as_deref(), Some("public_support"));
    assert_eq!(decision.route_family.as_deref(), Some("vscodex"));
    assert_eq!(decision.route_kind.as_deref(), Some("pairing_exchange"));
    assert_eq!(
        decision.auth_endpoint_signature.as_deref(),
        Some("public:vscodex")
    );
    assert!(!decision.is_execution_runtime_candidate());
}

#[test]
fn classifies_ccswitch_usage_as_api_key_public_support_route() {
    let headers = headers(&[]);
    let uri: Uri = "/api/ccswitch/usage".parse().expect("uri should parse");
    let decision =
        classify_control_route(&http::Method::GET, &uri, &headers).expect("route should classify");

    assert_eq!(decision.route_class.as_deref(), Some("public_support"));
    assert_eq!(decision.route_family.as_deref(), Some("ccswitch"));
    assert_eq!(decision.route_kind.as_deref(), Some("usage"));
    assert_eq!(
        decision.auth_endpoint_signature.as_deref(),
        Some("aether:ccswitch_usage")
    );
    assert!(!decision.is_execution_runtime_candidate());
}

#[test]
fn user_api_key_install_session_create_buffers_request_body() {
    let headers = headers(&[]);
    let uri: Uri = "/api/users/me/api-keys/key-1/install-sessions"
        .parse()
        .expect("uri should parse");
    let decision =
        classify_control_route(&http::Method::POST, &uri, &headers).expect("route should classify");
    let context = GatewayPublicRequestContext::from_request_parts(
        "trace-install-session",
        &http::Method::POST,
        &uri,
        &headers,
        Some(decision),
    );

    assert!(local_proxy_route_requires_buffered_body(&context));
}

#[test]
fn classifies_payment_callback_as_public_support_route() {
    let headers = headers(&[]);
    let uri: Uri = "/api/payment/callback/alipay"
        .parse()
        .expect("uri should parse");
    let decision =
        classify_control_route(&http::Method::POST, &uri, &headers).expect("route should classify");

    assert_eq!(decision.route_class.as_deref(), Some("public_support"));
    assert_eq!(decision.route_family.as_deref(), Some("payment_callback"));
    assert_eq!(decision.route_kind.as_deref(), Some("callback"));
    assert_eq!(
        decision.auth_endpoint_signature.as_deref(),
        Some("public:payment")
    );
    assert!(!decision.is_execution_runtime_candidate());
}

#[test]
fn classifies_epay_callback_routes_as_public_support_route() {
    let headers = headers(&[]);
    for (method, uri, route_kind) in [
        (http::Method::GET, "/api/payment/epay/notify", "epay_notify"),
        (
            http::Method::POST,
            "/api/payment/epay/notify",
            "epay_notify",
        ),
        (http::Method::GET, "/api/payment/epay/return", "epay_return"),
        (
            http::Method::POST,
            "/api/payment/epay/return",
            "epay_return",
        ),
    ] {
        let uri: Uri = uri.parse().expect("uri should parse");
        let decision =
            classify_control_route(&method, &uri, &headers).expect("route should classify");

        assert_eq!(decision.route_class.as_deref(), Some("public_support"));
        assert_eq!(decision.route_family.as_deref(), Some("payment_callback"));
        assert_eq!(decision.route_kind.as_deref(), Some(route_kind));
        assert_eq!(
            decision.auth_endpoint_signature.as_deref(),
            Some("public:payment")
        );
        assert!(!decision.is_execution_runtime_candidate());
    }
}

#[test]
fn epay_post_callback_routes_buffer_request_body() {
    let headers = headers(&[]);
    for path in ["/api/payment/epay/notify", "/api/payment/epay/return"] {
        let uri: Uri = path.parse().expect("uri should parse");
        let decision = classify_control_route(&http::Method::POST, &uri, &headers)
            .expect("route should classify");
        let context = GatewayPublicRequestContext::from_request_parts(
            "trace-epay-callback",
            &http::Method::POST,
            &uri,
            &headers,
            Some(decision),
        );

        assert!(
            local_proxy_route_requires_buffered_body(&context),
            "POST {path} should buffer request body"
        );
    }
}

#[test]
fn classifies_billing_plan_routes_as_public_support_routes() {
    let headers = headers(&[]);
    for (method, uri, route_kind, signature) in [
        (
            http::Method::GET,
            "/api/billing/plans",
            "plans",
            "public:billing",
        ),
        (
            http::Method::POST,
            "/api/billing/plans/plan-1/checkout",
            "plan_checkout",
            "user:billing",
        ),
        (
            http::Method::GET,
            "/api/billing/entitlements",
            "entitlements",
            "user:billing",
        ),
    ] {
        let uri: Uri = uri.parse().expect("uri should parse");
        let decision =
            classify_control_route(&method, &uri, &headers).expect("route should classify");

        assert_eq!(decision.route_class.as_deref(), Some("public_support"));
        assert_eq!(decision.route_family.as_deref(), Some("billing"));
        assert_eq!(decision.route_kind.as_deref(), Some(route_kind));
        assert_eq!(decision.auth_endpoint_signature.as_deref(), Some(signature));
        assert!(!decision.is_execution_runtime_candidate());
    }
}

#[test]
fn billing_plan_checkout_buffers_request_body() {
    let headers = headers(&[]);
    let uri: Uri = "/api/billing/plans/plan-1/checkout"
        .parse()
        .expect("uri should parse");
    let decision =
        classify_control_route(&http::Method::POST, &uri, &headers).expect("route should classify");
    let context = GatewayPublicRequestContext::from_request_parts(
        "trace-billing-checkout",
        &http::Method::POST,
        &uri,
        &headers,
        Some(decision),
    );

    assert!(local_proxy_route_requires_buffered_body(&context));
}

#[test]
fn classifies_public_catalog_providers_as_public_support_route() {
    let headers = headers(&[]);
    let uri: Uri = "/api/public/providers?limit=20"
        .parse()
        .expect("uri should parse");
    let decision =
        classify_control_route(&http::Method::GET, &uri, &headers).expect("route should classify");

    assert_eq!(decision.route_class.as_deref(), Some("public_support"));
    assert_eq!(decision.route_family.as_deref(), Some("public_catalog"));
    assert_eq!(decision.route_kind.as_deref(), Some("providers"));
    assert_eq!(
        decision.auth_endpoint_signature.as_deref(),
        Some("public:catalog")
    );
    assert!(!decision.is_execution_runtime_candidate());
}

#[test]
fn classifies_public_catalog_models_as_public_support_route() {
    let headers = headers(&[]);
    let uri: Uri = "/api/public/models?provider_id=provider-openai"
        .parse()
        .expect("uri should parse");
    let decision =
        classify_control_route(&http::Method::GET, &uri, &headers).expect("route should classify");

    assert_eq!(decision.route_class.as_deref(), Some("public_support"));
    assert_eq!(decision.route_family.as_deref(), Some("public_catalog"));
    assert_eq!(decision.route_kind.as_deref(), Some("models"));
    assert_eq!(
        decision.auth_endpoint_signature.as_deref(),
        Some("public:catalog")
    );
    assert!(!decision.is_execution_runtime_candidate());
}

#[test]
fn classifies_public_catalog_search_models_as_public_support_route() {
    let headers = headers(&[]);
    let uri: Uri = "/api/public/search/models?q=gpt"
        .parse()
        .expect("uri should parse");
    let decision =
        classify_control_route(&http::Method::GET, &uri, &headers).expect("route should classify");

    assert_eq!(decision.route_class.as_deref(), Some("public_support"));
    assert_eq!(decision.route_family.as_deref(), Some("public_catalog"));
    assert_eq!(decision.route_kind.as_deref(), Some("search_models"));
    assert_eq!(
        decision.auth_endpoint_signature.as_deref(),
        Some("public:catalog")
    );
    assert!(!decision.is_execution_runtime_candidate());
}

#[test]
fn classifies_public_catalog_stats_as_public_support_route() {
    let headers = headers(&[]);
    let uri: Uri = "/api/public/stats".parse().expect("uri should parse");
    let decision =
        classify_control_route(&http::Method::GET, &uri, &headers).expect("route should classify");

    assert_eq!(decision.route_class.as_deref(), Some("public_support"));
    assert_eq!(decision.route_family.as_deref(), Some("public_catalog"));
    assert_eq!(decision.route_kind.as_deref(), Some("stats"));
    assert_eq!(
        decision.auth_endpoint_signature.as_deref(),
        Some("public:catalog")
    );
    assert!(!decision.is_execution_runtime_candidate());
}

#[test]
fn classifies_public_catalog_global_models_as_public_support_route() {
    let headers = headers(&[]);
    let uri: Uri = "/api/public/global-models?limit=10"
        .parse()
        .expect("uri should parse");
    let decision =
        classify_control_route(&http::Method::GET, &uri, &headers).expect("route should classify");

    assert_eq!(decision.route_class.as_deref(), Some("public_support"));
    assert_eq!(decision.route_family.as_deref(), Some("public_catalog"));
    assert_eq!(decision.route_kind.as_deref(), Some("global_models"));
    assert_eq!(
        decision.auth_endpoint_signature.as_deref(),
        Some("public:catalog")
    );
    assert!(!decision.is_execution_runtime_candidate());
}

#[test]
fn classifies_public_catalog_health_api_formats_as_public_support_route() {
    let headers = headers(&[]);
    let uri: Uri = "/api/public/health/api-formats?lookback_hours=12"
        .parse()
        .expect("uri should parse");
    let decision =
        classify_control_route(&http::Method::GET, &uri, &headers).expect("route should classify");

    assert_eq!(decision.route_class.as_deref(), Some("public_support"));
    assert_eq!(decision.route_family.as_deref(), Some("public_catalog"));
    assert_eq!(decision.route_kind.as_deref(), Some("health_api_formats"));
    assert_eq!(
        decision.auth_endpoint_signature.as_deref(),
        Some("public:catalog")
    );
    assert!(!decision.is_execution_runtime_candidate());
}

#[test]
fn classifies_public_catalog_health_models_as_public_support_route() {
    let headers = headers(&[]);
    let uri: Uri = "/api/public/health/models?lookback_hours=12"
        .parse()
        .expect("uri should parse");
    let decision =
        classify_control_route(&http::Method::GET, &uri, &headers).expect("route should classify");

    assert_eq!(decision.route_class.as_deref(), Some("public_support"));
    assert_eq!(decision.route_family.as_deref(), Some("public_catalog"));
    assert_eq!(decision.route_kind.as_deref(), Some("health_models"));
    assert_eq!(
        decision.auth_endpoint_signature.as_deref(),
        Some("public:catalog")
    );
    assert!(!decision.is_execution_runtime_candidate());
}

#[test]
fn classifies_public_catalog_health_related_as_public_support_route() {
    let headers = headers(&[]);
    let uri: Uri = "/api/public/health/related?dimension=endpoint&value=openai%3Achat"
        .parse()
        .expect("uri should parse");
    let decision =
        classify_control_route(&http::Method::GET, &uri, &headers).expect("route should classify");

    assert_eq!(decision.route_class.as_deref(), Some("public_support"));
    assert_eq!(decision.route_family.as_deref(), Some("public_catalog"));
    assert_eq!(decision.route_kind.as_deref(), Some("health_related"));
    assert_eq!(
        decision.auth_endpoint_signature.as_deref(),
        Some("public:catalog")
    );
    assert!(!decision.is_execution_runtime_candidate());
}

#[test]
fn classifies_auth_registration_settings_as_public_support_route() {
    let headers = headers(&[]);
    let uri: Uri = "/api/auth/registration-settings"
        .parse()
        .expect("uri should parse");
    let decision =
        classify_control_route(&http::Method::GET, &uri, &headers).expect("route should classify");

    assert_eq!(decision.route_class.as_deref(), Some("public_support"));
    assert_eq!(decision.route_family.as_deref(), Some("auth_public"));
    assert_eq!(
        decision.route_kind.as_deref(),
        Some("registration_settings")
    );
    assert_eq!(
        decision.auth_endpoint_signature.as_deref(),
        Some("public:auth")
    );
    assert!(!decision.is_execution_runtime_candidate());
}

#[test]
fn classifies_auth_settings_as_public_support_route() {
    let headers = headers(&[]);
    let uri: Uri = "/api/auth/settings".parse().expect("uri should parse");
    let decision =
        classify_control_route(&http::Method::GET, &uri, &headers).expect("route should classify");

    assert_eq!(decision.route_class.as_deref(), Some("public_support"));
    assert_eq!(decision.route_family.as_deref(), Some("auth_public"));
    assert_eq!(decision.route_kind.as_deref(), Some("settings"));
    assert_eq!(
        decision.auth_endpoint_signature.as_deref(),
        Some("public:auth")
    );
    assert!(!decision.is_execution_runtime_candidate());
}

#[test]
fn classifies_auth_routes_as_public_support_route() {
    for (method, path, route_kind) in [
        (http::Method::POST, "/api/auth/login", "login"),
        (http::Method::POST, "/api/auth/refresh", "refresh"),
        (http::Method::POST, "/api/auth/register", "register"),
        (http::Method::GET, "/api/auth/me", "me"),
        (http::Method::POST, "/api/auth/logout", "logout"),
        (
            http::Method::POST,
            "/api/auth/send-verification-code",
            "send_verification_code",
        ),
        (http::Method::POST, "/api/auth/verify-email", "verify_email"),
        (
            http::Method::POST,
            "/api/auth/verification-status",
            "verification_status",
        ),
    ] {
        let headers = headers(&[]);
        let uri: Uri = path.parse().expect("uri should parse");
        let decision =
            classify_control_route(&method, &uri, &headers).expect("route should classify");

        assert_eq!(decision.route_class.as_deref(), Some("public_support"));
        assert_eq!(decision.route_family.as_deref(), Some("auth"));
        assert_eq!(decision.route_kind.as_deref(), Some(route_kind));
        assert_eq!(
            decision.auth_endpoint_signature.as_deref(),
            Some("user:auth")
        );
        assert!(!decision.is_execution_runtime_candidate());
    }
}

#[test]
fn does_not_classify_state_changing_auth_routes_for_get() {
    for path in [
        "/api/auth/login",
        "/api/auth/refresh",
        "/api/auth/register",
        "/api/auth/logout",
        "/api/auth/send-verification-code",
        "/api/auth/verify-email",
        "/api/auth/verification-status",
    ] {
        let headers = headers(&[]);
        let uri: Uri = path.parse().expect("uri should parse");
        assert!(
            classify_control_route(&http::Method::GET, &uri, &headers).is_none(),
            "state-changing auth route {path} must not accept GET"
        );
    }

    let headers = headers(&[]);
    let uri: Uri = "/api/auth/me".parse().expect("uri should parse");
    assert_eq!(
        classify_control_route(&http::Method::GET, &uri, &headers)
            .and_then(|decision| decision.route_kind),
        Some("me".to_string())
    );
}

#[test]
fn classifies_oauth_public_providers_route() {
    let headers = headers(&[]);
    let uri: Uri = "/api/oauth/providers".parse().expect("uri should parse");
    let decision =
        classify_control_route(&http::Method::GET, &uri, &headers).expect("route should classify");

    assert_eq!(decision.route_class.as_deref(), Some("public_support"));
    assert_eq!(decision.route_family.as_deref(), Some("oauth"));
    assert_eq!(decision.route_kind.as_deref(), Some("list_providers"));
    assert_eq!(
        decision.auth_endpoint_signature.as_deref(),
        Some("user:oauth")
    );
}

#[test]
fn classifies_oauth_public_authorize_route() {
    let headers = headers(&[]);
    let uri: Uri = "/api/oauth/linuxdo/authorize?client_device_id=device-1"
        .parse()
        .expect("uri should parse");
    let decision =
        classify_control_route(&http::Method::GET, &uri, &headers).expect("route should classify");

    assert_eq!(decision.route_class.as_deref(), Some("public_support"));
    assert_eq!(decision.route_family.as_deref(), Some("oauth"));
    assert_eq!(decision.route_kind.as_deref(), Some("authorize"));
    assert_eq!(
        decision.auth_endpoint_signature.as_deref(),
        Some("user:oauth")
    );
}

#[test]
fn classifies_oauth_user_bindable_providers_route() {
    let headers = headers(&[]);
    let uri: Uri = "/api/user/oauth/bindable-providers"
        .parse()
        .expect("uri should parse");
    let decision =
        classify_control_route(&http::Method::GET, &uri, &headers).expect("route should classify");

    assert_eq!(decision.route_class.as_deref(), Some("public_support"));
    assert_eq!(decision.route_family.as_deref(), Some("oauth"));
    assert_eq!(decision.route_kind.as_deref(), Some("bindable_providers"));
    assert_eq!(
        decision.auth_endpoint_signature.as_deref(),
        Some("user:oauth")
    );
}

#[test]
fn classifies_oauth_user_bind_token_route() {
    let headers = headers(&[]);
    let uri: Uri = "/api/user/oauth/linuxdo/bind-token"
        .parse()
        .expect("uri should parse");
    let decision =
        classify_control_route(&http::Method::POST, &uri, &headers).expect("route should classify");

    assert_eq!(decision.route_class.as_deref(), Some("public_support"));
    assert_eq!(decision.route_family.as_deref(), Some("oauth"));
    assert_eq!(decision.route_kind.as_deref(), Some("bind_token"));
    assert_eq!(
        decision.auth_endpoint_signature.as_deref(),
        Some("user:oauth")
    );
}

#[test]
fn classifies_capabilities_list_as_public_support_route() {
    let headers = headers(&[]);
    let uri: Uri = "/api/capabilities".parse().expect("uri should parse");
    let decision =
        classify_control_route(&http::Method::GET, &uri, &headers).expect("route should classify");

    assert_eq!(decision.route_class.as_deref(), Some("public_support"));
    assert_eq!(decision.route_family.as_deref(), Some("capabilities"));
    assert_eq!(decision.route_kind.as_deref(), Some("list"));
    assert_eq!(
        decision.auth_endpoint_signature.as_deref(),
        Some("public:capabilities")
    );
    assert!(!decision.is_execution_runtime_candidate());
}

#[test]
fn classifies_capabilities_user_configurable_as_public_support_route() {
    let headers = headers(&[]);
    let uri: Uri = "/api/capabilities/user-configurable"
        .parse()
        .expect("uri should parse");
    let decision =
        classify_control_route(&http::Method::GET, &uri, &headers).expect("route should classify");

    assert_eq!(decision.route_class.as_deref(), Some("public_support"));
    assert_eq!(decision.route_family.as_deref(), Some("capabilities"));
    assert_eq!(decision.route_kind.as_deref(), Some("user_configurable"));
    assert_eq!(
        decision.auth_endpoint_signature.as_deref(),
        Some("public:capabilities")
    );
    assert!(!decision.is_execution_runtime_candidate());
}

#[test]
fn classifies_capabilities_model_as_public_support_route() {
    let headers = headers(&[]);
    let uri: Uri = "/api/capabilities/model/gpt-5"
        .parse()
        .expect("uri should parse");
    let decision =
        classify_control_route(&http::Method::GET, &uri, &headers).expect("route should classify");

    assert_eq!(decision.route_class.as_deref(), Some("public_support"));
    assert_eq!(decision.route_family.as_deref(), Some("capabilities"));
    assert_eq!(decision.route_kind.as_deref(), Some("model"));
    assert_eq!(
        decision.auth_endpoint_signature.as_deref(),
        Some("public:capabilities")
    );
    assert!(!decision.is_execution_runtime_candidate());
}

#[test]
fn classifies_modules_user_status_as_public_support_route() {
    let headers = headers(&[]);
    let uri: Uri = "/api/modules/user-status"
        .parse()
        .expect("uri should parse");
    let decision =
        classify_control_route(&http::Method::GET, &uri, &headers).expect("route should classify");

    assert_eq!(decision.route_class.as_deref(), Some("public_support"));
    assert_eq!(decision.route_family.as_deref(), Some("modules"));
    assert_eq!(decision.route_kind.as_deref(), Some("user_status"));
    assert_eq!(
        decision.auth_endpoint_signature.as_deref(),
        Some("public:modules")
    );
    assert!(!decision.is_execution_runtime_candidate());
}

#[test]
fn classifies_modules_auth_status_as_public_support_route() {
    let headers = headers(&[]);
    let uri: Uri = "/api/modules/auth-status"
        .parse()
        .expect("uri should parse");
    let decision =
        classify_control_route(&http::Method::GET, &uri, &headers).expect("route should classify");

    assert_eq!(decision.route_class.as_deref(), Some("public_support"));
    assert_eq!(decision.route_family.as_deref(), Some("modules"));
    assert_eq!(decision.route_kind.as_deref(), Some("auth_status"));
    assert_eq!(
        decision.auth_endpoint_signature.as_deref(),
        Some("public:modules")
    );
    assert!(!decision.is_execution_runtime_candidate());
}

#[test]
fn classifies_system_catalog_provider_detail_as_public_support_route() {
    let headers = headers(&[]);
    let uri: Uri = "/v1/providers/provider-openai"
        .parse()
        .expect("uri should parse");
    let decision =
        classify_control_route(&http::Method::GET, &uri, &headers).expect("route should classify");

    assert_eq!(decision.route_class.as_deref(), Some("public_support"));
    assert_eq!(decision.route_family.as_deref(), Some("system_catalog"));
    assert_eq!(decision.route_kind.as_deref(), Some("provider_detail"));
    assert_eq!(
        decision.auth_endpoint_signature.as_deref(),
        Some("public:system_catalog")
    );
    assert!(!decision.is_execution_runtime_candidate());
}
