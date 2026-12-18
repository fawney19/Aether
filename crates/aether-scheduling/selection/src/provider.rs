use std::collections::BTreeMap;

use aether_provider_catalog::repository::StoredProviderCatalogProvider;
use aether_provider_quota::repository::StoredProviderQuotaSnapshot;

pub fn should_skip_provider_quota(
    quota: &StoredProviderQuotaSnapshot,
    _now_unix_secs: u64,
) -> bool {
    quota.snapshot().is_exhausted()
}

pub fn build_provider_concurrent_limit_map(
    providers: Vec<StoredProviderCatalogProvider>,
) -> BTreeMap<String, usize> {
    providers
        .into_iter()
        .filter_map(|provider| {
            provider
                .concurrent_limit
                .and_then(|limit| usize::try_from(limit).ok())
                .filter(|limit| *limit > 0)
                .map(|limit| (provider.id, limit))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::{build_provider_concurrent_limit_map, should_skip_provider_quota};
    use aether_provider_catalog::repository::StoredProviderCatalogProvider;
    use aether_provider_quota::repository::StoredProviderQuotaSnapshot;

    fn sample_provider(id: &str, concurrent_limit: Option<i32>) -> StoredProviderCatalogProvider {
        StoredProviderCatalogProvider::new(
            id.to_string(),
            format!("provider-{id}"),
            Some("https://example.com".to_string()),
            "custom".to_string(),
        )
        .expect("provider should build")
        .with_transport_fields(
            true,
            false,
            false,
            concurrent_limit,
            None,
            None,
            None,
            None,
            None,
        )
    }

    #[test]
    fn skips_only_exhausted_monthly_quota_provider() {
        let inactive = StoredProviderQuotaSnapshot::new(
            "provider-1".to_string(),
            "monthly_quota".to_string(),
            Some(10.0),
            1.0,
            Some(30),
            Some(1_000),
            None,
            false,
        )
        .expect("quota should build");
        assert!(!should_skip_provider_quota(&inactive, 2_000));

        let expired = StoredProviderQuotaSnapshot::new(
            "provider-1".to_string(),
            "monthly_quota".to_string(),
            Some(10.0),
            1.0,
            Some(30),
            Some(1_000),
            Some(1_500),
            true,
        )
        .expect("quota should build");
        assert!(!should_skip_provider_quota(&expired, 2_000));

        let exhausted = StoredProviderQuotaSnapshot::new(
            "provider-1".to_string(),
            "monthly_quota".to_string(),
            Some(10.0),
            10.0,
            Some(30),
            Some(1_000),
            None,
            true,
        )
        .expect("quota should build");
        assert!(should_skip_provider_quota(&exhausted, 2_000));

        let payg = StoredProviderQuotaSnapshot::new(
            "provider-1".to_string(),
            "pay_as_you_go".to_string(),
            None,
            10.0,
            None,
            None,
            None,
            true,
        )
        .expect("quota should build");
        assert!(!should_skip_provider_quota(&payg, 2_000));
    }

    #[test]
    fn builds_provider_concurrent_limit_map_for_positive_limits_only() {
        let limits = build_provider_concurrent_limit_map(vec![
            sample_provider("provider-a", Some(10)),
            sample_provider("provider-b", Some(0)),
            sample_provider("provider-c", None),
        ]);

        assert_eq!(limits.get("provider-a"), Some(&10));
        assert!(!limits.contains_key("provider-b"));
        assert!(!limits.contains_key("provider-c"));
    }
}
