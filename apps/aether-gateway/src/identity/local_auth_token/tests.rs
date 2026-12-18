use super::{
    create_local_auth_token, decode_local_auth_token, local_auth_jwt_secret,
    local_auth_token_identity_matches_user, validate_jwt_secret_value, LocalAuthTokenType,
    MAX_LOCAL_AUTH_TOKEN_BYTES, TEST_JWT_SECRET,
};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine as _};
use hmac::Mac;
use serde_json::{json, Map, Value};

fn signed_token(header: Value, payload: Value) -> String {
    let header = URL_SAFE_NO_PAD.encode(serde_json::to_vec(&header).expect("header should encode"));
    let payload =
        URL_SAFE_NO_PAD.encode(serde_json::to_vec(&payload).expect("payload should encode"));
    let signing_input = format!("{header}.{payload}");
    let secret = local_auth_jwt_secret().expect("test JWT secret should resolve");
    let mut mac = hmac::Hmac::<sha2::Sha256>::new_from_slice(secret.as_bytes())
        .expect("test JWT secret should sign");
    mac.update(signing_input.as_bytes());
    format!(
        "{signing_input}.{}",
        URL_SAFE_NO_PAD.encode(mac.finalize().into_bytes())
    )
}

fn access_claims() -> Map<String, Value> {
    Map::from_iter([
        ("user_id".to_string(), json!("user-1")),
        ("session_id".to_string(), json!("session-1")),
        ("role".to_string(), json!("user")),
        (
            "created_at".to_string(),
            json!(chrono::Utc::now().to_rfc3339()),
        ),
    ])
}

#[test]
fn jwt_secret_validation_fails_closed() {
    assert!(validate_jwt_secret_value(None).is_err());
    assert!(validate_jwt_secret_value(Some("short-secret")).is_err());
    assert!(validate_jwt_secret_value(Some("change-this-to-a-secure-random-string")).is_err());
    assert!(validate_jwt_secret_value(Some("aether-rust-dev-jwt-secret")).is_err());
    assert!(validate_jwt_secret_value(Some(TEST_JWT_SECRET)).is_err());
    assert!(
        validate_jwt_secret_value(Some("a-valid-local-auth-secret-with-at-least-32-bytes")).is_ok()
    );
}

#[test]
fn access_and_refresh_tokens_cannot_be_interchanged() {
    let expires_at = chrono::Utc::now() + chrono::Duration::minutes(5);
    let access_claims = access_claims();
    let mut refresh_claims = access_claims.clone();
    refresh_claims.remove("role");
    refresh_claims.insert("jti".to_string(), json!("refresh-1"));
    let access = create_local_auth_token(LocalAuthTokenType::Access, access_claims, expires_at)
        .expect("access token should encode");
    let refresh = create_local_auth_token(LocalAuthTokenType::Refresh, refresh_claims, expires_at)
        .expect("refresh token should encode");

    assert!(decode_local_auth_token(&access, LocalAuthTokenType::Access).is_ok());
    assert!(decode_local_auth_token(&refresh, LocalAuthTokenType::Refresh).is_ok());
    assert!(decode_local_auth_token(&access, LocalAuthTokenType::Refresh).is_err());
    assert!(decode_local_auth_token(&refresh, LocalAuthTokenType::Access).is_err());
}

#[test]
fn decoder_rejects_expired_and_malformed_tokens() {
    let expired = create_local_auth_token(
        LocalAuthTokenType::Access,
        access_claims(),
        chrono::Utc::now() - chrono::Duration::seconds(1),
    )
    .expect("expired token should still encode");

    assert_eq!(
        decode_local_auth_token(&expired, LocalAuthTokenType::Access),
        Err("Token已过期".to_string())
    );
    for malformed in ["", "one", "one.two", "one.two.three.four", ".."] {
        assert!(decode_local_auth_token(malformed, LocalAuthTokenType::Access).is_err());
    }

    let oversized = "a".repeat(MAX_LOCAL_AUTH_TOKEN_BYTES + 1);
    assert!(decode_local_auth_token(&oversized, LocalAuthTokenType::Access).is_err());
}

