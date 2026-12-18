use super::*;

#[test]
fn raw_body_headers_are_explicitly_exposed_for_credentialed_requests() {
    let cors = FrontdoorCorsConfig::new(vec!["https://console.example".to_string()], true).unwrap();
    let mut headers = http::HeaderMap::new();
    headers.insert(
        "x-aether-body-field",
        HeaderValue::from_static("request_body"),
    );
    apply_frontdoor_cors_headers(&mut headers, &cors, "https://console.example", None);
    let exposed = headers[http::header::ACCESS_CONTROL_EXPOSE_HEADERS]
        .to_str()
        .unwrap()
        .to_ascii_lowercase();
    for name in [
        "x-aether-body-encoding",
        "x-aether-body-field",
        "x-aether-body-error",
        "x-aether-usage-id",
    ] {
        assert!(exposed.split(',').any(|header| header.trim() == name));
    }
    assert_eq!(
        headers[http::header::ACCESS_CONTROL_ALLOW_CREDENTIALS],
        "true"
    );
}
