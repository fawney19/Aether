//! HTTP boundary for daily reports. The authenticated route supplies the scope.
use crate::AppState;
use aether_analytics::{Assignment, Breakdown, BudgetChange, Calendar, DailyQuery, Scope};
use aether_data_contracts::DataLayerError;
use axum::{
    body::Bytes,
    http::{header, StatusCode},
    response::{IntoResponse, Response},
    Json,
};
use chrono::Utc;
use serde::Deserialize;
use serde_json::{json, Value};
use std::{collections::BTreeMap, time::Duration};
use tokio::sync::Semaphore;

static REPORT_SLOTS: Semaphore = Semaphore::const_new(4);
fn response(status: StatusCode, body: Value) -> Response {
    (
        status,
        [(header::CACHE_CONTROL, "private, no-store")],
        Json(body),
    )
        .into_response()
}
fn error(status: StatusCode, message: &str) -> Response {
    response(status, json!({"detail":message}))
}
fn failure(err: DataLayerError) -> Response {
    match err {
        DataLayerError::InvalidInput(detail) => error(StatusCode::BAD_REQUEST, &detail),
        _ => {
            tracing::warn!(%err,"daily reporting unavailable");
            error(
                StatusCode::SERVICE_UNAVAILABLE,
                "Daily reporting is temporarily unavailable",
            )
        }
    }
}

fn parse(raw: Option<&str>, scope: Scope, channels: bool) -> Result<DailyQuery, &'static str> {
    let mut params = BTreeMap::new();
    for (key, value) in url::form_urlencoded::parse(raw.unwrap_or("").as_bytes()) {
        if !matches!(&*key, "date" | "timezone" | "group_by")
            || (channels && key == "group_by")
            || params.insert(key, value).is_some()
        {
            return Err("unsupported or duplicate daily report parameter");
        }
    }
    let personal = matches!(scope, Scope::Personal(_));
    if channels && personal {
        return Err("channels require the installation scope");
    }
    let calendar = Calendar::new(
        params.get("date").ok_or("missing date")?,
        params.get("timezone").ok_or("missing timezone")?,
        Utc::now(),
    )?;
    let group_by = Breakdown::parse(params.get("group_by").map(|s| s.as_ref()), personal)?;
    let q = DailyQuery {
        calendar,
        scope,
        group_by,
    };
    q.validate()?;
    Ok(q)
}

pub(crate) async fn read(
    state: &AppState,
    raw: Option<&str>,
    scope: Scope,
    channels: bool,
) -> Response {
    let q = match parse(raw, scope, channels) {
        Ok(q) => q,
        Err(msg) => return error(StatusCode::BAD_REQUEST, msg),
    };
    let Ok(_permit) = REPORT_SLOTS.try_acquire() else {
        return error(
            StatusCode::SERVICE_UNAVAILABLE,
            "Reporting is busy, please retry shortly",
        );
    };
    let data = if state.background_data.has_usage_reader() {
        &state.background_data
    } else {
        &state.data
    };
    let result = tokio::time::timeout(Duration::from_secs(20), async {
        let repository = data.report_reader()?;
        if channels {
            let snapshot = repository.channel_insights(&q.calendar).await?;
            Ok(json!(aether_analytics::channel_report(
                &q.calendar,
                snapshot
            )))
        } else {
            let snapshot = repository.daily_insights(&q).await?;
            Ok(json!(aether_analytics::daily_report(&q, snapshot)))
        }
    })
    .await;
    match result {
        Ok(Ok(value)) => response(StatusCode::OK, value),
        Ok(Err(err)) => failure(err),
        Err(_) => error(StatusCode::GATEWAY_TIMEOUT, "Daily report timed out"),
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct BudgetInput {
    month: String,
    // Explicit null removes a budget. An absent field is a malformed write.
    amount: Value,
}

fn parse_budget(scope: Scope, body: &[u8]) -> Result<BudgetChange, &'static str> {
    let input: BudgetInput = serde_json::from_slice(body).map_err(|_| "invalid budget input")?;
    let amount = match &input.amount {
        Value::String(value) => Some(value.as_str()),
        Value::Null => None,
        _ => return Err("expected a USD decimal string or null"),
    };
    BudgetChange::new(&input.month, scope, amount)
}

pub(crate) async fn update_budget(
    state: &AppState,
    scope: Scope,
    body: Option<&Bytes>,
) -> Response {
    let change = match parse_budget(scope, body.map_or(&[][..], Bytes::as_ref)) {
        Ok(change) => change,
        Err(msg) => return error(StatusCode::BAD_REQUEST, msg),
    };
    let writer = match state.data.report_writer() {
        Ok(w) => w,
        Err(e) => return failure(e),
    };
    match writer.set_reporting_budget(&change).await {
        Ok(()) => response(StatusCode::OK, json!({"amount":change.amount})),
        Err(e) => failure(e),
    }
}

pub(crate) async fn assign_key(state: &AppState, body: Option<&Bytes>) -> Response {
    let Ok(change) = serde_json::from_slice::<Assignment>(body.map_or(&[][..], Bytes::as_ref))
    else {
        return error(StatusCode::BAD_REQUEST, "invalid project assignment");
    };
    if let Err(detail) = change.validate() {
        return error(StatusCode::BAD_REQUEST, detail);
    }
    let writer = match state.data.report_writer() {
        Ok(w) => w,
        Err(e) => return failure(e),
    };
    match writer.assign_reporting_key(&change).await {
        Ok(()) => response(StatusCode::OK, json!({"updated":true})),
        Err(e) => failure(e),
    }
}
#[cfg(test)]
mod tests;
