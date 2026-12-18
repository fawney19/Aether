use super::keys::{
    pool_cooldown_index_key, pool_cooldown_key, pool_cost_key, pool_latency_key, pool_lru_key,
    pool_sticky_key, pool_stream_timeout_key,
};
use crate::provider_pool_cache_affinity_enabled;
use crate::{
    provider_pool_quota_probe_active_members_key, ProviderPoolConfig, ProviderPoolUnschedulableRule,
};
use aether_runtime_state::RuntimeState;
use regex::Regex;
use std::collections::BTreeMap;
use std::time::{SystemTime, UNIX_EPOCH};
use tracing::warn;
use uuid::Uuid;

const MAX_POOL_COOLDOWN_SECONDS: u64 = 32 * 60;

const ACCOUNT_DISABLE_PATTERNS: &[&str] = &[
    "organization has been disabled",
    "organization disabled",
    "organization_disabled",
    "account has been disabled",
    "account disabled",
    "account_disabled",
    "account has been deactivated",
    "account_deactivated",
    "account deactivated",
];

const WORKSPACE_DISABLE_PATTERNS: &[&str] = &[
    "deactivated_workspace",
    "workspace has been disabled",
    "workspace disabled",
    "workspace has been deactivated",
    "workspace deactivated",
    "workspace is disabled",
    "workspace is deactivated",
];

const FORBIDDEN_ACCOUNT_PATTERNS: &[&str] = &[
    "account suspended",
    "account suspend",
    "account banned",
    "account blocked",
    "account forbidden",
    "account deactivated",
    "account access denied",
    "subscription inactive",
    "suspended",
    "banned",
    "blocked",
    "deactivated",
    "access denied",
];

fn current_unix_secs_f64() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs_f64()
}

fn enabled_pool_presets(pool_config: &ProviderPoolConfig) -> impl Iterator<Item = &str> {
    pool_config
        .scheduling_presets
        .iter()
        .filter(|item| item.enabled)
        .map(|item| item.preset.as_str())
}

fn should_touch_lru(pool_config: &ProviderPoolConfig) -> bool {
    pool_config.lru_enabled || enabled_pool_presets(pool_config).next().is_some()
}

fn should_record_latency(pool_config: &ProviderPoolConfig) -> bool {
    enabled_pool_presets(pool_config).any(|preset| !preset.eq_ignore_ascii_case("lru"))
}

fn oauth_cache_key(key_id: &str) -> String {
    format!("provider_oauth_token_cache:{key_id}")
}

fn parse_retry_after_seconds(headers: Option<&BTreeMap<String, String>>) -> Option<u64> {
    let raw = headers.and_then(|headers| {
        headers
            .iter()
            .find(|(key, _)| key.eq_ignore_ascii_case("retry-after"))
            .map(|(_, value)| value.trim())
            .filter(|value| !value.is_empty())
    })?;
    let seconds = raw.parse::<u64>().ok()?;
    Some(seconds.clamp(1, MAX_POOL_COOLDOWN_SECONDS))
}

fn parse_google_quota_duration_seconds(raw: &serde_json::Value) -> Option<u64> {
    match raw {
        serde_json::Value::Number(number) => {
            let seconds = number.as_f64()?;
            Some((seconds.max(1.0).floor() as u64).max(1))
        }
        serde_json::Value::String(text) => {
            let trimmed = text.trim().to_ascii_lowercase();
            if trimmed.is_empty() {
                return None;
            }
            let regex = Regex::new(r"(\d+(?:\.\d+)?)([dhms])").ok()?;
            let mut total_seconds = 0.0;
            let mut matched = false;
            for capture in regex.captures_iter(&trimmed) {
                let amount = capture.get(1)?.as_str().parse::<f64>().ok()?;
                let unit = capture.get(2)?.as_str();
                matched = true;
                total_seconds += match unit {
                    "d" => amount * 86_400.0,
                    "h" => amount * 3_600.0,
                    "m" => amount * 60.0,
                    "s" => amount,
                    _ => 0.0,
                };
            }
            matched.then(|| (total_seconds.max(1.0).floor() as u64).max(1))
        }
        _ => None,
    }
}

