use super::*;

#[test]
fn plaintext_management_token_responses_are_never_cacheable() {
    let response = admin_management_token_secret_response(
        Json(json!({ "token": "ae-secret" })).into_response(),
    );

    assert_eq!(
        response.headers().get(http::header::CACHE_CONTROL),
        Some(&http::HeaderValue::from_static("no-store"))
    );
}
