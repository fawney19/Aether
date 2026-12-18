//! A purchased entitlement owns one daily ledger per request. Separate
//! entitlements can reset in different time zones.
use chrono::{DateTime, NaiveDate, Utc};
use chrono_tz::Tz;
use serde_json::Value;

use crate::Usd;

#[derive(Debug, Copy, Clone, Eq, PartialEq)]
pub struct DailyQuotaGrant {
    pub limit: Usd,
    pub reset_timezone: Tz,
}

impl DailyQuotaGrant {
    pub fn parse(items: &[Value]) -> Result<Option<Self>, &'static str> {
        let mut timezone = None;
        let mut total = Usd::ZERO;
        for item in items {
            if item.get("type").and_then(Value::as_str) != Some("daily_quota") {
                continue;
            }
            let value = item
                .get("daily_quota_usd")
                .and_then(Value::as_f64)
                .ok_or("daily_quota.daily_quota_usd is required")?;
            let amount = Usd::from_cost(value)
                .filter(|v| *v > Usd::ZERO)
                .ok_or("daily_quota.daily_quota_usd must be positive within NUMERIC(20,8)")?;
            let tz = match item.get("reset_timezone") {
                None => chrono_tz::Asia::Shanghai,
                Some(value) => {
                    let name = value
                        .as_str()
                        .ok_or("daily_quota.reset_timezone must be a string")?
                        .trim();
                    if name.is_empty() {
                        return Err("daily_quota.reset_timezone must not be empty");
                    }
                    name.parse::<Tz>()
                        .map_err(|_| "daily_quota.reset_timezone must be a valid timezone")?
                }
            };
            if timezone.replace(tz).is_some_and(|previous| previous != tz) {
                return Err("daily quotas in one entitlement require the same reset timezone");
            }
            total = total
                .checked_add(amount)
                .and_then(Usd::in_storage_range)
                .ok_or("daily quota amount exceeds NUMERIC(20,8)")?;
        }
        Ok(timezone.map(|reset_timezone| Self {
            limit: total,
            reset_timezone,
        }))
    }

    pub fn usage_date(self, now: DateTime<Utc>) -> NaiveDate {
        now.with_timezone(&self.reset_timezone).date_naive()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn resolves_reset_dates_and_merges_only_same_clock_entries() {
        let now = "2026-01-01T16:01:00Z".parse().unwrap();
        let mut grants = [
            json!({"type":"daily_quota", "daily_quota_usd":0.1}),
            json!({"type":"membership_group"}),
            json!({"type":"daily_quota", "daily_quota_usd":0.2, "reset_timezone":"Asia/Shanghai"}),
        ];
        let grant = DailyQuotaGrant::parse(&grants).unwrap().unwrap();
        assert_eq!(grant.usage_date(now).to_string(), "2026-01-02");
        assert_eq!(grant.limit.to_string(), "0.30000000");
        grants[0]["reset_timezone"] = json!("UTC");
        assert!(DailyQuotaGrant::parse(&grants).is_err());
        grants[2]["reset_timezone"] = json!("UTC");
        let utc = DailyQuotaGrant::parse(&grants).unwrap().unwrap();
        assert_eq!(utc.usage_date(now).to_string(), "2026-01-01");
    }

    #[test]
    fn rejects_inconsistent_quota_instead_of_charging_the_wallet() {
        assert_eq!(
            DailyQuotaGrant::parse(&[json!({"type":"wallet_credit"})]),
            Ok(None)
        );
        for value in [
            json!(null),
            json!(0),
            json!(-1),
            json!(1e-10),
            json!(1e12),
            json!("10"),
        ] {
            assert!(DailyQuotaGrant::parse(&[
                json!({"type":"daily_quota", "daily_quota_usd":value})
            ])
            .is_err());
        }
        for zone in [json!(""), json!(" "), json!("invalid"), json!(1)] {
            assert!(DailyQuotaGrant::parse(&[
                json!({"type":"daily_quota","daily_quota_usd":1, "reset_timezone":zone})
            ])
            .is_err());
        }
        let huge = json!({"type":"daily_quota","daily_quota_usd":5e11});
        assert!(DailyQuotaGrant::parse(&[huge.clone(), huge]).is_err());
    }
}
