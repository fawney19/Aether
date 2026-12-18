use axum::{body::Body, http, response::Response};

pub(super) use super::{
    build_auth_error_response, build_auth_json_response, AppState, GatewayPublicRequestContext,
};

mod alipay;
pub(super) mod epay;
pub(super) mod gateway;
mod repository;
mod route;
mod shared;
mod stripe;
#[cfg(test)]
mod test_support;
mod wxpay;

use self::repository::{
    handle_payment_callback_input_with_wallet_repository,
    handle_payment_callback_with_wallet_repository,
    process_payment_callback_input_with_wallet_repository,
    reconcile_payment_callback_referral_rewards,
};
use self::shared::NormalizedPaymentCallbackRequest;

const PAYMENT_CALLBACK_STORAGE_UNAVAILABLE_DETAIL: &str = "支付回调存储暂不可用";
const PAYMENT_CALLBACK_PROCESSING_FAILED_DETAIL: &str = "支付回调处理失败";

fn build_payment_callback_storage_unavailable_response() -> Response<Body> {
    // This is an intentional, stable public error.  Do not route it through
    // the generic 5xx sanitizer: payment providers use the detail to decide
    // whether a callback should be retried, and the message contains no
    // implementation detail.
    build_auth_json_response(
        http::StatusCode::SERVICE_UNAVAILABLE,
        serde_json::json!({
            "detail": PAYMENT_CALLBACK_STORAGE_UNAVAILABLE_DETAIL,
        }),
        None,
    )
}

fn build_payment_callback_processing_failed_response() -> Response<Body> {
    build_auth_json_response(
        http::StatusCode::INTERNAL_SERVER_ERROR,
        serde_json::json!({
            "detail": PAYMENT_CALLBACK_PROCESSING_FAILED_DETAIL,
        }),
        None,
    )
}

pub(super) async fn maybe_build_local_payment_callback_response(
    state: &AppState,
    request_context: &GatewayPublicRequestContext,
    headers: &http::HeaderMap,
    request_body: Option<&axum::body::Bytes>,
) -> Option<Response<Body>> {
    route::maybe_build_local_payment_callback_route_response(
        state,
        request_context,
        headers,
        request_body,
    )
    .await
}

#[cfg(test)]
mod tests;
