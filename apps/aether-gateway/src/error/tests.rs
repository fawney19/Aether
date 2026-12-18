use std::sync::{Arc, Mutex};

use axum::body::to_bytes;
use axum::http::{header::RETRY_AFTER, StatusCode};
use axum::response::IntoResponse;

use crate::api::constants::TRACE_ID_HEADER;

use super::{
    gateway_error_fingerprint, log_gateway_internal_error, parse_gateway_error_detail_logging,
    redact_error_debug, redact_error_detail, redact_error_str, GatewayError,
};

#[test]
fn detail_logging_only_accepts_lowercase_true_and_false() {
    assert!(parse_gateway_error_detail_logging(Some("true")));
    assert!(!parse_gateway_error_detail_logging(Some("false")));
    assert!(!parse_gateway_error_detail_logging(None));
    for value in [
        "1", "0", "yes", "no", "on", "off", "TRUE", "FALSE", "True", " true ", "true\n", "",
        "invalid",
    ] {
        assert!(
            !parse_gateway_error_detail_logging(Some(value)),
            "value: {value:?}"
        );
    }
}

#[derive(Clone, Default)]
struct LogBuffer(Arc<Mutex<Vec<u8>>>);

impl std::io::Write for LogBuffer {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0
            .lock()
            .expect("log buffer should lock")
            .extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

fn internal_error_log(message: &str, detail_logging: bool) -> serde_json::Value {
    let buffer = LogBuffer::default();
    let writer = buffer.clone();
    let subscriber = tracing_subscriber::fmt()
        .json()
        .without_time()
        .with_max_level(tracing::Level::ERROR)
        .with_writer(move || writer.clone())
        .finish();
    // 使用线程局部日志捕获和显式开关，不修改进程环境以免干扰并发测试。
    tracing::subscriber::with_default(subscriber, || {
        log_gateway_internal_error(message, detail_logging);
    });
    let bytes = buffer.0.lock().expect("log buffer should lock");
    serde_json::from_slice(&bytes).expect("internal error log should be JSON")
}

#[tokio::test]
async fn internal_errors_do_not_expose_internal_details() {
    let response =
        GatewayError::Internal("database connection failed: password=internal-secret".to_string())
            .into_response();

    assert_eq!(response.status(), StatusCode::INTERNAL_SERVER_ERROR);
    let body = to_bytes(response.into_body(), usize::MAX)
        .await
        .expect("internal error response body should read");
    let payload: serde_json::Value =
        serde_json::from_slice(&body).expect("internal error response should be JSON");
    assert_eq!(payload["error"]["message"], "internal server error");
    assert!(!String::from_utf8_lossy(&body).contains("internal-secret"));
}

#[test]
fn error_fingerprints_are_stable_without_containing_source_text() {
    let secret_error = "postgresql://admin:database-secret@db.internal/aether";
    let fingerprint = gateway_error_fingerprint(secret_error);

    assert_eq!(fingerprint, gateway_error_fingerprint(secret_error));
    assert_eq!(fingerprint.len(), 16);
    assert!(fingerprint.bytes().all(|byte| byte.is_ascii_hexdigit()));
    assert!(!fingerprint.contains("database-secret"));
}

#[test]
fn admission_timeout_returns_429_with_retry_after_without_panicking() {
    let trace_id = "trace-admission-timeout".to_string();

    let response = GatewayError::AdmissionTimeout {
        trace_id: trace_id.clone(),
        gate: "gateway_upstream_execution",
        queue_budget_ms: 250,
    }
    .into_response();

    assert_eq!(response.status(), StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(
        response
            .headers()
            .get(RETRY_AFTER)
            .and_then(|v| v.to_str().ok()),
        Some("1")
    );
    assert_eq!(
        response
            .headers()
            .get(TRACE_ID_HEADER)
            .and_then(|v| v.to_str().ok()),
        Some(trace_id.as_str())
    );
}

#[test]
fn redact_error_str_strips_url_credentials() {
    let input = "connect failed: postgresql://admin:s3cret@db.internal:5432/aether";
    let redacted = redact_error_str(input);
    assert!(!redacted.contains("s3cret"));
    assert!(redacted.contains("postgresql://"));
    assert!(redacted.contains("db.internal"));
}

#[test]
fn redact_error_str_truncates_long_messages() {
    let long = "x".repeat(500);
    let redacted = redact_error_str(&long);
    assert_eq!(redacted, format!("{}...", "x".repeat(256)));
}

#[test]
fn redact_error_str_preserves_short_messages() {
    let input = "connection refused";
    assert_eq!(redact_error_str(input), input);
}

#[test]
fn redact_error_str_handles_multiple_urls() {
    for (input, expected) in [
        (
            "https://u:first@a/p,https://v:second@b/q",
            "https://a/p,https://b/q",
        ),
        (
            "https://u:first@a,https://v:second@b",
            "https://a,https://b",
        ),
        (
            "failed: https://user:token123@api.example.com/v1 and http://admin:pass@internal.io",
            "failed: https://api.example.com/v1 and http://internal.io",
        ),
    ] {
        assert_eq!(redact_error_str(input), expected);
    }
}

#[test]
fn redact_error_str_handles_url_authority_boundaries_and_punctuation() {
    for (input, expected) in [
        (
            r#"url="postgres://u:p@h", retry=2"#,
            r#"url="postgres://h", retry=2"#,
        ),
        (
            "(https://u:p@h?mode=test#detail)",
            "(https://h?mode=test#detail)",
        ),
        (
            "postgres://u:p@ss@[::1]:5432/db",
            "postgres://[::1]:5432/db",
        ),
        ("https://u:p,a;s's@h/p", "https://h/p"),
        (
            "https://h/path@name?email=a@b#ref@c",
            "https://h/path@name?email=a@b#ref@c",
        ),
    ] {
        assert_eq!(redact_error_str(input), expected);
    }
}

#[test]
fn redact_error_str_redacts_before_truncation() {
    let prefix = format!("{} ", "x".repeat(239));
    let input = format!("{prefix}postgres://u:supersecret@db/app");
    assert_eq!(
        redact_error_str(&input),
        format!("{prefix}postgres://db/ap...")
    );

    let input = format!("password={} host=db", "secret".repeat(100));
    assert_eq!(redact_error_str(&input), "password=[REDACTED] host=db");
}

#[test]
fn redact_error_str_preserves_utf8_and_whitespace() {
    let input = " first  \n\tsecond \r\n";
    assert_eq!(redact_error_str(input), input);
    assert_eq!(
        redact_error_str("  failed:\n\tpostgres://u:p@h\r\n  retry"),
        "  failed:\n\tpostgres://h\r\n  retry"
    );
    for length in [254, 255, 256] {
        let prefix = "x".repeat(length);
        assert_eq!(
            redact_error_str(&format!("{prefix}错误")),
            format!("{prefix}...")
        );
    }
    assert_eq!(redact_error_str(&"x".repeat(256)), "x".repeat(256));
}

#[test]
fn redact_error_str_masks_common_credentials() {
    for key in [
        "password",
        "PASSWORD",
        "passwd",
        "pwd",
        "token",
        "access_token",
        "refresh-token",
        "idToken",
        "session_token",
        "auth-token",
        "secret",
        "client_secret",
        "clientSecret",
        "api_key",
        "api-key",
        "apiKey",
        "access_key",
        "secret_key",
        "private_key",
        "x-api-key",
    ] {
        for separator in ["=", ":", " = ", "\t:\t"] {
            let input = format!("{key}{separator}test-credential retry=2");
            assert_eq!(
                redact_error_str(&input),
                format!("{key}{separator}[REDACTED] retry=2")
            );
        }
    }
    assert_eq!(
        redact_error_str("password=one;token=two,secret=three&retry=2"),
        "password=[REDACTED];token=[REDACTED],secret=[REDACTED]"
    );
    assert_eq!(
        redact_error_str("https://u:p@host/path?token=abc&api_key=xyz#details"),
        "https://host/path?token=[REDACTED]&api_key=[REDACTED]"
    );
}

#[test]
fn redact_error_str_does_not_expose_punctuation_in_unquoted_passwords() {
    for secret in [
        "one#two", "one?two", "one&two", "one,two", "one;two", "one)two", "one\"two",
    ] {
        assert_eq!(
            redact_error_str(&format!("password={secret} host=db")),
            "password=[REDACTED] host=db"
        );
    }
    assert_eq!(
        redact_error_str("https://host/db?password=one?two&mode=test"),
        "https://host/db?password=[REDACTED]"
    );
    assert_eq!(
        redact_error_str(r#"password=one,token="two words" retry=2"#),
        "password=[REDACTED],token=[REDACTED] retry=2"
    );
}

#[test]
fn redact_error_str_masks_authorization_and_bearer_values() {
    for (input, expected) in [
        (
            "Authorization: Bearer short",
            "Authorization: Bearer [REDACTED]",
        ),
        (
            "authorization=bEaReR\tabc.def",
            "authorization=bEaReR\t[REDACTED]",
        ),
        (
            "Proxy-Authorization: Basic abc==",
            "Proxy-Authorization: Basic [REDACTED]",
        ),
        (
            r#"{"Authorization": "Bearer secret value"}"#,
            r#"{"Authorization": [REDACTED]}"#,
        ),
        (
            "error: BEARER a+/b==, retry=2",
            "error: BEARER [REDACTED] retry=2",
        ),
    ] {
        assert_eq!(redact_error_str(input), expected);
    }
}

#[test]
fn redact_error_str_masks_quoted_and_escaped_values() {
    for (input, expected) in [
        (
            "password='space secret' host=db",
            "password=[REDACTED] host=db",
        ),
        (
            r#"password="space \"secret" host=db"#,
            "password=[REDACTED] host=db",
        ),
        (
            r"password=space\ secret host=db",
            "password=[REDACTED] host=db",
        ),
        (
            r#"Error { password: "space secret", token: Some("option-secret") }"#,
            "Error { password: [REDACTED], token: Some([REDACTED]) }",
        ),
        ("password='unterminated secret", "password=[REDACTED]"),
        (
            r#"password="another unterminated secret"#,
            "password=[REDACTED]",
        ),
        (
            r#"password="token=inner-secret" retry=2"#,
            "password=[REDACTED] retry=2",
        ),
    ] {
        assert_eq!(redact_error_str(input), expected);
    }
}

#[test]
fn display_and_debug_error_helpers_redact_real_formatted_values() {
    let input = r#"{"password": "space \"escaped-secret", "token": "token-secret", "retry": 2}"#;
    for redacted in [redact_error_detail(&input), redact_error_debug(&input)] {
        assert!(!redacted.contains("escaped-secret"));
        assert!(!redacted.contains("token-secret"));
        assert!(redacted.contains("retry"));
        assert_eq!(redacted.matches("[REDACTED]").count(), 2);
    }
}

#[test]
fn debug_error_redaction_handles_escaped_whitespace_and_single_quotes() {
    for input in [
        "Authorization:\nBearer test-secret",
        "Authorization:\tBearer test-secret",
        "\nBearer test-secret",
        "Bearer\ntest-secret",
        r"password=space\ test-secret host=db",
        r"password='space \'test-secret' host=db",
    ] {
        let redacted = redact_error_debug(&input);
        assert!(!redacted.contains("test-secret"), "redacted: {redacted}");
        assert!(redacted.contains("[REDACTED]"));
    }
}

#[test]
fn internal_error_detail_logging_redacts_without_truncating() {
    let padding = "x".repeat(300);
    let message = format!("password=first-secret {padding}\nhttps://u:second-secret@db/path token=third-secret\nretry exhausted");
    let log = internal_error_log(&message, true);
    let fields = &log["fields"];
    assert_eq!(log["level"], "ERROR");
    assert_eq!(fields["event_name"], "gateway_internal_error");
    assert_eq!(fields["error_length"], message.len());
    assert_eq!(
        fields["error_fingerprint"],
        gateway_error_fingerprint(&message)
    );
    assert_eq!(
        fields["error_detail"],
        format!("password=[REDACTED] {padding}\nhttps://db/path token=[REDACTED]\nretry exhausted")
    );
    for secret in ["first-secret", "second-secret", "third-secret"] {
        assert!(!log.to_string().contains(secret));
    }
}

#[test]
fn internal_error_logging_omits_details_when_disabled() {
    let message = "password=internal-secret";
    let log = internal_error_log(message, false);
    let fields = &log["fields"];
    assert_eq!(fields["event_name"], "gateway_internal_error");
    assert_eq!(
        fields["error_fingerprint"],
        gateway_error_fingerprint(message)
    );
    assert_eq!(fields["error_length"], message.len());
    assert!(fields.get("error_detail").is_none());
    assert!(!log.to_string().contains("internal-secret"));
}
