use super::{stripe_callback_projection, stripe_signature_matches_at};
use crate::api::handlers::shared::stripe_amount_to_major;
use hmac::{Hmac, Mac};
use serde_json::json;
use sha2::Sha256;

#[test]
fn stripe_signature_matches_raw_body() {
    let body = br#"{"id":"evt_1","type":"payment_intent.succeeded"}"#;
    let secret = "whsec_test";
    let timestamp = 1_800_000_000_i64;
    let mut mac = Hmac::<Sha256>::new_from_slice(secret.as_bytes()).expect("hmac");
    mac.update(timestamp.to_string().as_bytes());
    mac.update(b".");
    mac.update(body);
    let signature = mac
        .finalize()
        .into_bytes()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect::<String>();
    let header = format!("t={timestamp},v1={signature}");

    assert!(
        stripe_signature_matches_at(secret, &header, body, timestamp)
            .expect("signature check should run")
    );
    assert!(
        !stripe_signature_matches_at("wrong", &header, body, timestamp)
            .expect("signature check should run")
    );
    assert!(
        !stripe_signature_matches_at(secret, "t=-9223372036854775808,v1=00", body, i64::MAX,)
            .expect("extreme timestamp should be rejected without overflow")
    );
}

#[test]
fn stripe_callback_amount_handles_zero_and_two_decimal_currencies() {
    assert_eq!(stripe_amount_to_major(1234, "usd"), 12.34);
    assert_eq!(stripe_amount_to_major(1234, "jpy"), 1234.0);
}

#[test]
fn stripe_callback_projection_does_not_persist_raw_customer_or_secret_fields() {
    let event = json!({
        "id": "evt_1",
        "account": "acct_connected",
        "data": {
            "object": {
                "client_secret": "pi_1_secret_replayable",
                "receipt_email": "payer@example.com",
                "shipping": {"address": {"line1": "private address"}}
            }
        }
    });

    let projection = stripe_callback_projection(&event, "pi_1", "po_1", 12.34, "USD", Some("card"));
    assert_eq!(projection["event_id"], "evt_1");
    assert_eq!(projection["gateway_order_id"], "pi_1");
    assert_eq!(projection["order_no"], "po_1");
    assert_eq!(projection["payment_channel"], "card");

    let encoded = projection.to_string();
    for forbidden in [
        "client_secret",
        "replayable",
        "receipt_email",
        "payer@example.com",
        "shipping",
        "private address",
        "acct_connected",
    ] {
        assert!(!encoded.contains(forbidden), "persisted {forbidden}");
    }
}