fn parse_google_quota_cooldown_seconds_at(
    error_body: Option<&str>,
    now_unix_secs: u64,
) -> Option<u64> {
    let error_body = error_body
        .map(str::trim)
        .filter(|value| !value.is_empty())?;
    let payload = serde_json::from_str::<serde_json::Value>(error_body).ok()?;
    let error = payload.get("error")?.as_object()?;

    if let Some(details) = error.get("details").and_then(serde_json::Value::as_array) {
        for detail in details {
            let Some(metadata) = detail
                .get("metadata")
                .and_then(serde_json::Value::as_object)
            else {
                continue;
            };

            if let Some(reset_at_text) = metadata
                .get("quotaResetTimeStamp")
                .or_else(|| metadata.get("quotaResetTimestamp"))
                .and_then(serde_json::Value::as_str)
                .map(str::trim)
                .filter(|value| !value.is_empty())
            {
                if let Ok(parsed) = chrono::DateTime::parse_from_rfc3339(reset_at_text) {
                    let reset_at = parsed.timestamp().max(0) as u64;
                    return Some(reset_at.saturating_sub(now_unix_secs).max(1));
                }
            }

            if let Some(delay) = metadata
                .get("quotaResetDelay")
                .and_then(parse_google_quota_duration_seconds)
            {
                return Some(delay.max(1));
            }
        }
    }

    let message = error
        .get("message")
        .and_then(serde_json::Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())?;
    let regex = Regex::new(r"(?i)reset after\s+([^.,;]+)").ok()?;
    let capture = regex.captures(message)?;
    parse_google_quota_duration_seconds(&serde_json::Value::String(
        capture.get(1)?.as_str().to_string(),
    ))
}

fn parse_google_quota_cooldown_seconds(error_body: Option<&str>) -> Option<u64> {
    let now_unix_secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    parse_google_quota_cooldown_seconds_at(error_body, now_unix_secs)
}

fn extract_error_message(error_body: Option<&str>) -> String {
    let Some(error_body) = error_body.map(str::trim).filter(|value| !value.is_empty()) else {
        return String::new();
    };

    serde_json::from_str::<serde_json::Value>(error_body)
        .ok()
        .and_then(|value| {
            value
                .as_object()
                .and_then(|object| object.get("error").or_else(|| object.get("message")))
                .and_then(|error| match error {
                    serde_json::Value::Object(object) => {
                        first_error_text(object, &["message", "detail", "reason", "code", "status"])
                    }
                    serde_json::Value::String(text) => Some(text.clone()),
                    _ => None,
                })
        })
        .unwrap_or_else(|| error_body.chars().take(500).collect())
}

fn first_error_text(
    object: &serde_json::Map<String, serde_json::Value>,
    keys: &[&str],
) -> Option<String> {
    keys.iter().find_map(|key| {
        let text = object.get(*key).and_then(|value| match value {
            serde_json::Value::String(text) => Some(text.trim().to_string()),
            serde_json::Value::Number(number) => Some(number.to_string()),
            _ => None,
        })?;
        (!text.is_empty()).then_some(text)
    })
}

