use super::super::{
    build_auth_error_response, build_auth_json_response, build_wallet_payload, http,
    parse_wallet_limit, parse_wallet_offset, resolve_authenticated_local_user, AppState, Body,
    GatewayPublicRequestContext, Response,
};
use super::wallet_payment_order_payload_from_record;
use crate::api::handlers::shared::console::Pagination;
use aether_data_runtime::repository::wallet::WalletLookupKey;
use serde_json::{json, Value};
use std::collections::BTreeSet;

const MAX_TRACKED_ORDERS: usize = 32;

fn tracked_orders(query: Option<&str>) -> Result<Vec<String>, &'static str> {
    let mut ids = BTreeSet::new();
    for (key, value) in url::form_urlencoded::parse(query.unwrap_or_default().as_bytes()) {
        if key != "track_ids" {
            continue;
        }
        if !ids.is_empty() {
            return Err("Duplicate track_ids parameter");
        }
        for id in value.split(',') {
            if id.is_empty()
                || id.len() > 64
                || !id
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
                || !ids.insert(id.to_owned())
                || ids.len() > MAX_TRACKED_ORDERS
            {
                return Err("track_ids must contain 1 to 32 distinct order IDs");
            }
        }
    }
    Ok(ids.into_iter().collect())
}

fn unavailable() -> Response<Body> {
    build_auth_error_response(
        http::StatusCode::INTERNAL_SERVER_ERROR,
        "Wallet order history temporarily unavailable",
        false,
    )
}

pub(in super::super) async fn handle_wallet_recharge_list(
    state: &AppState,
    request_context: &GatewayPublicRequestContext,
    headers: &http::HeaderMap,
) -> Response<Body> {
    let auth = match resolve_authenticated_local_user(state, request_context, headers).await {
        Ok(value) => value,
        Err(response) => return response,
    };
    let query = request_context.request_query_string.as_deref();
    let limit = match parse_wallet_limit(query) {
        Ok(value) => value,
        Err(detail) => {
            return build_auth_error_response(http::StatusCode::BAD_REQUEST, detail, false)
        }
    };
    let offset = match parse_wallet_offset(query) {
        Ok(value) => value,
        Err(detail) => {
            return build_auth_error_response(http::StatusCode::BAD_REQUEST, detail, false)
        }
    };
    let mut tracked = match tracked_orders(query) {
        Ok(ids) => ids,
        Err(detail) => {
            return build_auth_error_response(http::StatusCode::BAD_REQUEST, detail, false)
        }
    };
    let user_id = &auth.user.id;
    let (wallet, page) = tokio::join!(
        state.find_wallet(WalletLookupKey::UserId(user_id)),
        state.list_wallet_payment_orders_by_user_id(user_id, limit, offset),
    );
    let (Ok(wallet), Ok(page)) = (wallet, page) else {
        return unavailable();
    };
    let items = page
        .items
        .iter()
        .map(wallet_payment_order_payload_from_record)
        .collect::<Vec<_>>();
    let total = page.total;
    #[cfg(test)]
    let (items, total) =
        if !state.has_database_wallet_data_writer() && items.is_empty() && total == 0 {
            let (items, total) =
                super::super::wallet_test_recharge_orders_for_user(user_id, limit, offset);
            (
                items
                    .into_iter()
                    .map(super::wallet_test_recharge_public_payload)
                    .collect(),
                total,
            )
        } else {
            (items, total)
        };

    let mut payload = build_wallet_payload(wallet.as_ref());
    if !tracked.is_empty() {
        // Visible orders are authoritative. The common case needs no extra SQL.
        tracked.retain(|id| !items.iter().any(|item| item["id"].as_str() == Some(id)));
        let statuses = if tracked.is_empty() {
            Default::default()
        } else {
            match state.wallet_recharge_statuses(user_id, &tracked).await {
                Ok(statuses) => statuses,
                Err(_) => return unavailable(),
            }
        };
        payload["tracked_statuses"] = json!(statuses);
    }
    payload["items"] = Value::Array(items);
    payload["total"] = json!(total);
    payload["limit"] = json!(limit);
    payload["offset"] = json!(offset);
    payload["pagination"] = json!(Pagination::offset(total, limit, offset));
    build_auth_json_response(http::StatusCode::OK, payload, None)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recharge_tracking_bounds_and_decodes_the_optional_id_list() {
        assert!(tracked_orders(Some("limit=20")).unwrap().is_empty());
        assert_eq!(
            tracked_orders(Some("offset=2&track_ids=order-a%2Corder_b")).unwrap(),
            ["order-a", "order_b"]
        );
        for invalid in [
            "track_ids=",
            "track_ids=x&track_ids=y",
            "track_ids=x,x",
            "track_ids=abc%2Fxyz",
            "track_ids=x,",
        ] {
            assert!(tracked_orders(Some(invalid)).is_err());
        }
        let ids = (0..MAX_TRACKED_ORDERS)
            .map(|id| id.to_string())
            .collect::<Vec<_>>()
            .join(",");
        assert!(tracked_orders(Some(&format!("track_ids={ids}"))).is_ok());
        assert!(tracked_orders(Some(&format!("track_ids={ids},extra"))).is_err());
    }
}
