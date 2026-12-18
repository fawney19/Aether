use super::{normalize_payment_callback_base_url, normalize_payment_https_url};

#[test]
fn payment_urls_require_absolute_https_without_embedded_credentials() {
    assert_eq!(
        normalize_payment_https_url(" https://pay.example/submit.php ", "endpoint_url"),
        Ok("https://pay.example/submit.php".to_string())
    );

    for value in [
        "javascript:alert(1)",
        "data:text/html,attack",
        "//pay.example/submit.php",
        "/submit.php",
        "http://pay.example/submit.php",
        "https://user:secret@pay.example/submit.php",
        "https://pay.example/submit.php#fragment",
        "https://127.0.0.1/submit.php",
        "https://169.254.169.254/latest/meta-data",
        "https://[::1]/submit.php",
    ] {
        assert!(
            normalize_payment_https_url(value, "endpoint_url").is_err(),
            "unsafe URL should be rejected: {value}"
        );
    }
}

#[test]
fn callback_base_url_rejects_query_strings_and_trims_trailing_slashes() {
    assert_eq!(
        normalize_payment_callback_base_url("https://app.example/"),
        Ok("https://app.example".to_string())
    );
    assert!(normalize_payment_callback_base_url("https://app.example/?tenant=one").is_err());
}