pub fn provider_pool_key_terminal_error_reason(
    status_code: u16,
    error_body: Option<&str>,
) -> Option<String> {
    let error_message = extract_error_message(error_body).to_ascii_lowercase();
    if let Some(pattern) = WORKSPACE_DISABLE_PATTERNS
        .iter()
        .find(|pattern| error_message.contains(**pattern))
    {
        return Some(format!("workspace_deactivated_{status_code}:{pattern}"));
    }

    match status_code {
        401 if ACCOUNT_DISABLE_PATTERNS
            .iter()
            .any(|pattern| error_message.contains(pattern)) =>
        {
            Some("account_deactivated_401".to_string())
        }
        402 => Some("payment_required_402".to_string()),
        403 if FORBIDDEN_ACCOUNT_PATTERNS
            .iter()
            .any(|pattern| error_message.contains(pattern)) =>
        {
            Some("forbidden_403".to_string())
        }
        400 => ACCOUNT_DISABLE_PATTERNS
            .iter()
            .find(|pattern| error_message.contains(**pattern))
            .map(|pattern| format!("account_disabled_400:{pattern}")),
        423 if FORBIDDEN_ACCOUNT_PATTERNS
            .iter()
            .any(|pattern| error_message.contains(pattern)) =>
        {
            Some("account_locked_423".to_string())
        }
        _ => None,
    }
}

fn resolve_transient_cooldown_ttl(
    status_code: u16,
    retry_after_seconds: Option<u64>,
    pool_config: &ProviderPoolConfig,
) -> u64 {
    let configured_cooldown_seconds = if status_code == 429 {
        pool_config.rate_limit_cooldown_seconds
    } else {
        pool_config.overload_cooldown_seconds
    };
    if configured_cooldown_seconds == 0 {
        return 0;
    }
    if matches!(status_code, 429 | 503) {
        if let Some(retry_after_seconds) = retry_after_seconds {
            return retry_after_seconds;
        }
    }
    configured_cooldown_seconds
}

async fn set_pool_cooldown(
    runtime: &RuntimeState,
    provider_id: &str,
    key_id: &str,
    reason: &str,
    ttl_seconds: u64,
) {
    if ttl_seconds == 0 {
        return;
    }
    let ttl_seconds = ttl_seconds.min(MAX_POOL_COOLDOWN_SECONDS);

    if let Err(err) = runtime
        .kv_set(
            &pool_cooldown_key(provider_id, key_id),
            reason.to_string(),
            Some(std::time::Duration::from_secs(ttl_seconds)),
        )
        .await
    {
        warn!(
            "gateway admin provider pool: failed to set cooldown for provider {provider_id} key {key_id}: {:?}",
            err
        );
    }
    let _ = runtime
        .set_add(&pool_cooldown_index_key(provider_id), key_id)
        .await;
    let _ = runtime
        .key_expire(
            &pool_cooldown_index_key(provider_id),
            std::time::Duration::from_secs(ttl_seconds.saturating_add(60)),
        )
        .await;
    spawn_remove_pool_active_probe_member(runtime, provider_id, key_id);
}

fn spawn_remove_pool_active_probe_member(runtime: &RuntimeState, provider_id: &str, key_id: &str) {
    let runtime = runtime.clone();
    let provider_id = provider_id.to_string();
    let key_id = key_id.to_string();
    tokio::spawn(async move {
        if let Err(err) = runtime
            .set_remove(
                &provider_pool_quota_probe_active_members_key(&provider_id),
                &key_id,
            )
            .await
        {
            warn!(
                "gateway admin provider pool: failed to remove active probe member for provider {provider_id} key {key_id}: {:?}",
                err
            );
        }
    });
}

async fn invalidate_pool_oauth_cache(runtime: &RuntimeState, key_id: &str) {
    if let Err(err) = runtime.kv_delete(&oauth_cache_key(key_id)).await {
        warn!(
            "gateway admin provider pool: failed to invalidate oauth cache for key {key_id}: {:?}",
            err
        );
    }
}

fn matching_unschedulable_rule<'a>(
    rules: &'a [ProviderPoolUnschedulableRule],
    error_message: &str,
) -> Option<&'a ProviderPoolUnschedulableRule> {
    rules.iter().find(|rule| {
        let keyword = rule.keyword.trim().to_ascii_lowercase();
        !keyword.is_empty() && error_message.contains(keyword.as_str())
    })
}

