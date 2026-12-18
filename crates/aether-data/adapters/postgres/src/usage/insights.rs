//! Daily analytics queries run independently of the serving path. Keep all
//! values of a report in the same PostgreSQL snapshot, including its budget.
use super::SqlxUsageReadRepository;
use crate::error::SqlxResultExt;
use aether_analytics::{
    Assignment, Breakdown, BudgetChange, Calendar, ChannelRow, ChannelSnapshot, DailyQuery,
    DailySnapshot, Scope, Usd,
};
use aether_data_contracts::DataLayerError;
use chrono::{DateTime, NaiveDate, Utc};
use serde::de::DeserializeOwned;
use sqlx::{Postgres, Row, Transaction};

const SETTLEMENT: &str = include_str!("queries/insights_settlement.sql");
const TOTALS: &str = include_str!("queries/insights_totals.sql");

// Each entry is (report field, hourly field, is dollar amount). The hourly worker
// only adds the settlement-specific aggregates, reusing the overview counts.
const METRICS: &[(&str, &str, bool)] = &[
    ("requests", "request_count", false),
    ("succeeded", "successful_request_count", false),
    ("failed", "failed_request_count", false),
    ("cancelled", "cancelled_request_count", false),
    ("settled", "settled_count", false),
    ("measured", "usage_available_count", false),
    ("input_tokens", "input_tokens", false),
    ("output_tokens", "output_tokens", false),
    ("total_tokens", "total_tokens", false),
    ("cache_read_tokens", "cache_read_input_tokens", false),
    ("cache_write_tokens", "cache_creation_input_tokens", false),
    ("first_byte_samples", "first_byte_sample_count", false),
    ("first_byte_sum_ms", "first_byte_sum_ms", false),
    ("response_samples", "latency_sample_count", false),
    ("response_sum_ms", "latency_sum_ms", false),
    ("cache_samples", "cache_pricing_available_count", false),
    ("cache_full", "cache_estimated_full_cost_amount", true),
    ("cache_read", "cache_read_cost_amount", true),
    ("cache_write", "cache_creation_cost_amount", true),
    ("voided", "voided", false),
    ("priced", "priced", false),
    ("allocated", "allocated", false),
    ("rated", "rated", true),
    ("billable", "billable", true),
    ("quota", "quota", true),
    ("gift", "gift", true),
    ("recharge", "recharge", true),
    ("overdraft", "overdraft", true),
    ("wallet_consumed", "wallet_consumed", true),
    ("wallet_debit", "wallet_debit", true),
];

fn totals_sql() -> String {
    TOTALS.replace("{settlement}", SETTLEMENT)
}

// Sum exact decimal values in PostgreSQL. Only transport money as text on
// the last aggregation to keep precision when converting to JSON.
fn sums_sql(projection: bool) -> String {
    let column = |name: &str, projected: &str| {
        if projection {
            format!("(p.metrics->>'{projected}')::numeric")
        } else {
            format!("g.{name}::numeric")
        }
    };
    METRICS
        .iter()
        .map(|&(name, projected, amount)| {
            let cast = if amount { "::text" } else { "" };
            format!("sum({}){cast} AS {name}", column(name, projected))
        })
        .collect::<Vec<_>>()
        .join(",")
}

pub(super) fn hourly_fields() -> &'static str {
    SETTLEMENT
}

/// Fold the worker's per-dimension records before encoding them as JSON.
/// A rebuilt hour can be empty after a deletion. Counts then have to be
/// zero, while unavailable amounts should stay null.
pub(super) fn hourly_totals_sql() -> String {
    METRICS
        .iter()
        .map(|&(_, field, amount)| {
            if amount {
                format!("sum(g.{field}::numeric)::text AS {field}")
            } else {
                format!("coalesce(sum(g.{field}::numeric),0) AS {field}")
            }
        })
        .collect::<Vec<_>>()
        .join(",")
}

