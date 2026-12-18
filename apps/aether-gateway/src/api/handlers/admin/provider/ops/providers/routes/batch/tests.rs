use super::parse_provider_ids;
use axum::body::Bytes;

#[test]
fn provider_ops_batch_ids_are_deduplicated_without_reordering() {
    let body =
        Bytes::from_static(br#"{"provider_ids":["provider-1"," provider-1 ","provider-2"]}"#);
    assert_eq!(
        parse_provider_ids(&body).expect("valid ids"),
        vec!["provider-1".to_string(), "provider-2".to_string()]
    );
}

#[test]
fn provider_ops_batch_ids_reject_non_string_entries() {
    let body = Bytes::from_static(br#"{"provider_ids":["provider-1",42]}"#);
    assert!(parse_provider_ids(&body).is_err());
}