pub async fn record_provider_pool_success(
    runtime: &RuntimeState,
    provider_id: &str,
    key_id: &str,
    pool_config: &ProviderPoolConfig,
    sticky_session_token: Option<&str>,
    tokens_used: u64,
    ttfb_ms: Option<u64>,
) {
    let now = current_unix_secs_f64();

    if let Some(sticky_session_token) = sticky_session_token
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .filter(|_| pool_config.sticky_session_ttl_seconds > 0)
        .filter(|_| provider_pool_cache_affinity_enabled(pool_config))
    {
        let _ = runtime
            .kv_set(
                &pool_sticky_key(provider_id, sticky_session_token),
                key_id.to_string(),
                Some(std::time::Duration::from_secs(
                    pool_config.sticky_session_ttl_seconds,
                )),
            )
            .await;
    }

    if should_touch_lru(pool_config) {
        let _ = runtime
            .score_set(&pool_lru_key(provider_id), key_id, now)
            .await;
    }

    if tokens_used > 0 && pool_config.cost_limit_per_key_tokens.is_some() {
        let cost_key = pool_cost_key(provider_id, key_id);
        let window_seconds = pool_config.cost_window_seconds.max(1);
        let member = format!("{}:{tokens_used}", Uuid::new_v4().simple());
        let _ = runtime.score_set(&cost_key, &member, now).await;
        let _ = runtime
            .score_remove_by_score(&cost_key, now - window_seconds as f64)
            .await;
        let _ = runtime
            .key_expire(
                &cost_key,
                std::time::Duration::from_secs(window_seconds.saturating_add(600)),
            )
            .await;
    }

    if let Some(ttfb_ms) = ttfb_ms
        .filter(|_| should_record_latency(pool_config))
        .filter(|_| pool_config.latency_window_seconds > 0)
    {
        let latency_key = pool_latency_key(provider_id, key_id);
        let window_seconds = pool_config.latency_window_seconds.max(1);
        let sample_limit = pool_config.latency_sample_limit.max(1);
        let member = format!("{}:{ttfb_ms}", Uuid::new_v4().simple());
        let _ = runtime.score_set(&latency_key, &member, now).await;
        let _ = runtime
            .score_remove_by_score(&latency_key, now - window_seconds as f64)
            .await;
        let _ = runtime
            .score_remove_by_rank(&latency_key, 0, -((sample_limit as i64) + 1))
            .await;
        let _ = runtime
            .key_expire(
                &latency_key,
                std::time::Duration::from_secs(window_seconds.saturating_add(600)),
            )
            .await;
    }
}

