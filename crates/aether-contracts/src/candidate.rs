//! Stable candidate diagnostics used in scheduling traces and usage metadata.
pub const UNCLASSIFIED_CANDIDATE_ERROR_TYPE: &str = "unclassified_error";
pub const UNCLASSIFIED_CANDIDATE_SKIP_REASON: &str = "unclassified_skip";

macro_rules! define_candidate_diagnostic_categories {
    ($constant:ident, $predicate:ident, [$($value:literal),+ $(,)?]) => {
        pub const $constant: &[&str] = &[$($value),+];

        fn $predicate(value: &str) -> bool {
            matches!(value, $($value)|+)
        }
    };
}

define_candidate_diagnostic_categories!(
    REQUEST_CANDIDATE_SKIP_REASONS,
    is_known_request_candidate_skip_reason,
    [
        "account_quota_exhausted",
        "api_key_concurrency_limit_reached",
        "auth_api_key_concurrency_limit_reached",
        "auth_channel_mismatch",
        "auth_snapshot_missing",
        "endpoint_api_format_changed",
        "endpoint_inactive",
        "format_conversion_disabled",
        "gemini_file_mapping_mismatch",
        "key_api_format_disabled",
        "key_circuit_open",
        "key_health_score_zero",
        "key_inactive",
        "key_model_disabled",
        "key_model_not_allowed",
        "key_rpm_exhausted",
        "mapped_model_missing",
        "oauth_invalid",
        "pool_account_blocked",
        "pool_account_exhausted",
        "pool_active_probe_sealed",
        "pool_cooldown",
        "pool_cost_limit_reached",
        "pool_group_exhausted",
        "pool_key_lease_busy",
        "pool_score_member_missing",
        "provider_concurrency_limit_reached",
        "provider_inactive",
        "provider_key_concurrency_limit_reached",
        "provider_quota_blocked",
        "provider_request_body_build_failed",
        "provider_request_body_missing",
        "routing_profile_disallowed_key",
        "routing_profile_disallowed_provider",
        "transport_api_format_mismatch",
        "transport_api_format_unsupported",
        "transport_auth_unavailable",
        "transport_body_rules_apply_failed",
        "transport_body_rules_unsupported",
        "transport_body_rules_unsupported_for_binary_upload",
        "transport_custom_path_unsupported",
        "transport_endpoint_kind_unsupported",
        "transport_header_rules_apply_failed",
        "transport_header_rules_unsupported",
        "transport_oauth_resolution_unsupported",
        "transport_operation_unsupported",
        "transport_profile_unsupported",
        "transport_provider_type_unsupported",
        "transport_proxy_or_profile_unsupported",
        "transport_proxy_unsupported",
        "transport_snapshot_missing",
        "transport_unsupported",
        "upstream_url_missing",
    ]
);

pub const REQUEST_CANDIDATE_ERROR_TYPE_ALIASES: &[(&str, &str)] = &[
    ("connecttimeout", "connect_timeout"),
    ("firstbytetimeout", "first_byte_timeout"),
    ("protocolerror", "protocol_error"),
    ("proxyerror", "proxy_error"),
    ("readtimeout", "read_timeout"),
    ("tlserror", "tls_error"),
];

define_candidate_diagnostic_categories!(
    REQUEST_CANDIDATE_ERROR_TYPES,
    is_known_request_candidate_error_type,
    [
        "api_error",
        "authentication_error",
        "all_candidates_skipped",
        "cancelled",
        "candidate_list_empty",
        "chatgpt_web_image_execution_unavailable",
        "client_delivery_failed",
        "connect_timeout",
        "control_fallback",
        "downstream_disconnect",
        "execution_runtime_http_error",
        "execution_runtime_stream_chunk_decode_error",
        "execution_runtime_stream_frame_decode_error",
        "execution_runtime_stream_non_success_status",
        "execution_runtime_stream_read_error",
        "execution_runtime_stream_rewrite_error",
        "execution_runtime_stream_rewrite_flush_error",
        "execution_runtime_sync_json_stream_bridge_error",
        "execution_runtime_unavailable",
        "first_byte_timeout",
        "gateway_admission_failed",
        "gateway_admission_timeout",
        "grok_execution_unavailable",
        "grok_upstream_error",
        "image_sync_total_timeout",
        "internal",
        "invalid_provider_success_response",
        "invalid_request_error",
        "kiro_web_search_mcp_unavailable",
        "local_stream_candidate_watchdog_timeout",
        "local_stream_attempt_cancelled",
        "local_sync_attempt_aborted",
        "local_sync_attempt_cancelled",
        "not_found_error",
        "no_local_stream_plans",
        "no_local_sync_plans",
        "overloaded_error",
        "permission_error",
        "plan_usage_limit_exceeded",
        "provider_request_body_build_failed",
        "provider_request_body_missing",
        "protocol_error",
        "proxy_error",
        "rate_limit_error",
        "read_timeout",
        "resource_exhausted",
        "retryable_upstream_status",
        "server_error",
        "stream_http_error",
        "stream_missing_terminal_event",
        "stream_terminal_error",
        "success_failover_pattern",
        "tls_error",
        "upstream4xx",
        "upstream5xx",
        "upstream_error",
        "upstream_response_decode_failed",
        "upstream_response_too_large",
        "upstream_url_missing",
        "websocket_cancelled",
        "windsurf_native_execution_unavailable",
    ]
);

pub fn sanitize_request_candidate_skip_reason(value: Option<String>) -> Option<String> {
    let value = value?;
    let normalized = value.trim().to_ascii_lowercase();
    let safe = if is_known_request_candidate_skip_reason(normalized.as_str()) {
        normalized
    } else {
        UNCLASSIFIED_CANDIDATE_SKIP_REASON.to_string()
    };
    Some(safe)
}

pub fn sanitize_request_candidate_error_type(value: Option<String>) -> Option<String> {
    let value = value?;
    let normalized = value.trim().to_ascii_lowercase();
    let safe = REQUEST_CANDIDATE_ERROR_TYPE_ALIASES
        .iter()
        .find_map(|(alias, canonical)| (normalized == *alias).then_some(*canonical))
        .map(str::to_string)
        .or_else(|| {
            is_known_request_candidate_error_type(normalized.as_str()).then_some(normalized)
        })
        .unwrap_or_else(|| UNCLASSIFIED_CANDIDATE_ERROR_TYPE.to_string());
    Some(safe)
}
