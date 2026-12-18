use super::*;

fn config() -> SmtpDeliveryConfig {
    SmtpDeliveryConfig {
        host: "smtp.example.com".to_string(),
        port: 587,
        user: Some("user@example.com".to_string()),
        password: Some("password".to_string()),
        use_tls: true,
        use_ssl: false,
        from_email: "sender@example.com".to_string(),
        from_name: "Aether".to_string(),
    }
}

fn email() -> ComposedEmail {
    ComposedEmail {
        to_email: "recipient@example.com".to_string(),
        subject: "Subject".to_string(),
        html_body: "<p>hello</p>".to_string(),
        text_body: "hello".to_string(),
    }
}

#[test]
fn rejects_crlf_in_smtp_envelope_and_header_fields() {
    let mut malicious_config = config();
    malicious_config.from_email =
        "sender@example.com\r\nRCPT TO:<attacker@example.com>".to_string();
    let error = validate_smtp_delivery_inputs(&malicious_config, &email())
        .expect_err("CRLF in an envelope address must be rejected");
    assert!(format!("{error:?}").contains("from_email"));

    let mut malicious_email = email();
    malicious_email.subject = "Subject\nX-Injected: yes".to_string();
    let error = validate_smtp_delivery_inputs(&config(), &malicious_email)
        .expect_err("CRLF in a header value must be rejected");
    assert!(format!("{error:?}").contains("subject"));
}

#[test]
fn allows_normal_smtp_values() {
    assert!(validate_smtp_delivery_inputs(&config(), &email()).is_ok());
}

#[tokio::test]
async fn smtp_connection_deadline_includes_a_stalled_dns_lookup() {
    let error =
        connect_tcp_stream_with_dns(std::future::pending(), std::time::Duration::from_millis(5))
            .await
            .expect_err("DNS must not outlive the connection deadline");
    assert!(format!("{error:?}").contains("smtp DNS or TCP connection timed out"));
}

#[tokio::test]
async fn smtp_dns_errors_and_empty_answers_fail_without_connecting() {
    for (addresses, expected) in [
        (Ok(Vec::new()), "smtp host did not resolve to an address"),
        (
            Err(std::io::Error::other("sensitive-dns-detail")),
            "smtp DNS resolution failed",
        ),
        (
            Err(std::io::Error::from(std::io::ErrorKind::InvalidData)),
            "smtp DNS resolution returned too many addresses",
        ),
        (
            Err(std::io::Error::from(std::io::ErrorKind::TimedOut)),
            "smtp DNS resolution timed out",
        ),
    ] {
        let error = connect_tcp_stream_with_dns(
            std::future::ready(addresses),
            std::time::Duration::from_secs(1),
        )
        .await
        .expect_err("invalid DNS answers must fail before TCP connect");
        assert!(format!("{error:?}").contains(expected));
        assert!(!format!("{error:?}").contains("sensitive-dns-detail"));
    }
}

#[tokio::test]
async fn smtp_connection_tries_answers_beyond_the_old_sixteen_address_limit() {
    let unavailable = tokio::net::TcpSocket::new_v4().unwrap();
    unavailable.bind("127.0.0.1:0".parse().unwrap()).unwrap();
    let listener = crate::tests::support::bind_loopback_listener()
        .await
        .unwrap();
    let available = listener.local_addr().unwrap();
    let mut addresses = vec![unavailable.local_addr().unwrap(); 16];
    addresses.push(available);
    let stream = connect_tcp_stream_with_dns(
        std::future::ready(Ok(addresses)),
        std::time::Duration::from_secs(5),
    )
    .await
    .expect("later DNS answers should remain available for fallback");
    assert_eq!(stream.peer_addr().unwrap(), available);
    assert_eq!(
        stream.read_timeout().unwrap(),
        Some(std::time::Duration::from_secs(SMTP_TIMEOUT_SECS))
    );
}

