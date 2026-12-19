use super::{
    auth_email_is_verified, auth_password_policy_level, base_url_from_request,
    build_auth_error_response, build_auth_json_response, build_auth_refresh_cookie_clear_header,
    build_auth_wallet_summary_payload, consume_auth_email_registration_proof,
    decrypt_catalog_secret_with_fallbacks, encrypt_catalog_secret_with_fallbacks, handle_auth_me,
    handle_users_me_api_key_install_session_create, handle_users_me_vscodex_request,
    query_param_optional_bool, query_param_value, resolve_authenticated_local_user,
    sanitize_public_model_capabilities, sanitize_public_model_config_for_user,
    sanitize_public_tiered_pricing, unix_secs_to_rfc3339,
    users_me_api_key_install_sessions_path_matches, validate_auth_register_password, AppState,
    AuthenticatedLocalUserContext, GatewayPublicRequestContext, PUBLIC_CAPABILITY_DEFINITIONS,
};
use crate::api::admin_api::build_admin_endpoint_health_status_payload;
use crate::api::handlers::internal::build_management_token_payload;
use crate::api::handlers::shared::{
    admin_stats_bad_request_response, parse_bounded_u32, round_to, AdminStatsTimeRange,
    AdminStatsUsageFilter,
};

const USERS_ME_AVAILABLE_MODELS_FETCH_LIMIT: usize = 1000;

mod management_tokens;
use management_tokens::*;

mod api_keys;
use api_keys::*;
mod usage;
use usage::*;
mod catalog;
use catalog::*;
mod routing_groups;
use routing_groups::*;
mod preferences;
use preferences::*;
mod referral;
use referral::*;
mod profile;
use profile::*;
mod sessions;
mod tasks;
use sessions::*;
mod shared;
use shared::*;
mod routes;
use routes::*;

pub(super) use self::routes::maybe_build_local_users_me_response;