pub async fn record_provider_pool_error(
    runtime: &RuntimeState,
    provider_id: &str,
    key_id: &str,
    pool_config: &ProviderPoolConfig,
    status_code: u16,
    error_body: Option<&str>,
    response_headers: Option<&BTreeMap<String, String>>,
) {
    let error_message = extract_error_message(error_body).to_ascii_lowercase();

    if status_code == 401 {
        invalidate_pool_oauth_cache(runtime, key_id).await;
        spawn_remove_pool_active_probe_member(runtime, provider_id, key_id);
        return;
    }

    if status_code == 402 {
        spawn_remove_pool_active_probe_member(runtime, provider_id, key_id);
        return;
    }

    if status_code == 403 {
        if FORBIDDEN_ACCOUNT_PATTERNS
            .iter()
            .any(|pattern| error_message.contains(pattern))
        {
            spawn_remove_pool_active_probe_member(runtime, provider_id, key_id);
            return;
        }
        set_pool_cooldown(
            runtime,
            provider_id,
            key_id,
            "forbidden_403",
            pool_config.rate_limit_cooldown_seconds.max(300),
        )
        .await;
        return;
    }

    if status_code == 400 {
        // Bad Request is usually attributable to the caller payload, not key health.
        // Account-level 400s are handled by orchestration pool-score feedback.
        return;
    }

    if let Some(rule) =
        matching_unschedulable_rule(&pool_config.unschedulable_rules, &error_message)
    {
        let ttl_seconds = (rule.duration_minutes.max(1)).saturating_mul(60).max(60);
        set_pool_cooldown(
            runtime,
            provider_id,
            key_id,
            &format!("rule:{}", rule.keyword),
            ttl_seconds,
        )
        .await;
        return;
    }

    if status_code == 429 {
        let ttl_seconds = resolve_transient_cooldown_ttl(
            status_code,
            parse_retry_after_seconds(response_headers)
                .or_else(|| parse_google_quota_cooldown_seconds(error_body)),
            pool_config,
        );
        let reason = if error_body_indicates_quota_exhaustion(error_body) {
            "quota_exhausted_429"
        } else {
            "rate_limited_429"
        };
        set_pool_cooldown(runtime, provider_id, key_id, reason, ttl_seconds).await;
        return;
    }

    if status_code == 529 {
        set_pool_cooldown(
            runtime,
            provider_id,
            key_id,
            "overloaded_529",
            pool_config.overload_cooldown_seconds,
        )
        .await;
        return;
    }

    let transient_reason = match status_code {
        408 => Some("request_timeout_408".to_string()),
        409 => Some("conflict_409".to_string()),
        423 => Some("locked_423".to_string()),
        425 => Some("too_early_425".to_string()),
        500 => Some("server_error_500".to_string()),
        502 => Some("bad_gateway_502".to_string()),
        503 => Some("service_unavailable_503".to_string()),
        504 => Some("gateway_timeout_504".to_string()),
        501 | 505..=599 => Some(format!("server_error_{status_code}")),
        _ => None,
    };

    if let Some(reason) = transient_reason {
        let ttl_seconds = resolve_transient_cooldown_ttl(
            status_code,
            parse_retry_after_seconds(response_headers),
            pool_config,
        );
        set_pool_cooldown(runtime, provider_id, key_id, &reason, ttl_seconds).await;
    }
}

fn error_body_indicates_quota_exhaustion(error_body: Option<&str>) -> bool {
    let body = error_body.unwrap_or_default().to_ascii_lowercase();
    [
        "quota exhausted",
        "quota_exhausted",
        "quota exceeded",
        "quota_exceeded",
        "insufficient_quota",
        "resource exhausted",
        "resource has been exhausted",
        "resource_exhausted",
        "usage_limit_reached",
        "limit_reached",
        "quota limit reached",
        "credits exhausted",
        "insufficient credits",
    ]
    .iter()
    .any(|marker| body.contains(marker))
}

pub async fn record_provider_pool_stream_timeout(
    runtime: &RuntimeState,
    provider_id: &str,
    key_id: &str,
    pool_config: &ProviderPoolConfig,
) {
    if pool_config.stream_timeout_threshold == 0 {
        return;
    }

    let timeout_key = pool_stream_timeout_key(provider_id, key_id);
    let now = current_unix_secs_f64();
    let window_seconds = pool_config.stream_timeout_window_seconds.max(1);
    let member = Uuid::new_v4().simple().to_string();
    let _ = runtime
        .score_remove_by_score(&timeout_key, now - window_seconds as f64)
        .await;
    let _ = runtime.score_set(&timeout_key, &member, now).await;
    let count = runtime.score_len(&timeout_key).await.unwrap_or(0) as u64;
    let _ = runtime
        .key_expire(
            &timeout_key,
            std::time::Duration::from_secs(window_seconds.saturating_add(60)),
        )
        .await;

    if count >= pool_config.stream_timeout_threshold {
        set_pool_cooldown(
            runtime,
            provider_id,
            key_id,
            &format!("stream_timeout_x{count}"),
            pool_config.stream_timeout_cooldown_seconds.max(1),
        )
        .await;
    }
}

#[cfg(test)]
mod tests;