#[tokio::test]
async fn smtp_probe_and_delivery_use_the_preconnected_stream() {
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt};

    for deliver in [false, true] {
        let listener = crate::tests::support::bind_loopback_listener()
            .await
            .unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = tokio::spawn(async move {
            let (stream, _) = listener.accept().await.unwrap();
            let mut reader = tokio::io::BufReader::new(stream);
            reader
                .get_mut()
                .write_all(b"220 mock SMTP ready\r\n")
                .await
                .unwrap();
            let mut delivered = false;
            loop {
                let mut line = String::new();
                assert!(reader.read_line(&mut line).await.unwrap() > 0);
                let response = if line.starts_with("EHLO ")
                    || line.starts_with("MAIL FROM:")
                    || line.starts_with("RCPT TO:")
                {
                    &b"250 OK\r\n"[..]
                } else if line == "DATA\r\n" {
                    reader
                        .get_mut()
                        .write_all(b"354 End with dot\r\n")
                        .await
                        .unwrap();
                    loop {
                        line.clear();
                        assert!(reader.read_line(&mut line).await.unwrap() > 0);
                        if line == ".\r\n" {
                            break;
                        }
                    }
                    delivered = true;
                    &b"250 Accepted\r\n"[..]
                } else {
                    assert_eq!(line, "QUIT\r\n");
                    reader
                        .get_mut()
                        .write_all(b"221 Goodbye\r\n")
                        .await
                        .unwrap();
                    break;
                };
                reader.get_mut().write_all(response).await.unwrap();
            }
            assert_eq!(delivered, deliver);
        });
        let config = SmtpDeliveryConfig {
            host: "127.0.0.1".to_string(),
            port,
            user: None,
            password: None,
            use_tls: false,
            use_ssl: false,
            ..config()
        };
        tokio::time::timeout(std::time::Duration::from_secs(5), async {
            if deliver {
                send_smtp_email(config, email()).await.unwrap();
            } else {
                probe_smtp_connection(config).await.unwrap();
            }
            server.await.unwrap();
        })
        .await
        .expect("local SMTP probe and delivery should complete");
    }
}

#[test]
fn rejects_authentication_over_plaintext_smtp() {
    let mut insecure = config();
    insecure.use_tls = false;
    insecure.use_ssl = false;
    let error = validate_smtp_delivery_inputs(&insecure, &email())
        .expect_err("SMTP credentials must never be sent over plaintext");
    assert!(format!("{error:?}").contains("requires TLS or SSL"));
}

#[test]
fn rejects_malformed_mailboxes_and_non_protocol_delimiters() {
    let mut malicious = email();
    malicious.to_email = "recipient@example.com>\x01RCPT TO:<attacker@example.com>".to_string();
    let error = validate_smtp_delivery_inputs(&config(), &malicious)
        .expect_err("control characters and envelope delimiters must be rejected");
    assert!(format!("{error:?}").contains("to_email"));

    let mut malformed = email();
    malformed.to_email = "not-an-email".to_string();
    assert!(validate_smtp_delivery_inputs(&config(), &malformed).is_err());
}

#[test]
fn bounds_message_bodies_before_smtp_submission() {
    let mut oversized = email();
    oversized.html_body = "x".repeat(SMTP_MAX_BODY_BYTES + 1);
    let error = validate_smtp_delivery_inputs(&config(), &oversized)
        .expect_err("oversized message bodies must be rejected");
    assert!(format!("{error:?}").contains("html_body"));

    let mut textual = email();
    textual.text_body = "line one\nline two\t✓".to_string();
    assert!(validate_smtp_delivery_inputs(&config(), &textual).is_ok());

    textual.text_body.push('\0');
    assert!(validate_smtp_delivery_inputs(&config(), &textual).is_err());
}

#[test]
fn sanitizes_remote_response_diagnostics() {
    let mut reader = std::io::BufReader::new("550 bad\u{1b}[31m\r\n".as_bytes());
    let error = smtp_expect(&mut reader, &[250]).expect_err("unexpected response must fail");
    let GatewayError::Internal(message) = error else {
        panic!("expected internal SMTP error");
    };
    assert!(!message.contains('\u{1b}'));
    assert!(!message.contains('\n'));
    assert!(message.len() < SMTP_MAX_DIAGNOSTIC_BYTES);
}

#[test]
fn smtp_response_rejects_non_ascii_status_prefix_without_panicking() {
    let mut reader = std::io::BufReader::new("é00 greeting\r\n".as_bytes());
    let error =
        smtp_read_response(&mut reader).expect_err("a non-ASCII status prefix must be rejected");
    assert!(format!("{error:?}").contains("invalid smtp response"));
}

#[test]
fn smtp_response_rejects_oversized_lines_before_allocating_unbounded_memory() {
    let mut input = vec![b'2'; SMTP_MAX_RESPONSE_LINE_BYTES + 1];
    input.push(b'\n');
    let mut reader = std::io::BufReader::new(input.as_slice());
    let error = smtp_read_response(&mut reader).expect_err("oversized line must be rejected");
    assert!(format!("{error:?}").contains("response line exceeds"));
}

#[test]
fn smtp_response_bounds_continuation_lines_and_code_changes() {
    let repeated = (0..=SMTP_MAX_RESPONSE_LINES)
        .map(|_| "250-more\r\n")
        .collect::<String>();
    let mut reader = std::io::BufReader::new(repeated.as_bytes());
    let error =
        smtp_read_response(&mut reader).expect_err("too many continuation lines must be rejected");
    assert!(format!("{error:?}").contains("too many continuation lines"));

    let mut reader = std::io::BufReader::new("250-more\r\n550 done\r\n".as_bytes());
    let error = smtp_read_response(&mut reader)
        .expect_err("continuation response code changes must be rejected");
    assert!(format!("{error:?}").contains("continuation code changed"));
}