fn invalid(reason: &str) -> DataLayerError {
    DataLayerError::InvalidInput(reason.into())
}
fn decode<T: DeserializeOwned>(value: serde_json::Value) -> Result<T, DataLayerError> {
    serde_json::from_value(value)
        .map_err(|e| DataLayerError::UnexpectedValue(format!("invalid daily report row: {e}")))
}
fn identity(scope: &Scope) -> (&'static str, &str) {
    match scope {
        Scope::Personal(id) => ("personal", id),
        Scope::Installation => ("installation", ""),
    }
}
fn facts_sql(scope: &Scope, until: &str) -> String {
    match scope {
        Scope::Installation => "usage_analytics_facts_v1 f".into(),
        Scope::Personal(_) => include_str!("queries/insights_owned.sql")
            .replace("{from}", "$1")
            .replace("{until}", until),
    }
}

fn history_sql(scope: &Scope) -> String {
    match scope {
        // First narrow by time, then look up just the uncovered requests.
        // Joining the whole facts view per gap can rescan every attribution
        // snapshot for every local midnight in a fractional-offset zone.
        Scope::Installation => r#"ranges r CROSS JOIN LATERAL (
   SELECT request_id FROM usage
   WHERE created_at>=r.start_at AND created_at<r.end_at
   OFFSET 0
 ) ids CROSS JOIN LATERAL (
   SELECT f.* FROM usage_analytics_facts_v1 f
   WHERE f.request_id=ids.request_id AND f.record_kind <> 'session'
   OFFSET 0
 ) facts"#
            .into(),
        // Start with the indexed owner selection once for all gaps.
        Scope::Personal(_) => format!(
            "{} JOIN ranges r ON f.created_at>=r.start_at AND f.created_at<r.end_at",
            facts_sql(scope, "$2")
        ),
    }
}

fn group_sql(query: &DailyQuery) -> String {
    let mut assignment_join = "";
    let mut label_join = "";
    let mut project = "NULL::text";
    let mut department = "NULL::text";
    let mut label = "page.id";
    let dimension = match query.group_by {
        Breakdown::Model => "f.model",
        Breakdown::Project | Breakdown::Department => {
            assignment_join="LEFT JOIN LATERAL (SELECT project,department FROM analytics_key_assignments a WHERE a.api_key_id=f.api_key_id AND a.effective_at<=f.created_at ORDER BY a.effective_at DESC LIMIT 1) assignment ON true";
            if query.group_by == Breakdown::Project {
                "assignment.project"
            } else {
                "assignment.department"
            }
        }
        Breakdown::Provider => {
            label_join = "LEFT JOIN providers catalog ON catalog.id=page.id";
            label = "coalesce(nullif(catalog.name,''), page.id)";
            "f.provider_id"
        }
        Breakdown::Member => {
            label_join = "LEFT JOIN users catalog ON catalog.id=page.id AND NOT catalog.is_deleted";
            label = "coalesce(nullif(catalog.username,''),page.id)";
            "f.actor_user_id"
        }
        Breakdown::ApiKey => {
            if matches!(query.scope, Scope::Installation) {
                label_join="LEFT JOIN api_keys catalog ON catalog.id=page.id
                 LEFT JOIN LATERAL (SELECT project,department FROM analytics_key_assignments a WHERE a.api_key_id=page.id AND a.effective_at<=NOW() ORDER BY a.effective_at DESC LIMIT 1) active ON true";
                project = "active.project";
                department = "active.department";
            } else {
                label_join =
                    "LEFT JOIN api_keys catalog ON catalog.id=page.id AND catalog.user_id=$4";
            }
            label = "coalesce(nullif(catalog.name,''),page.id)";
            "f.api_key_id"
        }
    };
    include_str!("queries/insights_groups.sql")
        .replace("{facts}", &facts_sql(&query.scope, "$3"))
        .replace("{dimension}", dimension)
        .replace("{assignment_join}", assignment_join)
        .replace("{totals}", &totals_sql())
        .replace("{sums}", &sums_sql(false))
        .replace("{label_join}", label_join)
        .replace("{project}", project)
        .replace("{department}", department)
        .replace("{label}", label)
}

