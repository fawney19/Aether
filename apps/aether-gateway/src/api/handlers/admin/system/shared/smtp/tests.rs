use super::*;

#[test]
fn reports_missing_python_required_fields() {
    let config = ResolvedSmtpConfig {
        host: None,
        port: 587,
        user: None,
        password: None,
        use_tls: true,
        use_ssl: false,
        from_email: None,
        from_name: "Aether".to_string(),
    };
    assert_eq!(
        missing_smtp_fields(&config),
        vec!["smtp_host", "smtp_user", "smtp_password", "smtp_from_email"]
    );
}

#[test]
fn translates_common_smtp_errors() {
    assert_eq!(
        translate_smtp_error("connection refused"),
        "连接被拒绝，请检查服务器地址和端口"
    );
    assert_eq!(
        translate_smtp_error("535 authentication failed"),
        "认证失败，请检查用户名和密码"
    );
    assert_eq!(
        translate_smtp_error("nodename nor servname provided"),
        "无法解析服务器地址，请检查 SMTP 服务器地址"
    );
}
