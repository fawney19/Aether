use chrono::{DateTime, Datelike, Days, Months, NaiveDate, TimeZone, Utc};
use chrono_tz::Tz;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Breakdown {
    Project,
    Department,
    Model,
    Member,
    ApiKey,
    Provider,
}
impl Breakdown {
    pub fn parse(value: Option<&str>, personal: bool) -> Result<Self, &'static str> {
        Ok(match value.unwrap_or("model") {
            "model" => Self::Model,
            "api_key" => Self::ApiKey,
            "project" if !personal => Self::Project,
            "department" if !personal => Self::Department,
            "member" if !personal => Self::Member,
            "provider" if !personal => Self::Provider,
            _ => return Err("unsupported daily breakdown"),
        })
    }
}

#[derive(Debug, Clone)]
pub struct Calendar {
    pub day: NaiveDate,
    pub timezone: Tz,
    pub month: NaiveDate,
    pub first: NaiveDate,
    pub from: DateTime<Utc>,
    pub previous: DateTime<Utc>,
    pub start: DateTime<Utc>,
    pub until: DateTime<Utc>,
    pub remaining_days: u32,
}

pub fn midnight(day: NaiveDate, tz: Tz) -> Option<DateTime<Utc>> {
    let start = day.and_hms_opt(0, 0, 0)?;
    // A transition can advance midnight or skip a whole local day.
    (0..1440)
        .find_map(|m| {
            tz.from_local_datetime(&(start + chrono::Duration::minutes(m)))
                .earliest()
        })
        .map(|t| t.with_timezone(&Utc))
}

impl Calendar {
    pub fn new(date: &str, zone: &str, now: DateTime<Utc>) -> Result<Self, &'static str> {
        let tz = zone.parse::<Tz>().map_err(|_| "invalid timezone")?;
        let invalid = "expected a completed reporting day in YYYY-MM-DD";
        let day = date.parse::<NaiveDate>().map_err(|_| invalid)?;
        if day.to_string() != date
            || day.year() < 1971
            || day >= now.with_timezone(&tz).date_naive()
        {
            return Err(invalid);
        }
        let month = day.with_day(1).ok_or(invalid)?;
        let next = month.checked_add_months(Months::new(1)).ok_or(invalid)?;
        let first = month.min(day.checked_sub_days(Days::new(13)).ok_or(invalid)?);
        let bound = |date| midnight(date, tz).ok_or("local day boundary unavailable");
        Ok(Self {
            day,
            timezone: tz,
            month,
            first,
            from: bound(first)?,
            previous: bound(day.pred_opt().ok_or(invalid)?)?,
            start: bound(day)?,
            until: bound(day.succ_opt().ok_or(invalid)?)?,
            remaining_days: (next - day).num_days() as u32 - 1,
        })
    }
    pub fn channel_start(&self) -> DateTime<Utc> {
        midnight(self.day - Days::new(6), self.timezone).unwrap_or(self.from)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Scope {
    Installation,
    Personal(String),
}

#[derive(Debug, Clone)]
pub struct DailyQuery {
    pub calendar: Calendar,
    pub scope: Scope,
    pub group_by: Breakdown,
}

impl DailyQuery {
    pub fn validate(&self) -> Result<(), &'static str> {
        if let Scope::Personal(id) = &self.scope {
            if id.is_empty() || !matches!(self.group_by, Breakdown::Model | Breakdown::ApiKey) {
                return Err("invalid personal report scope");
            }
        }
        Ok(())
    }
}

#[derive(Deserialize, Debug, Clone, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Assignment {
    pub api_key_id: String,
    #[serde(deserialize_with = "Option::deserialize")]
    pub project: Option<String>,
    #[serde(deserialize_with = "Option::deserialize")]
    pub department: Option<String>,
}

impl Assignment {
    pub fn validate(&self) -> Result<(), &'static str> {
        if self.api_key_id.is_empty()
            || self.api_key_id.len() > 36
            || self.api_key_id.trim() != self.api_key_id
            || self.api_key_id.chars().any(char::is_control)
        {
            return Err("invalid API key id");
        }
        for label in [&self.project, &self.department].into_iter().flatten() {
            if label.trim() != label
                || label.is_empty()
                || label.chars().count() > 64
                || label.chars().any(char::is_control)
            {
                return Err("invalid project or department name");
            }
        }
        Ok(())
    }
}

#[derive(Clone, Debug)]
pub struct BudgetChange {
    pub month: NaiveDate,
    pub scope: Scope,
    pub amount: Option<crate::Usd>,
}

impl BudgetChange {
    pub fn new(month: &str, scope: Scope, value: Option<&str>) -> Result<Self, &'static str> {
        let day = format!("{month}-01")
            .parse::<NaiveDate>()
            .map_err(|_| "invalid budget month")?;
        if day.format("%Y-%m").to_string() != month
            || !(1971..=9999).contains(&day.year())
            || matches!(&scope,Scope::Personal(id) if id.is_empty())
        {
            return Err("invalid budget scope or month");
        }
        Ok(Self {
            month: day,
            scope,
            amount: value.map(crate::Usd::budget).transpose()?,
        })
    }
}