#[test]
fn decoder_rejects_wrong_header_and_required_claim_shapes() {
    let exp = (chrono::Utc::now() + chrono::Duration::minutes(5)).timestamp();
    let valid_payload = json!({
        "user_id": "user-1",
        "session_id": "session-1",
        "role": "user",
        "created_at": chrono::Utc::now().to_rfc3339(),
        "type": "access",
        "exp": exp,
    });
    for header in [
        json!({"alg": "none", "typ": "JWT"}),
        json!({"alg": "HS256", "typ": "JWS"}),
    ] {
        let token = signed_token(header, valid_payload.clone());
        assert!(decode_local_auth_token(&token, LocalAuthTokenType::Access).is_err());
    }

    for payload in [
        json!({"session_id": "session-1", "role": "user", "created_at": null, "type": "access", "exp": exp}),
        json!({"user_id": "user-1", "session_id": "session-1", "created_at": null, "type": "access", "exp": exp}),
        json!({"user_id": "user-1", "session_id": "session-1", "role": "user", "type": "access", "exp": exp}),
        json!({"user_id": "user-1", "session_id": "session-1", "role": "user", "created_at": null, "type": "access", "exp": exp}),
        json!({"user_id": "user-1", "session_id": "session-1", "role": "user", "created_at": null, "type": "access", "exp": "later"}),
    ] {
        let token = signed_token(json!({"alg": "HS256", "typ": "JWT"}), payload);
        assert!(decode_local_auth_token(&token, LocalAuthTokenType::Access).is_err());
    }
}

#[test]
fn issuer_rejects_null_created_at_identity_binding() {
    let mut claims = access_claims();
    claims.insert("created_at".to_string(), Value::Null);

    assert!(create_local_auth_token(
        LocalAuthTokenType::Access,
        claims,
        chrono::Utc::now() + chrono::Duration::minutes(5),
    )
    .is_err());
}

#[test]
fn identity_binding_rejects_even_subsecond_user_replacement() {
    let created_at = chrono::Utc::now();
    let user = aether_data_runtime::repository::users::StoredUserAuthRecord::new(
        "user-1".to_string(),
        Some("user-1@example.com".to_string()),
        true,
        "user-1".to_string(),
        None,
        "user".to_string(),
        "local".to_string(),
        None,
        None,
        None,
        true,
        false,
        Some(created_at + chrono::Duration::milliseconds(1)),
        None,
    )
    .expect("test user should be valid");
    let claims = Map::from_iter([
        ("created_at".to_string(), json!(created_at.to_rfc3339())),
        ("user_id".to_string(), json!("user-1")),
    ]);

    assert!(!local_auth_token_identity_matches_user(&claims, &user));

    let mut replaced_id_claims = claims;
    replaced_id_claims.insert("created_at".to_string(), json!(user.created_at));
    replaced_id_claims.insert("user_id".to_string(), json!("user-2"));
    assert!(!local_auth_token_identity_matches_user(
        &replaced_id_claims,
        &user
    ));
}

#[test]
fn identity_binding_validates_present_role_claim() {
    let created_at = chrono::Utc::now();
    let user = aether_data_runtime::repository::users::StoredUserAuthRecord::new(
        "user-1".to_string(),
        Some("user-1@example.com".to_string()),
        true,
        "user-1".to_string(),
        None,
        "admin".to_string(),
        "local".to_string(),
        None,
        None,
        None,
        true,
        false,
        Some(created_at),
        None,
    )
    .expect("test user should be valid");
    let mut claims = Map::from_iter([
        ("created_at".to_string(), json!(created_at.to_rfc3339())),
        ("user_id".to_string(), json!("user-1")),
    ]);

    // Refresh tokens intentionally omit role, so this remains valid.
    assert!(local_auth_token_identity_matches_user(&claims, &user));

    claims.insert("role".to_string(), json!("admin"));
    assert!(local_auth_token_identity_matches_user(&claims, &user));

    claims.insert("role".to_string(), json!("user"));
    assert!(!local_auth_token_identity_matches_user(&claims, &user));

    claims.insert("role".to_string(), Value::Null);
    assert!(!local_auth_token_identity_matches_user(&claims, &user));
}
