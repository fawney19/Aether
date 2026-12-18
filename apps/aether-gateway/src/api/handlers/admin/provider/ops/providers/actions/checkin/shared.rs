use super::super::support::admin_provider_ops_checkin_data;
use aether_admin::provider::ops::admin_provider_ops_value_as_f64;

fn admin_provider_ops_message_contains_any(message: &str, indicators: &[&str]) -> bool {
    let normalized = message.trim().to_ascii_lowercase();
    indicators
        .iter()
        .any(|indicator| normalized.contains(&indicator.to_ascii_lowercase()))
}

pub(super) fn admin_provider_ops_checkin_already_done(message: &str) -> bool {
    admin_provider_ops_message_contains_any(
        message,
        &["already", "已签到", "已经签到", "今日已签", "重复签到"],
    )
}

pub(super) fn admin_provider_ops_checkin_auth_failure(message: &str) -> bool {
    admin_provider_ops_message_contains_any(
        message,
        &[
            "未登录",
            "请登录",
            "login",
            "unauthorized",
            "无权限",
            "权限不足",
            "turnstile",
            "captcha",
            "验证码",
        ],
    )
}

pub(super) fn admin_provider_ops_checkin_payload(
    response_json: &serde_json::Value,
    message: Option<String>,
) -> serde_json::Value {
    let details = response_json
        .get("data")
        .and_then(serde_json::Value::as_object)
        .or_else(|| response_json.as_object());
    let reward = details.and_then(|value| {
        admin_provider_ops_value_as_f64(
            value
                .get("reward")
                .or_else(|| value.get("quota"))
                .or_else(|| value.get("amount")),
        )
    });
    let streak_days = details
        .and_then(|value| value.get("streak_days").or_else(|| value.get("streak")))
        .and_then(serde_json::Value::as_i64);
    let next_reward = details.and_then(|value| {
        admin_provider_ops_value_as_f64(value.get("next_reward").or_else(|| value.get("next")))
    });
    admin_provider_ops_checkin_data(
        reward,
        streak_days,
        next_reward,
        message,
        serde_json::Map::new(),
    )
}

#[cfg(test)]
mod tests;
