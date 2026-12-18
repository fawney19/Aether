use chrono::{DateTime, Datelike, NaiveDate, TimeZone, Timelike, Utc};
use chrono_tz::Tz;

const BACKUP_SCHEDULE_DEFAULT_TIMEZONE: &str = "Asia/Shanghai";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum BackupScheduleUnit {
    Hours,
    Days,
    Weeks,
    Months,
}

impl BackupScheduleUnit {
    pub(crate) fn from_config_value(value: &str) -> Option<Self> {
        match value.trim() {
            "hours" => Some(Self::Hours),
            "days" => Some(Self::Days),
            "weeks" => Some(Self::Weeks),
            "months" => Some(Self::Months),
            _ => None,
        }
    }

    fn slot_prefix(self) -> &'static str {
        match self {
            Self::Hours => "hours",
            Self::Days => "days",
            Self::Weeks => "weeks",
            Self::Months => "months",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct BackupSchedule {
    pub(crate) unit: BackupScheduleUnit,
    pub(crate) interval: u32,
    pub(crate) minute: u32,
    pub(crate) hour: u32,
    pub(crate) weekday: u32,
    pub(crate) month_day: u32,
}

impl Default for BackupSchedule {
    fn default() -> Self {
        Self {
            unit: BackupScheduleUnit::Days,
            interval: 1,
            minute: 0,
            hour: 3,
            weekday: 1,
            month_day: 1,
        }
    }
}

impl BackupSchedule {
    pub(crate) fn due_slot(&self, now_utc: DateTime<Utc>) -> Option<String> {
        let timezone = backup_schedule_timezone();
        let local_now = now_utc.with_timezone(&timezone);
        let interval = self.interval.max(1);
        if local_now.minute() != self.minute {
            return None;
        }

        let due = match self.unit {
            BackupScheduleUnit::Hours => {
                (local_epoch_hour(local_now.date_naive(), local_now.hour()) - i64::from(self.hour))
                    .rem_euclid(i64::from(interval))
                    == 0
            }
            BackupScheduleUnit::Days => {
                local_now.hour() == self.hour
                    && local_epoch_day(local_now.date_naive()) % i64::from(interval) == 0
            }
            BackupScheduleUnit::Weeks => {
                local_now.hour() == self.hour
                    && local_now.weekday().number_from_monday() == self.weekday
                    && local_epoch_week(local_now.date_naive()) % i64::from(interval) == 0
            }
            BackupScheduleUnit::Months => {
                local_now.hour() == self.hour
                    && local_now.day() == self.month_day
                    && month_ordinal(local_now.year(), local_now.month0()) % i64::from(interval)
                        == 0
            }
        };
        if !due {
            return None;
        }

        let slot = Utc.from_utc_datetime(&now_utc.date_naive().and_hms_opt(
            now_utc.hour(),
            now_utc.minute(),
            0,
        )?);
        Some(format!(
            "{}:{}",
            self.unit.slot_prefix(),
            slot.to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
        ))
    }
}

pub(crate) fn backup_schedule_timezone() -> Tz {
    std::env::var("APP_TIMEZONE")
        .ok()
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
        .as_deref()
        .unwrap_or(BACKUP_SCHEDULE_DEFAULT_TIMEZONE)
        .parse()
        .unwrap_or(chrono_tz::Asia::Shanghai)
}

fn local_epoch_day(date: NaiveDate) -> i64 {
    let epoch = NaiveDate::from_ymd_opt(1970, 1, 1).expect("unix epoch date should be valid");
    date.signed_duration_since(epoch).num_days()
}

fn local_epoch_week(date: NaiveDate) -> i64 {
    local_epoch_day(date).div_euclid(7)
}

fn local_epoch_hour(date: NaiveDate, hour: u32) -> i64 {
    local_epoch_day(date) * 24 + i64::from(hour)
}

fn month_ordinal(year: i32, month0: u32) -> i64 {
    i64::from(year) * 12 + i64::from(month0)
}

#[cfg(test)]
mod tests;