async fn gaps(
    tx: &mut Transaction<'_, Postgres>,
    calendar: &Calendar,
    start: DateTime<Utc>,
) -> Result<Vec<NaiveDate>, DataLayerError> {
    sqlx::query_scalar(include_str!("queries/insights_gaps.sql"))
        .bind(start)
        .bind(calendar.until)
        .bind(calendar.timezone.name())
        .fetch_all(&mut **tx)
        .await
        .map_postgres_err()
}

impl SqlxUsageReadRepository {
    async fn reporting_tx(&self) -> Result<Transaction<'_, Postgres>, DataLayerError> {
        let mut tx = self.pool.begin().await.map_postgres_err()?;
        for statement in [
            "SET TRANSACTION ISOLATION LEVEL REPEATABLE READ, READ ONLY",
            "SET LOCAL statement_timeout='14s'",
            "SET LOCAL jit=off",
            "SET LOCAL plan_cache_mode=force_custom_plan",
        ] {
            sqlx::query(statement)
                .execute(&mut *tx)
                .await
                .map_postgres_err()?;
        }
        Ok(tx)
    }
    pub(super) async fn read_daily_insights(
        &self,
        query: &DailyQuery,
    ) -> Result<DailySnapshot, DataLayerError> {
        query.validate().map_err(invalid)?;
        let mut tx = self.reporting_tx().await?;
        let cal = &query.calendar;
        let (scope, id) = identity(&query.scope);
        let owner = (!id.is_empty()).then_some(id);
        let mut result = DailySnapshot::default();
        let record=sqlx::query("SELECT NOW() AS captured_at,(SELECT amount_usd::text FROM analytics_monthly_budgets WHERE scope_kind=$1 AND owner_id=$2 AND month_start=$3) AS amount")
            .bind(scope).bind(id).bind(cal.month).fetch_one(&mut *tx).await.map_postgres_err()?;
        result.captured_at = record.try_get("captured_at").map_postgres_err()?;
        result.budget = record
            .try_get::<Option<String>, _>("amount")
            .map_postgres_err()?
            .map(|v| Usd::budget(&v))
            .transpose()
            .map_err(invalid)?;
        result.gaps = gaps(&mut tx, cal, cal.from).await?.into_iter().collect();
        let sql = include_str!("queries/insights_trend.sql")
            .replace("{facts}", &history_sql(&query.scope))
            .replace("{totals}", &totals_sql())
            .replace("{sums}", &sums_sql(false))
            .replace("{projected}", &sums_sql(true));
        for row in sqlx::query(&sql)
            .bind(cal.from)
            .bind(cal.previous)
            .bind(cal.timezone.name())
            .bind(owner)
            .bind(self.overview_projection_reads)
            .fetch_all(&mut *tx)
            .await
            .map_postgres_err()?
        {
            result.days.insert(
                row.try_get("day").map_postgres_err()?,
                decode(row.try_get("metrics").map_postgres_err()?)?,
            );
        }
        for row in sqlx::query(&group_sql(query))
            .bind(cal.previous)
            .bind(cal.start)
            .bind(cal.until)
            .bind(owner)
            .fetch_all(&mut *tx)
            .await
            .map_postgres_err()?
        {
            let group: aether_analytics::Group = decode(row.try_get("value").map_postgres_err()?)?;
            if row.try_get("rollup").map_postgres_err()? {
                result.days.insert(cal.day, group.current);
                result
                    .days
                    .insert(cal.day.pred_opt().expect("bounded day"), group.previous);
                result.latency_p95_ms = row.try_get("latency_p95").map_postgres_err()?;
                result.first_byte_p95_ms = row.try_get("first_byte_p95").map_postgres_err()?;
            } else {
                result.groups.push(group);
            }
        }
        tx.commit().await.map_postgres_err()?;
        Ok(result)
    }

    pub(super) async fn read_channel_insights(
        &self,
        cal: &Calendar,
    ) -> Result<ChannelSnapshot, DataLayerError> {
        let mut tx = self.reporting_tx().await?;
        let mut snapshot = ChannelSnapshot {
            generated_at: sqlx::query_scalar("SELECT NOW()")
                .fetch_one(&mut *tx)
                .await
                .map_postgres_err()?,
            gaps: gaps(&mut tx, cal, cal.channel_start()).await?,
            ..Default::default()
        };
        let rows = sqlx::query(include_str!("queries/insights_channels.sql"))
            .bind(cal.channel_start())
            .bind(cal.until)
            .bind(cal.timezone.name())
            .bind(cal.day.pred_opt().expect("bounded day"))
            .fetch_all(&mut *tx)
            .await
            .map_postgres_err()?;
        if rows.len() > 10_000 {
            return Err(invalid("too many channels in the selected period"));
        }
        for row in rows {
            let entry: ChannelRow = decode(row.try_get("value").map_postgres_err()?)?;
            if row.try_get("rollup").map_postgres_err()? {
                if let Some(routes) = row
                    .try_get::<Option<serde_json::Value>, _>("recoveries")
                    .map_postgres_err()?
                {
                    snapshot.recoveries = decode(routes)?;
                }
                snapshot.summary.push(entry);
            } else {
                snapshot.providers.push(entry);
            }
        }
        tx.commit().await.map_postgres_err()?;
        Ok(snapshot)
    }
    pub(super) async fn write_reporting_budget(
        &self,
        change: &BudgetChange,
    ) -> Result<(), DataLayerError> {
        let (scope, id) = identity(&change.scope);
        if let Some(amount) = change.amount {
            sqlx::query("INSERT INTO analytics_monthly_budgets (scope_kind,owner_id,month_start,amount_usd) VALUES($1,$2,$3,$4::text::numeric)
               ON CONFLICT(scope_kind,owner_id,month_start) DO UPDATE SET amount_usd=EXCLUDED.amount_usd,updated_at=NOW()")
               .bind(scope).bind(id).bind(change.month).bind(amount.to_string()).execute(&self.pool).await.map_postgres_err()?;
        } else {
            sqlx::query("DELETE FROM analytics_monthly_budgets WHERE scope_kind=$1 AND owner_id=$2 AND month_start=$3")
                .bind(scope).bind(id).bind(change.month).execute(&self.pool).await.map_postgres_err()?;
        }
        Ok(())
    }
    pub(super) async fn write_reporting_assignment(
        &self,
        change: &Assignment,
    ) -> Result<(), DataLayerError> {
        change.validate().map_err(invalid)?;
        let mut tx = self.pool.begin().await.map_postgres_err()?;
        sqlx::query("SET LOCAL lock_timeout='2s'")
            .execute(&mut *tx)
            .await
            .map_postgres_err()?;
        let key = sqlx::query("SELECT id FROM api_keys WHERE id=$1 FOR UPDATE")
            .bind(&change.api_key_id)
            .fetch_optional(&mut *tx)
            .await
            .map_postgres_err()?;
        if key.is_none() {
            return Err(invalid("API key not found"));
        }
        sqlx::query("INSERT INTO analytics_key_assignments(api_key_id,project,department)
            SELECT $1,$2,$3 WHERE NOT EXISTS (
               SELECT 1 FROM (SELECT project,department FROM analytics_key_assignments WHERE api_key_id=$1
               ORDER BY effective_at DESC LIMIT 1) latest
               WHERE latest.project IS NOT DISTINCT FROM $2 AND latest.department IS NOT DISTINCT FROM $3)")
            .bind(&change.api_key_id).bind(&change.project).bind(&change.department).execute(&mut *tx).await.map_postgres_err()?;
        tx.commit().await.map_postgres_err()
    }
}

#[cfg(test)]
mod tests;
