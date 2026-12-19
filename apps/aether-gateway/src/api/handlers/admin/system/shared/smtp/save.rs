use super::saved_password_binding;
use crate::api::handlers::admin::request::AdminAppState;
use crate::api::handlers::shared::{
    encrypt_smtp_password, smtp_password_binding, system_config_string,
};
use crate::infrastructure::notifications::email::{
    validate_smtp_config, SmtpDeliveryConfig, SMTP_KEYS,
};
use crate::GatewayError;
use axum::{body::Bytes, http::StatusCode};
use serde::Deserialize;
use serde_json::{json, Value};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SmtpSettings {
    smtp_host: String,
    smtp_port: u16,
    smtp_user: Option<String>,
    smtp_password: Option<String>,
    #[serde(default)]
    clear_password: bool,
    smtp_use_tls: bool,
    smtp_use_ssl: bool,
    smtp_from_email: String,
    smtp_from_name: String,
}

fn bad_request(detail: &str) -> (StatusCode, Value) {
    (StatusCode::BAD_REQUEST, json!({"detail": detail}))
}

pub(crate) async fn apply_smtp_settings(
    state: &AdminAppState<'_>,
    body: Option<&Bytes>,
) -> Result<Result<Value, (StatusCode, Value)>, GatewayError> {
    let Some(input) = body.and_then(|v| serde_json::from_slice::<SmtpSettings>(v).ok()) else {
        return Ok(Err(bad_request("SMTP 配置格式不正确")));
    };
    let config = SmtpDeliveryConfig {
        host: input.smtp_host,
        port: input.smtp_port,
        user: input.smtp_user.filter(|s| !s.is_empty()),
        password: input.smtp_password.filter(|s| !s.is_empty()),
        use_tls: input.smtp_use_tls,
        use_ssl: input.smtp_use_ssl,
        from_email: input.smtp_from_email,
        from_name: input.smtp_from_name,
    };
    if input.clear_password && (config.user.is_some() || config.password.is_some()) {
        return Ok(Err(bad_request("清除 SMTP 密码时请同时清空用户名和密码")));
    }
    if config
        .password
        .as_deref()
        .is_some_and(|s| s == "********" || s.trim().is_empty())
        || config.user.as_deref().is_some_and(|s| s.trim() != s)
    {
        return Ok(Err(bad_request("请检查 SMTP 用户名和密码")));
    }

    let saved = state.app().system_config_snapshot(SMTP_KEYS).await?;
    let keep = !input.clear_password
        && config.password.is_none()
        && system_config_string(saved.get("smtp_password")).is_some();
    let binding = smtp_password_binding(
        &config.host,
        config.port,
        config.user.as_deref(),
        config.use_tls,
        config.use_ssl,
    );
    if keep && (binding.is_none() || binding != saved_password_binding(&saved)) {
        return Ok(Err(bad_request(
            "SMTP 地址、端口、账号或加密方式发生变化，请重新填写密码",
        )));
    }
    if validate_smtp_config(&config, keep).is_err() {
        return Ok(Err(bad_request(
            "请检查 SMTP 地址、端口和发件人。使用账号认证时需同时配置用户名、密码和 TLS 或 SSL",
        )));
    }

    let password = if let Some(plaintext) = config.password.as_deref() {
        let Some(binding) = binding.as_ref() else {
            return Ok(Err(bad_request("请检查 SMTP 地址和用户名")));
        };
        let Some(sealed) = encrypt_smtp_password(state.app(), binding, plaintext) else {
            return Ok(Err((
                StatusCode::SERVICE_UNAVAILABLE,
                json!({"detail": "系统配置写入需要可用的加密密钥"}),
            )));
        };
        Value::String(sealed)
    } else if keep {
        saved["smtp_password"].clone()
    } else {
        Value::Null
    };

    let has_password = !password.is_null();
    let settings = [
        ("smtp_host", json!(config.host), "SMTP 服务器地址"),
        ("smtp_port", json!(config.port), "SMTP 端口"),
        ("smtp_user", json!(config.user), "SMTP 用户名"),
        ("smtp_password", password, "SMTP 密码"),
        ("smtp_use_tls", json!(config.use_tls), "是否使用 TLS 加密"),
        ("smtp_use_ssl", json!(config.use_ssl), "是否使用 SSL 加密"),
        ("smtp_from_email", json!(config.from_email), "发件人邮箱"),
        ("smtp_from_name", json!(config.from_name), "发件人名称"),
    ];
    if !state.app().save_smtp_config(&saved, &settings).await? {
        return Ok(Err((
            StatusCode::CONFLICT,
            json!({"detail": "SMTP 配置已变更，请刷新后重试"}),
        )));
    }
    Ok(Ok(
        json!({"email_configured": true, "password_is_set": has_password}),
    ))
}
